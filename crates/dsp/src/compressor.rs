//! Feed-forward compressor core (Giannoulis, Massberg & Reiss, JAES 2012) and the 4-band
//! multiband compressor built on it.
//!
//! The level is measured in dB, the soft-knee gain computer gives the static gain reduction, and
//! attack/release smoothing is applied to that reduction in the log domain.

use crate::units::{db_to_gain, gain_to_db, one_pole_f32};
use crate::crossover::{BAND_COUNT, CROSSOVER_COUNT, Crossover};

const STEREO: usize = 2;
/// Fixed soft knee; wide enough to sound smooth on a mix bus.
pub const KNEE_DB: f32 = 6.0;
const SILENCE_DB: f32 = -150.0;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CompressorSettings {
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
}

impl Default for CompressorSettings {
    fn default() -> Self {
        Self {
            threshold_db: 0.0,
            ratio: 2.0,
            attack_ms: 10.0,
            release_ms: 150.0,
            makeup_db: 0.0,
        }
    }
}

/// Static gain reduction (positive dB) for an input level, with a quadratic soft knee.
pub fn static_gain_reduction_db(level_db: f32, threshold_db: f32, ratio: f32, knee_db: f32) -> f32 {
    let overshoot = level_db - threshold_db;
    let slope = 1.0 - 1.0 / ratio;
    if 2.0 * overshoot <= -knee_db {
        0.0
    } else if 2.0 * overshoot < knee_db {
        slope * (overshoot + knee_db / 2.0).powi(2) / (2.0 * knee_db)
    } else {
        slope * overshoot
    }
}

/// Smoothed gain reduction for one detector signal.
/// (attack ms, release ms, sample rate).
type FollowerTiming = (f32, f32, f32);

#[derive(Default)]
pub struct GainReductionFollower {
    reduction_db: f32,
    /// (attack ms, release ms, rate) and their one-pole coefficients, recomputed only when they change.
    coefficients: Option<(FollowerTiming, (f32, f32))>,
}


impl GainReductionFollower {
    /// Feeds one detector level (dB) and returns the smoothed gain reduction (positive dB).
    pub fn next(&mut self, level_db: f32, settings: &CompressorSettings, sample_rate: f32) -> f32 {
        let target = static_gain_reduction_db(level_db, settings.threshold_db, settings.ratio, KNEE_DB);
        let key = (settings.attack_ms, settings.release_ms, sample_rate);
        let (attack, release) = match self.coefficients {
            Some((cached, coefficients)) if cached == key => coefficients,
            _ => {
                let coefficients = (one_pole_f32(key.0.max(0.01), sample_rate), one_pole_f32(key.1.max(0.01), sample_rate));
                self.coefficients = Some((key, coefficients));
                coefficients
            }
        };
        let coefficient = if target > self.reduction_db { attack } else { release };
        self.reduction_db = target + (self.reduction_db - target) * coefficient;
        self.reduction_db
    }
}

pub fn level_db(amplitude: f64) -> f32 {
    gain_to_db(amplitude.abs()).max(SILENCE_DB as f64) as f32
}


/// Stereo-linked compressor applied per crossover band.
pub struct MultibandCompressor {
    sample_rate: f32,
    crossover: Crossover,
    followers: [GainReductionFollower; BAND_COUNT],
    gain_reduction_db: [f32; BAND_COUNT],
}

impl MultibandCompressor {
    pub fn new(crossovers_hz: [f32; CROSSOVER_COUNT], sample_rate: f32) -> Self {
        Self {
            sample_rate,
            crossover: Crossover::new(crossovers_hz, sample_rate),
            followers: Default::default(),
            gain_reduction_db: [0.0; BAND_COUNT],
        }
    }

    pub fn set_crossovers(&mut self, crossovers_hz: [f32; CROSSOVER_COUNT]) {
        self.crossover.set_frequencies(crossovers_hz, self.sample_rate);
    }

    /// Largest gain reduction per band since the last call, in positive dB.
    pub fn take_gain_reduction_db(&mut self) -> [f32; BAND_COUNT] {
        std::mem::take(&mut self.gain_reduction_db)
    }

