//! Opto-style leveling compressor: soft, program-dependent, two-stage release.
//!
//! The light cell is modelled behaviourally: about half the gain reduction recovers quickly (~60 ms)
//! and the rest slowly, over 0.5–5 s depending on how long the cell has been lit. A "memory" integrator
//! tracks how long compression has lasted, so a long loud passage releases more slowly than a hit.

use crate::units::db_to_gain;
use super::{STEREO, level_db, one_pole};
use crate::compressor::static_gain_reduction_db;

const ATTACK_MS: f64 = 10.0;
const FAST_RELEASE_MS: f64 = 60.0;
const SLOW_RELEASE_MIN_MS: f64 = 500.0;
const SLOW_RELEASE_MAX_MS: f64 = 5_000.0;
/// Share of the reduction carried by the fast stage.
const FAST_SHARE: f64 = 0.5;
/// Time for the memory to fill while compressing, and to empty while not.
const MEMORY_CHARGE_MS: f64 = 3_000.0;
const MEMORY_DISCHARGE_MS: f64 = 10_000.0;
/// Detector smoothing (RMS-like averaging of the rectified signal).
const DETECTOR_MS: f64 = 5.0;
const KNEE_DB: f32 = 10.0;
const COMPRESS_RATIO: f32 = 3.0;
const LIMIT_RATIO: f32 = 10.0;
/// Peak reduction 0–100 maps the threshold from 0 dBFS down to this level.
const THRESHOLD_RANGE_DB: f32 = 40.0;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VintageCompSettings {
    /// 0–100: how hard the cell is driven.
    pub peak_reduction: f32,
    /// Makeup gain in dB.
    pub gain_db: f32,
    /// Limit mode: a much higher ratio.
    pub limit: bool,
    /// 0–1 dry/wet.
    pub mix: f32,
}

impl Default for VintageCompSettings {
    fn default() -> Self {
        Self { peak_reduction: 0.0, gain_db: 0.0, limit: false, mix: 1.0 }
    }
}

pub struct VintageComp {
    sample_rate: f32,
    detector_coefficient: f64,
    attack: f64,
    fast_release: f64,
    memory_charge: f64,
    memory_discharge: f64,
    detector: f64,
    fast_db: f64,
    slow_db: f64,
    memory: f64,
    max_reduction_db: f32,
}

impl VintageComp {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            detector_coefficient: one_pole(DETECTOR_MS, sample_rate),
            attack: one_pole(ATTACK_MS, sample_rate),
            fast_release: one_pole(FAST_RELEASE_MS, sample_rate),
            memory_charge: one_pole(MEMORY_CHARGE_MS, sample_rate),
            memory_discharge: one_pole(MEMORY_DISCHARGE_MS, sample_rate),
            detector: 0.0, fast_db: 0.0,
            slow_db: 0.0,
            memory: 0.0,
            max_reduction_db: 0.0,
        }
    }

    pub fn take_gain_reduction_db(&mut self) -> f32 {
        std::mem::take(&mut self.max_reduction_db)
    }

    pub fn process(&mut self, frame: [f32; STEREO], settings: &VintageCompSettings) -> [f32; STEREO] {
        let rectified = frame.iter().map(|s| (*s as f64).abs()).fold(0.0, f64::max);
        self.detector = rectified + (self.detector - rectified) * self.detector_coefficient;

        let threshold_db = -THRESHOLD_RANGE_DB * settings.peak_reduction.clamp(0.0, 100.0) / 100.0;
        let ratio = if settings.limit { LIMIT_RATIO } else { COMPRESS_RATIO };
        let target = static_gain_reduction_db(level_db(self.detector) as f32, threshold_db, ratio, KNEE_DB) as f64;

        let compressing = target > 0.1;
        let memory_target = if compressing { 1.0 } else { 0.0 };
        let memory_coefficient = if compressing { self.memory_charge } else { self.memory_discharge };
        self.memory = memory_target + (self.memory - memory_target) * memory_coefficient;

        let attack = self.attack;
        let fast_target = target * FAST_SHARE;
        let slow_target = target * (1.0 - FAST_SHARE);
        let slow_release_ms = SLOW_RELEASE_MIN_MS + (SLOW_RELEASE_MAX_MS - SLOW_RELEASE_MIN_MS) * self.memory;
        let step = |state: &mut f64, target: f64, release: f64| {
            let coefficient = if target > *state { attack } else { release };
            *state = target + (*state - target) * coefficient;
        };
        step(&mut self.fast_db, fast_target, self.fast_release);
        step(&mut self.slow_db, slow_target, one_pole(slow_release_ms, self.sample_rate));

        let reduction_db = self.fast_db + self.slow_db;
        self.max_reduction_db = self.max_reduction_db.max(reduction_db as f32);
        let wet_gain = db_to_gain(settings.gain_db as f64 - reduction_db);
        let mix = settings.mix.clamp(0.0, 1.0) as f64;
        frame.map(|sample| (sample as f64 * (1.0 - mix + mix * wet_gain)) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::character::test_signals::{rms_db, sine};

    const RATE: f32 = 48_000.0;

    /// Gain reduction left 1 s after a loud burst of the given length ends.
    fn reduction_after(burst_seconds: f64) -> f64 {
        let settings = VintageCompSettings { peak_reduction: 60.0, ..Default::default() };
        let mut comp = VintageComp::new(RATE);
        for frame in sine(1_000.0, 0.5, burst_seconds, RATE) {
            comp.process(frame, &settings);
        }
        let quiet = sine(1_000.0, 0.001, 1.0, RATE);
        let output: Vec<_> = quiet.iter().map(|f| comp.process(*f, &settings)).collect();
        let tail = &output[output.len() - 4_800..];
        rms_db(&quiet[quiet.len() - 4_800..]) - rms_db(tail)
    }

    #[test]
    fn long_compression_releases_more_slowly_than_a_short_burst() {
        let short = reduction_after(0.2);
        let long = reduction_after(6.0);
        assert!(long > short + 0.5, "short {short:.2} dB, long {long:.2} dB");
    }

    #[test]
    fn loud_signal_is_reduced_and_quiet_signal_is_not() {
        let settings = VintageCompSettings { peak_reduction: 60.0, ..Default::default() };
        let mut comp = VintageComp::new(RATE);
        let loud = sine(1_000.0, 0.5, 2.0, RATE);
        let out: Vec<_> = loud.iter().map(|f| comp.process(*f, &settings)).collect();
        assert!(rms_db(&loud[48_000..]) - rms_db(&out[48_000..]) > 3.0);

        let mut fresh = VintageComp::new(RATE);
        let quiet = sine(1_000.0, 0.001, 0.5, RATE);
        let out: Vec<_> = quiet.iter().map(|f| fresh.process(*f, &settings)).collect();
        assert!((rms_db(&quiet) - rms_db(&out)).abs() < 0.05);
    }
}
