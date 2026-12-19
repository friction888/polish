//! Variable-mu tube limiter, modelled on behaviour: a very wide knee whose ratio grows with level,
//! a feedback detector (it listens to its own output), fixed or program-dependent timing, and a
//! gentle asymmetric tube stage that adds mostly 2nd harmonic as it is driven.
//!
//! ponytail: the tube stage runs without oversampling; at its gentle settings aliasing stays far below
//! the program, but heavy drive on bright material would want the exciter's 2x oversampler.

use crate::units::db_to_gain;
use super::{STEREO, level_db, one_pole};
use crate::compressor::static_gain_reduction_db;

/// Very soft knee: the ratio keeps rising with level, the vari-mu signature.
const KNEE_DB: f32 = 18.0;
const RATIO: f32 = 6.0;
/// Tube bias: the asymmetry that produces even harmonics.
const TUBE_BIAS: f64 = 0.15;
/// Tube drive at full amount, and where 0 sits: tuned on the multitone distortion measure so the
/// default (30 %) stays clean-to-warm and 100 % reaches about tape's 3 % maximum.
const TUBE_DRIVE_RANGE: f64 = 2.6;
const TUBE_HEADROOM: f64 = 0.3;
/// Program-dependent release grows toward this after sustained limiting.
const AUTO_RELEASE_MAX_MS: f64 = 5_000.0;
const AUTO_MEMORY_MS: f64 = 2_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum VintageTiming {
    /// 0.2 ms attack, 300 ms release.
    Fast,
    /// 0.4 ms attack, 800 ms release.
    Medium,
    /// 0.8 ms attack, 2 s release.
    Slow,
    /// 0.4 ms attack; release from 300 ms up to 5 s the longer limiting lasts.
    Auto,
}

impl VintageTiming {
    fn attack_release_ms(self) -> (f64, f64) {
        match self {
            Self::Fast => (0.2, 300.0),
            Self::Medium => (0.4, 800.0),
            Self::Slow => (0.8, 2_000.0),
            Self::Auto => (0.4, 300.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VintageLimiterSettings {
    /// Gain into the limiter (dB): more input, more limiting and more tube colour.
    pub input_db: f32,
    pub threshold_db: f32,
    pub timing: VintageTiming,
    pub output_db: f32,
    /// 0–1 tube saturation amount.
    pub tube: f32,
}

impl Default for VintageLimiterSettings {
    fn default() -> Self {
        Self { input_db: 0.0, threshold_db: -6.0, timing: VintageTiming::Medium, output_db: 0.0, tube: 0.3 }
    }
}

pub struct VintageLimiter {
    sample_rate: f32,
    reduction_db: f64,
    previous_output: f64,
    memory: f64,
    max_reduction_db: f32,
}

impl VintageLimiter {
    pub fn new(sample_rate: f32) -> Self {
        Self { sample_rate, reduction_db: 0.0, previous_output: 0.0, memory: 0.0, max_reduction_db: 0.0 }
    }

    pub fn take_gain_reduction_db(&mut self) -> f32 {
        std::mem::take(&mut self.max_reduction_db)
    }

    pub fn process(&mut self, frame: [f32; STEREO], settings: &VintageLimiterSettings) -> [f32; STEREO] {
        let input_gain = db_to_gain(settings.input_db as f64);
        let driven = frame.map(|sample| sample as f64 * input_gain);

        // Feedback topology: the detector hears the previous output sample, which softens the attack.
        let target = static_gain_reduction_db(level_db(self.previous_output) as f32, settings.threshold_db, RATIO, KNEE_DB) as f64;
        let (attack_ms, mut release_ms) = settings.timing.attack_release_ms();
        if settings.timing == VintageTiming::Auto {
            let limiting = if target > 0.5 { 1.0 } else { 0.0 };
            self.memory = limiting + (self.memory - limiting) * one_pole(AUTO_MEMORY_MS, self.sample_rate);
            release_ms += (AUTO_RELEASE_MAX_MS - release_ms) * self.memory;
        }
        let time_ms = if target > self.reduction_db { attack_ms } else { release_ms };
        self.reduction_db = target + (self.reduction_db - target) * one_pole(time_ms, self.sample_rate);
        self.max_reduction_db = self.max_reduction_db.max(self.reduction_db as f32);

        let gain = db_to_gain(-self.reduction_db);
        let tube = settings.tube.clamp(0.0, 1.0) as f64;
        let output_gain = db_to_gain(settings.output_db as f64);
        let out = driven.map(|sample| tube_stage(sample * gain, tube) * output_gain);
        self.previous_output = out.iter().map(|s| s.abs()).fold(0.0, f64::max) / output_gain;
        out.map(|sample| sample as f32)
    }
}

/// Biased tanh, re-centred so silence stays silent and small signals pass at unity gain.
fn tube_stage(x: f64, amount: f64) -> f64 {
    if amount == 0.0 {
        return x;
    }
    let drive = (1.0 + TUBE_DRIVE_RANGE * amount) * TUBE_HEADROOM;
    let bias = TUBE_BIAS * amount;
    let slope = drive * (1.0 - bias.tanh().powi(2));
    ((drive * x + bias).tanh() - bias.tanh()) / slope
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::character::test_signals::{rms_db, sine, tone_amplitude};

    const RATE: f32 = 48_000.0;

    fn run(settings: &VintageLimiterSettings, amplitude: f64) -> Vec<[f32; 2]> {
        let mut limiter = VintageLimiter::new(RATE);
        sine(1_000.0, amplitude, 1.0, RATE).iter().map(|f| limiter.process(*f, settings)).collect()
    }

    #[test]
    fn signal_over_threshold_is_reduced() {
        let settings = VintageLimiterSettings { tube: 0.0, threshold_db: -12.0, ..Default::default() };
        let out = run(&settings, 0.5);
        let reduction = -6.0 - rms_db(&out[24_000..]) - 3.0;
        assert!(reduction > 2.0, "reduction {reduction:.2} dB");
        assert!(out.iter().all(|f| f[0].is_finite()));
    }

    #[test]
    fn tube_adds_second_harmonic_with_amount() {
        let mild = VintageLimiterSettings { tube: 0.2, threshold_db: 0.0, ..Default::default() };
        let hot = VintageLimiterSettings { tube: 1.0, threshold_db: 0.0, ..Default::default() };
        let h2 = |s: &VintageLimiterSettings| {
            let out = run(s, 0.5);
            tone_amplitude(&out[24_000..], 2_000.0, RATE) / tone_amplitude(&out[24_000..], 1_000.0, RATE)
        };
        assert!(h2(&hot) > 2.0 * h2(&mild), "mild {:.5} hot {:.5}", h2(&mild), h2(&hot));
    }

    #[test]
    fn tube_stage_is_unity_for_small_signals_and_silent_at_zero() {
        assert_eq!(tube_stage(0.0, 0.7), 0.0);
        assert!((tube_stage(1e-4, 0.7) / 1e-4 - 1.0).abs() < 1e-3);
    }
}
