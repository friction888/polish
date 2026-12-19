//! Doubler (two slowly drifting short delays, like a second take) and a tempo-synced delay send.
//! Numbers: RESEARCH.md "Modules".

use polish_dsp::units::one_pole;
use super::DoublerSettings;
use polish_dsp::filters::{Filter, FractionalDelay};
use std::f64::consts::{FRAC_1_SQRT_2, TAU};

/// 15–30 ms reads as a double, not an echo (ADT practice); one voice per side.
const VOICE_DELAYS_MS: [f64; 2] = [18.0, 26.0];
/// ±1.5 ms at 0.23 / 0.31 Hz → at most 2π·0.31·1.5 ms ≈ 0.29 % ≈ 5 cents of drift.
const VOICE_DEPTH_MS: f64 = 1.5;
const VOICE_RATES_HZ: [f64; 2] = [0.23, 0.31];

pub struct Doubler {
    rate: f64,
    line: FractionalDelay,
    phase: [f64; 2],
}

impl Doubler {
    pub fn new(rate: f64) -> Self {
        let longest = (VOICE_DELAYS_MS[1] + VOICE_DEPTH_MS) * 1e-3 * rate;
        Self { rate, line: FractionalDelay::new(longest.ceil() as usize + 2), phase: [0.0, 0.5 * TAU] }
    }

    /// Largest pitch drift of a voice, cents.
    #[cfg(test)]
    pub fn max_drift_cents() -> f64 {
        let slope = TAU * VOICE_RATES_HZ[1] * VOICE_DEPTH_MS * 1e-3;
        1200.0 * (1.0 + slope).log2()
    }

    pub fn process(&mut self, frame: [f64; 2], s: &DoublerSettings) -> [f64; 2] {
        self.line.push(0.5 * (frame[0] + frame[1]));
        let voices: [f64; 2] = std::array::from_fn(|voice| {
            self.phase[voice] = (self.phase[voice] + TAU * VOICE_RATES_HZ[voice] / self.rate) % TAU;
            let delay_ms = VOICE_DELAYS_MS[voice] + VOICE_DEPTH_MS * self.phase[voice].sin();
            self.line.read(delay_ms * 1e-3 * self.rate)
        });
        // Width 1: voice 1 left, voice 2 right; width 0: both in the middle.
        let (near, far) = (0.5 * (1.0 + s.width), 0.5 * (1.0 - s.width));
        let amount = s.amount.clamp(0.0, 1.0);
        [
            frame[0] + amount * (near * voices[0] + far * voices[1]),
            frame[1] + amount * (near * voices[1] + far * voices[0]),
        ]
    }
}

/// Ducking (This Is The Voice's design, RESEARCH.md "Part 1.5"): a level follower on the voice before
/// the effects; "presence" 0 → 1 as it rises from −50 to −30 dBFS; at Duck 100 % the echoes dip 10 dB
/// and the reverb 6 dB. Their releases (50 ms follower, 300 ms presence) still left 3.8 dB of dip half a
/// second into a gap; ours (user, 2026-11-19) let go within ≈ 0.4 s of the phrase's end.
const DUCK_FOLLOW_MS: (f64, f64) = (5.0, DUCK_FOLLOW_RELEASE_MS);
const DUCK_FOLLOW_RELEASE_MS: f64 = 20.0;
const DUCK_PRESENCE_DB: (f64, f64) = (-50.0, -30.0);
const DUCK_PRESENCE_MS: (f64, f64) = (10.0, DUCK_PRESENCE_FALL_MS);
const DUCK_PRESENCE_FALL_MS: f64 = 100.0;
pub const DUCK_ECHO_DB: f64 = 10.0;
pub const DUCK_REVERB_DB: f64 = 6.0;

/// Lowers the delay and reverb sends while the voice is singing; they come back between phrases.
pub struct Ducker {
    level: f64,
    presence: f64,
    follow: (f64, f64),
    rise_fall: (f64, f64),
}

impl Ducker {
    pub fn new(rate: f64) -> Self {
        Self {
            level: 0.0,
            presence: 0.0,
            follow: (one_pole(DUCK_FOLLOW_MS.0, rate), one_pole(DUCK_FOLLOW_MS.1, rate)),
            rise_fall: (one_pole(DUCK_PRESENCE_MS.0, rate), one_pole(DUCK_PRESENCE_MS.1, rate)),
        }
    }

