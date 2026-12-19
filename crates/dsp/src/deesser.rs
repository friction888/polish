//! Split-band de-esser for any Polish plugin. It turns down only the band above the split frequency,
//! and only while that band is loud next to the whole signal: an "s", not a loud or bright voice
//! (detection as in US2022262387A1). Stereo-linked: one gain for both channels.
//!
//! Started as Polish Distortion's, fixed in Polish Vocal: the detector uses the same time for both
//! powers (the old fast-up/slow-down follower missed an "s" for ~100 ms after a loud vowel), and
//! below −70 dBFS nothing is reduced (silence used to read as "all sibilance").

use crate::filters::{Cascade, lr4_high, lr4_low};
use crate::units::{db_to_gain, one_pole};

/// The high band counts as sibilance once it comes within this many dB of the whole signal.
const THRESHOLD_DB: f64 = -6.0;
const RATIO: f64 = 4.0;
/// Both powers are averaged over this long, so their ratio follows the sound, not the detector.
const DETECTOR_MS: f64 = 5.0;
const ATTACK_MS: f64 = 1.0;
const RELEASE_MS: f64 = 60.0;
const SILENCE_POWER: f64 = 1e-12;
/// Below this level there is nothing to de-ess.
const FLOOR_POWER: f64 = 1e-7; // −70 dBFS

#[derive(Clone, Debug, Default)]
pub struct DeEsser {
    rate: f64,
    frequency_hz: f64,
    low: [Cascade<2>; 2],
    high: [Cascade<2>; 2],
    high_power: f64,
    total_power: f64,
    detector: f64,
    attack: f64,
    release: f64,
    reduction_db: f64,
}

fn mean_power(frame: [f64; 2]) -> f64 {
    0.5 * (frame[0] * frame[0] + frame[1] * frame[1])
}

impl DeEsser {
    pub fn new(rate: f64, frequency_hz: f64) -> Self {
        let mut deesser = Self::default();
        deesser.configure(rate, frequency_hz);
        deesser
    }

    /// Sets the sample rate and split frequency; does nothing (and keeps its state) when unchanged.
    pub fn configure(&mut self, rate: f64, frequency_hz: f64) {
        if rate == self.rate && frequency_hz == self.frequency_hz {
            return;
        }
        self.rate = rate;
        self.frequency_hz = frequency_hz;
        for channel in 0..2 {
            self.low[channel].retune(lr4_low(frequency_hz, rate));
            self.high[channel].retune(lr4_high(frequency_hz, rate));
        }
        self.detector = one_pole(DETECTOR_MS, rate);
        self.attack = one_pole(ATTACK_MS, rate);
        self.release = one_pole(RELEASE_MS, rate);
    }

    /// Returns the de-essed frame and the current reduction in dB (at most `range_db`).
    pub fn process(&mut self, frame: [f64; 2], range_db: f64) -> ([f64; 2], f64) {
        let low = [self.low[0].process(frame[0]), self.low[1].process(frame[1])];
        let high = [self.high[0].process(frame[0]), self.high[1].process(frame[1])];
        let c = self.detector;
        self.high_power = mean_power(high) + (self.high_power - mean_power(high)) * c;
        self.total_power = mean_power(frame) + (self.total_power - mean_power(frame)) * c;
        let excess_db = 10.0 * ((self.high_power + SILENCE_POWER) / (self.total_power + SILENCE_POWER)).log10() - THRESHOLD_DB;
        let target = if self.total_power < FLOOR_POWER { 0.0 } else { (excess_db * (1.0 - 1.0 / RATIO)).clamp(0.0, range_db.max(0.0)) };
        let time = if target > self.reduction_db { self.attack } else { self.release };
        self.reduction_db = target + (self.reduction_db - target) * time;
        let gain = db_to_gain(-self.reduction_db);
        ([low[0] + high[0] * gain, low[1] + high[1] * gain], self.reduction_db)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    const RATE: f64 = 48_000.0;
    const SPLIT_HZ: f64 = 5_000.0;
    const RANGE_DB: f64 = 6.0;

    fn tone(hz: f64, amplitude: f64, n: usize) -> f64 {
        amplitude * (TAU * hz * n as f64 / RATE).sin()
    }

    #[test]
    fn a_lone_hiss_is_reduced_and_a_bright_voice_is_not() {
        let mut deesser = DeEsser::new(RATE, SPLIT_HZ);
        let hiss: f64 = (0..24_000).map(|n| deesser.process([tone(7_000.0, 0.25, n); 2], RANGE_DB).1).last().unwrap();
        assert!(hiss > 3.0, "hiss reduced {hiss:.1} dB");
        let mut deesser = DeEsser::new(RATE, SPLIT_HZ);
        let voice = (0..24_000).map(|n| deesser.process([tone(300.0, 0.5, n) + tone(7_000.0, 0.02, n); 2], RANGE_DB).1).last().unwrap();
        assert!(voice < 0.1, "voice reduced {voice:.2} dB");
    }

    /// Vowel at −10 dBFS, then an "s" 9 dB under it (Polish Vocal's measured test levels). Measured
    /// 2026-11-09: this version reduces 2.6 dB after 20 ms; the old fast-up/slow-down detector still
    /// read 0 dB at 60 ms and started only at ~80 ms.
    #[test]
    fn an_s_right_after_a_loud_vowel_is_caught_within_20_ms() {
        let mut deesser = DeEsser::new(RATE, SPLIT_HZ);
        let vowel = (0.5 * RATE) as usize;
        let caught_by = vowel + (0.02 * RATE) as usize;
        let reduction = (0..caught_by)
            .map(|n| {
                let x = if n < vowel { tone(300.0, 0.316, n) } else { tone(7_000.0, 0.112, n) };
                deesser.process([x, x], RANGE_DB).1
            })
            .last()
            .unwrap();
        assert!(reduction > 2.0, "only {reduction:.1} dB 20 ms into the s");
    }

    #[test]
    fn silence_is_left_alone() {
        let mut deesser = DeEsser::new(RATE, SPLIT_HZ);
        let reduction = (0..24_000).map(|n| deesser.process([tone(7_000.0, 1e-5, n); 2], RANGE_DB).1).last().unwrap();
        assert_eq!(reduction, 0.0);
    }
}
