//! Polish Dynamics' gate (shared with Polish Rig), with a range floor, hysteresis and hold (RESEARCH.md "Gate"). Its key reads the signal before
//! the plugin's look-ahead delay, so it opens just before a hit reaches the audio path.

use crate::units::{gain_to_db, one_pole};

pub type Frame = [f64; 2];
const SILENCE_DB: f64 = -150.0;

fn coefficient(ms: f64, rate: f64) -> f64 {
    one_pole(ms.max(0.001), rate)
}

fn amplitude_db(amplitude: f64) -> f64 {
    gain_to_db(amplitude.abs()).max(SILENCE_DB)
}

fn peak(frame: Frame) -> f64 {
    frame[0].abs().max(frame[1].abs())
}

fn scale(frame: Frame, gain: f64) -> Frame {
    [frame[0] * gain, frame[1] * gain]
}
use crate::filters::Filter;
use crate::units::db_to_gain;
use std::f64::consts::FRAC_1_SQRT_2;

/// Closes this far under the threshold, so a level hovering at it doesn't chatter (Polish Vocal).
pub const HYSTERESIS_DB: f64 = 4.0;
/// The key's peak detector: instant rise, falls over 20 ms, so a 25 Hz tone doesn't dip below the
/// threshold between its peaks.
const KEY_RELEASE_MS: f64 = 20.0;
/// Key filters are off at these settings.
pub const KEY_HIGH_PASS_OFF_HZ: f64 = 20.0;
pub const KEY_LOW_PASS_OFF_HZ: f64 = 20_000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GateSettings {
    pub enabled: bool,
    pub threshold_db: f64,
    /// How far a closed gate turns the signal down, dB (positive).
    pub range_db: f64,
    pub attack_ms: f64,
    pub hold_ms: f64,
    pub release_ms: f64,
    pub key_high_pass_hz: f64,
    pub key_low_pass_hz: f64,
    /// Key from the external sidechain input.
    pub external: bool,
}

impl Default for GateSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_db: -40.0,
            range_db: 40.0,
            attack_ms: 0.5,
            hold_ms: 50.0,
            release_ms: 150.0,
            key_high_pass_hz: KEY_HIGH_PASS_OFF_HZ,
            key_low_pass_hz: KEY_LOW_PASS_OFF_HZ,
            external: false,
        }
    }
}

pub struct Gate {
    rate: f64,
    high_pass: [Filter; 2],
    low_pass: [Filter; 2],
    tuned_hz: (f64, f64),
    key_level: f64,
    key_release: f64,
    open: bool,
    held_samples: usize,
    /// Linear gain between the floor and 1: amplitude then decays exponentially, like a drum.
    gain: f64,
}

impl Gate {
    pub fn new(rate: f64) -> Self {
        Self {
            rate,
            high_pass: [Filter::default(); 2],
            low_pass: [Filter::default(); 2],
            tuned_hz: (0.0, 0.0),
            key_level: 0.0,
            key_release: coefficient(KEY_RELEASE_MS, rate),
            open: false,
            held_samples: 0,
            gain: 1.0,
        }
    }

    fn filtered_key(&mut self, key: Frame, s: &GateSettings) -> Frame {
        let hz = (s.key_high_pass_hz, s.key_low_pass_hz);
        if hz != self.tuned_hz {
            self.tuned_hz = hz;
            for channel in 0..2 {
                self.high_pass[channel].retune(Filter::high_pass(hz.0, FRAC_1_SQRT_2, self.rate));
                self.low_pass[channel].retune(Filter::low_pass(hz.1.min(0.45 * self.rate), FRAC_1_SQRT_2, self.rate));
            }
        }
        std::array::from_fn(|channel| {
            let mut x = key[channel];
            if hz.0 > KEY_HIGH_PASS_OFF_HZ {
                x = self.high_pass[channel].process(x);
            }
            if hz.1 < KEY_LOW_PASS_OFF_HZ {
                x = self.low_pass[channel].process(x);
            }
            x
        })
    }

    /// Returns the frame, the reduction it applied (positive dB) and whether the gate is open.
    pub fn process(&mut self, input: Frame, key: Frame, s: &GateSettings) -> (Frame, f64, bool) {
        let key = peak(self.filtered_key(key, s));
        self.key_level = if key > self.key_level { key } else { key + (self.key_level - key) * self.key_release };
        let level = amplitude_db(self.key_level);
        if level > s.threshold_db {
            self.open = true;
            self.held_samples = 0;
        } else if level < s.threshold_db - HYSTERESIS_DB && self.open {
            self.held_samples += 1;
            if self.held_samples as f64 > s.hold_ms * 1e-3 * self.rate {
                self.open = false;
            }
        }
        let (target, time_ms) = if self.open { (1.0, s.attack_ms) } else { (db_to_gain(-s.range_db), s.release_ms) };
        self.gain = target + (self.gain - target) * coefficient(time_ms, self.rate);
        (scale(input, self.gain), -amplitude_db(self.gain), self.open)
    }
}