    pub fn process(&mut self, frame: [f32; STEREO], bands: &[CompressorSettings; BAND_COUNT]) -> [f32; STEREO] {
        let mut output = [0.0f64; STEREO];
        for (index, band) in self.crossover.split(frame).iter().enumerate() {
            let settings = &bands[index];
            let peak = band[0].abs().max(band[1].abs());
            let reduction = self.followers[index].next(level_db(peak), settings, self.sample_rate);
            self.gain_reduction_db[index] = self.gain_reduction_db[index].max(reduction);
            let gain = db_to_gain((settings.makeup_db - reduction) as f64);
            for channel in 0..STEREO {
                output[channel] += band[channel] * gain;
            }
        }
        output.map(|sample| sample as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    #[test]
    fn follower_matches_per_sample_coefficients_when_times_change() {
        let mut follower = GainReductionFollower::default();
        let mut expected = 0.0f32;
        for n in 0..3_000 {
            let settings = CompressorSettings { attack_ms: 1.0 + (n / 1_000) as f32, release_ms: 50.0 * (1 + n / 700) as f32, ..Default::default() };
            let level_db = if (n / 200) % 2 == 0 { -5.0 } else { -40.0 };
            let target = static_gain_reduction_db(level_db, settings.threshold_db, settings.ratio, KNEE_DB);
            let time_ms = if target > expected { settings.attack_ms } else { settings.release_ms };
            expected = target + (expected - target) * (-1.0 / (time_ms.max(0.01) * 0.001 * RATE)).exp();
            assert_eq!(follower.next(level_db, &settings, RATE), expected, "sample {n}");
        }
    }
    const TOLERANCE_DB: f32 = 0.01;

    #[test]
    fn knee_joins_both_straight_segments() {
        let (threshold, ratio) = (-20.0, 4.0);
        assert_eq!(static_gain_reduction_db(-30.0, threshold, ratio, KNEE_DB), 0.0);
        let at_upper_knee_edge = static_gain_reduction_db(threshold + KNEE_DB / 2.0, threshold, ratio, KNEE_DB);
        assert!((at_upper_knee_edge - 0.75 * KNEE_DB / 2.0).abs() < 1e-5);
        assert!((static_gain_reduction_db(0.0, threshold, ratio, KNEE_DB) - 15.0).abs() < 1e-5);
    }

    /// Feeding a constant level until settled must land exactly on the static curve.
    #[test]
    fn settled_output_follows_the_static_curve_plus_makeup() {
        let settings = CompressorSettings {
            threshold_db: -18.0,
            ratio: 3.0,
            makeup_db: 2.0,
            ..CompressorSettings::default()
        };
        for input_db in [-40.0f32, -20.0, -18.0, -16.0, -6.0, 0.0] {
            let mut follower = GainReductionFollower::default();
            let mut reduction = 0.0;
            for _ in 0..RATE as usize * 2 {
                reduction = follower.next(input_db, &settings, RATE);
            }
            let output_db = input_db - reduction + settings.makeup_db;
            let expected = input_db
                - static_gain_reduction_db(input_db, settings.threshold_db, settings.ratio, KNEE_DB)
                + settings.makeup_db;
            assert!((output_db - expected).abs() <= TOLERANCE_DB, "{input_db} dB in → {output_db}, want {expected}");
        }
    }

    #[test]
    fn attack_is_faster_than_release() {
        let settings = CompressorSettings {
            threshold_db: -30.0,
            attack_ms: 1.0,
            release_ms: 500.0,
            ..CompressorSettings::default()
        };
        let mut follower = GainReductionFollower::default();
        let ten_ms = (0.01 * RATE) as usize;
        let attacked = (0..ten_ms).map(|_| follower.next(0.0, &settings, RATE)).last().unwrap();
        let released = (0..ten_ms).map(|_| follower.next(-80.0, &settings, RATE)).last().unwrap();
        assert!(attacked > 14.0, "attack reached only {attacked} dB of 15");
        assert!(released > 0.9 * attacked, "release fell to {released} within 10 ms");
    }

    #[test]
    fn multiband_with_threshold_above_signal_is_transparent_in_magnitude() {
        let mut compressor = MultibandCompressor::new(crate::crossover::DEFAULT_CROSSOVERS_HZ, RATE);
        let bands = [CompressorSettings::default(); BAND_COUNT]; // threshold 0 dBFS
        let mut input_power = 0.0f64;
        let mut output_power = 0.0f64;
        for n in 0..RATE as usize {
            let input = 0.1 * (std::f32::consts::TAU * 440.0 * n as f32 / RATE).sin();
            let [left, _] = compressor.process([input, input], &bands);
            if n > RATE as usize / 2 {
                input_power += (input as f64).powi(2);
                output_power += (left as f64).powi(2);
            }
        }
        let gain_db = 10.0 * (output_power / input_power).log10();
        assert!(gain_db.abs() < 0.01, "gain {gain_db}");
        assert_eq!(compressor.take_gain_reduction_db(), [0.0; BAND_COUNT]);
    }
}