    /// Feed the voice before the effects; returns (echo dip, reverb dip) in positive dB.
    pub fn process(&mut self, frame: [f64; 2], duck: f64) -> (f64, f64) {
        let peak = frame[0].abs().max(frame[1].abs());
        let c = if peak > self.level { self.follow.0 } else { self.follow.1 };
        self.level = peak + (self.level - peak) * c;
        let db = 20.0 * self.level.max(1e-10).log10();
        let target = ((db - DUCK_PRESENCE_DB.0) / (DUCK_PRESENCE_DB.1 - DUCK_PRESENCE_DB.0)).clamp(0.0, 1.0);
        let c = if target > self.presence { self.rise_fall.0 } else { self.rise_fall.1 };
        self.presence = target + (self.presence - target) * c;
        let amount = duck.clamp(0.0, 1.0) * self.presence;
        (amount * DUCK_ECHO_DB, amount * DUCK_REVERB_DB)
    }
}

/// Longest echo: a half note at 30 BPM.
const MAX_DELAY_S: f64 = 4.0;
/// Each repeat gets darker and thinner, so echoes stay behind the voice (practice).
const FEEDBACK_HIGH_PASS_HZ: f64 = 200.0;
const FEEDBACK_LOW_PASS_HZ: f64 = 4_500.0;
pub const MAX_FEEDBACK: f64 = 0.9;
/// Tempo changes glide over this long instead of clicking.
const TIME_GLIDE_S: f64 = 0.05;

pub struct Delay {
    rate: f64,
    line: FractionalDelay,
    high_pass: Filter,
    low_pass: Filter,
    target_samples: f64,
    samples: f64,
    glide: f64,
}

impl Delay {
    pub fn new(rate: f64) -> Self {
        Self {
            rate,
            line: FractionalDelay::new((MAX_DELAY_S * rate) as usize),
            high_pass: Filter::high_pass(FEEDBACK_HIGH_PASS_HZ, FRAC_1_SQRT_2, rate),
            low_pass: Filter::low_pass(FEEDBACK_LOW_PASS_HZ, FRAC_1_SQRT_2, rate),
            target_samples: 0.0,
            samples: 0.0,
            glide: (-1.0 / (TIME_GLIDE_S * rate)).exp(),
        }
    }

    pub fn set_time(&mut self, seconds: f64) {
        self.target_samples = (seconds.min(MAX_DELAY_S) * self.rate).max(1.0);
        if self.samples == 0.0 {
            self.samples = self.target_samples;
        }
    }

    /// The echoes only (filtered), the same on both sides.
    pub fn process(&mut self, frame: [f64; 2], feedback: f64) -> [f64; 2] {
        self.samples = self.target_samples + (self.samples - self.target_samples) * self.glide;
        let echo = self.line.read(self.samples - 1.0);
        let filtered = self.low_pass.process(self.high_pass.process(echo));
        self.line.push(0.5 * (frame[0] + frame[1]) + feedback.clamp(0.0, MAX_FEEDBACK) * filtered);
        [filtered, filtered]
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_signal::*;
    use super::*;

    #[test]
    fn doubler_stays_bounded_and_drifts_only_a_few_cents() {
        let s = DoublerSettings { on: true, amount: 1.0, width: 1.0 };
        let mut doubler = Doubler::new(RATE);
        let mut peak: f64 = 0.0;
        for n in 0..(30.0 * RATE) as usize {
            let y = doubler.process([sine(440.0, 0.5, n); 2], &s);
            assert!(y[0].is_finite() && y[1].is_finite());
            peak = peak.max(y[0].abs()).max(y[1].abs());
        }
        let cents = Doubler::max_drift_cents();
        println!("doubler: peak {peak:.2} for a 0.5 sine at amount 100 %, drift ≤ {cents:.1} cents");
        // Lead + one voice at most.
        assert!(peak <= 1.0 + 1e-6, "peak {peak}");
        assert!(cents < 6.0);
    }

    #[test]
    fn delay_lands_on_the_beat_and_dies_away() {
        let mut delay = Delay::new(RATE);
        // 1/8 at 120 BPM = 250 ms.
        delay.set_time(0.5 * 60.0 / 120.0);
        let response: Vec<f64> = (0..(30.0 * RATE) as usize).map(|n| delay.process(if n == 0 { [1.0; 2] } else { [0.0; 2] }, MAX_FEEDBACK)[0]).collect();
        let expected = (0.25 * RATE) as usize;
        let first = response.iter().position(|x| x.abs() > 0.01).unwrap();
        println!("delay: first echo {:.1} ms after the input (expected 250 ms)", first as f64 / RATE * 1000.0);
        assert!(first.abs_diff(expected) < (0.002 * RATE) as usize, "first echo at {first}");
        assert!(response.iter().all(|x| x.is_finite()));
        let tail = rms_db(&response[(29.0 * RATE) as usize..]);
        assert!(tail < -60.0, "still {tail:.1} dB after 30 s at the highest feedback");
    }
}
