//! Ducking: the echoes dip while the input plays and come back in the gaps. Polish Vocal's measured
//! ducker (`plugins/vocal/src/dsp/space.rs`, user 2026-11-19) with a threshold instead of its fixed
//! −30 dBFS, so it works on any source. RESEARCH.md "Modules".

use polish_dsp::units::one_pole;

/// Dip at Duck 100 % (This Is The Voice's echo depth).
pub const MAX_DIP_DB: f64 = 10.0;
/// "Presence" rises from 0 to 1 over this many dB below the threshold.
const PRESENCE_SPAN_DB: f64 = 20.0;
const FOLLOW_MS: (f64, f64) = (5.0, 20.0);
const PRESENCE_MS: (f64, f64) = (10.0, 100.0);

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
            follow: (one_pole(FOLLOW_MS.0, rate), one_pole(FOLLOW_MS.1, rate)),
            rise_fall: (one_pole(PRESENCE_MS.0, rate), one_pole(PRESENCE_MS.1, rate)),
        }
    }

    /// Feed the input; returns the echo dip in positive dB.
    pub fn process(&mut self, frame: [f64; 2], amount: f64, threshold_db: f64) -> f64 {
        let peak = frame[0].abs().max(frame[1].abs());
        let c = if peak > self.level { self.follow.0 } else { self.follow.1 };
        self.level = peak + (self.level - peak) * c;
        let db = 20.0 * self.level.max(1e-10).log10();
        let target = ((db - threshold_db) / PRESENCE_SPAN_DB + 1.0).clamp(0.0, 1.0);
        let c = if target > self.presence { self.rise_fall.0 } else { self.rise_fall.1 };
        self.presence = target + (self.presence - target) * c;
        amount.clamp(0.0, 1.0) * self.presence * MAX_DIP_DB
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::test_signals::{RATE, sine};

    #[test]
    fn dips_while_playing_and_lets_go_in_the_gap() {
        let mut ducker = Ducker::new(RATE);
        let playing = 2 * RATE as usize;
        let mut dips = Vec::new();
        for n in 0..3 * RATE as usize {
            let x = if n < playing { sine(440.0, 0.25, n) } else { 0.0 };
            dips.push(ducker.process([x, x], 1.0, -30.0));
        }
        let back = dips[playing..].iter().position(|&dip| dip < 0.5).unwrap() as f64 / RATE;
        println!("duck: {:.1} dB while playing, back within 0.5 dB {back:.2} s after", dips[playing - 1]);
        assert!((dips[playing - 1] - MAX_DIP_DB).abs() < 0.1);
        assert!(back < 0.4, "{back}");
        // A quiet input under threshold − 20 dB never dips.
        let mut quiet = Ducker::new(RATE);
        assert!((0..RATE as usize).all(|n| quiet.process([sine(440.0, 0.01, n); 2], 1.0, -10.0) == 0.0));
    }
}
