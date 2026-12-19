//! Transient shaper with two differential envelopes and no threshold (RESEARCH.md "Transient shaper").
//! Attack: a fast-attack envelope leads a slow-attack one while a hit rises. Sustain: a slow-release
//! envelope stays above a fast-release one while the hit decays. Each difference (dB) scales its gain.

use super::{Frame, amplitude_db, coefficient, peak, scale};
use polish_dsp::units::db_to_gain;

/// (attack, release) in ms for each envelope.
const ATTACK_FAST_MS: (f64, f64) = (0.5, 50.0);
const ATTACK_SLOW_MS: (f64, f64) = (20.0, 50.0);
const SUSTAIN_SHORT_MS: (f64, f64) = (0.5, 30.0);
const SUSTAIN_LONG_MS: (f64, f64) = (0.5, 300.0);
/// A difference this large (dB) gives ~63 % of the set gain (Mastering's Impact curve).
const DIFFERENCE_SCALE_DB: f64 = 12.0;
pub const MAX_AMOUNT_DB: f64 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShaperSettings {
    pub enabled: bool,
    /// ±12 dB on the rise of each hit.
    pub attack_db: f64,
    /// ±12 dB on its decay.
    pub sustain_db: f64,
    pub output_db: f64,
}

impl Default for ShaperSettings {
    fn default() -> Self {
        Self { enabled: false, attack_db: 0.0, sustain_db: 0.0, output_db: 0.0 }
    }
}

struct Envelope {
    value: f64,
    attack: f64,
    release: f64,
}

impl Envelope {
    fn new((attack_ms, release_ms): (f64, f64), rate: f64) -> Self {
        Self { value: 0.0, attack: coefficient(attack_ms, rate), release: coefficient(release_ms, rate) }
    }

    fn next(&mut self, level: f64) -> f64 {
        let c = if level > self.value { self.attack } else { self.release };
        self.value = level + (self.value - level) * c;
        amplitude_db(self.value)
    }
}

pub struct Shaper {
    attack_fast: Envelope,
    attack_slow: Envelope,
    sustain_short: Envelope,
    sustain_long: Envelope,
}

fn shaped_gain_db(amount_db: f64, difference_db: f64) -> f64 {
    amount_db.clamp(-MAX_AMOUNT_DB, MAX_AMOUNT_DB) * (1.0 - (-difference_db.max(0.0) / DIFFERENCE_SCALE_DB).exp())
}

impl Shaper {
    pub fn new(rate: f64) -> Self {
        Self {
            attack_fast: Envelope::new(ATTACK_FAST_MS, rate),
            attack_slow: Envelope::new(ATTACK_SLOW_MS, rate),
            sustain_short: Envelope::new(SUSTAIN_SHORT_MS, rate),
            sustain_long: Envelope::new(SUSTAIN_LONG_MS, rate),
        }
    }

    /// Returns the frame and the gain it applied (dB, + boosts), output trim not included.
    pub fn process(&mut self, input: Frame, s: &ShaperSettings) -> (Frame, f64) {
        let level = peak(input);
        let rise = self.attack_fast.next(level) - self.attack_slow.next(level);
        let fall = self.sustain_long.next(level) - self.sustain_short.next(level);
        let gain_db = shaped_gain_db(s.attack_db, rise) + shaped_gain_db(s.sustain_db, fall);
        (scale(input, db_to_gain(gain_db + s.output_db)), gain_db)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::test_signals::{RATE, hits, rms_db};

    const PERIOD: usize = 24_000;
    /// The first 15 ms of a hit counts as its attack; 100–300 ms in is its tail.
    const ONSET: std::ops::Range<usize> = 0..720;
    const TAIL: std::ops::Range<usize> = 4_800..14_400;

    fn render(attack_db: f64, sustain_db: f64) -> Vec<Frame> {
        let settings = ShaperSettings { enabled: true, attack_db, sustain_db, output_db: 0.0 };
        let mut shaper = Shaper::new(RATE);
        hits(6, PERIOD, 4_000.0, 0.3).iter().map(|f| shaper.process(*f, &settings).0).collect()
    }

    /// Level of a part of every hit after the first, relative to the unprocessed hits.
    fn change_db(output: &[Frame], part: std::ops::Range<usize>) -> f64 {
        let input = render(0.0, 0.0);
        let pick = |frames: &[Frame]| -> Vec<Frame> {
            (1..6).flat_map(|hit| frames[hit * PERIOD + part.start..hit * PERIOD + part.end].to_vec()).collect()
        };
        rms_db(&pick(output)) - rms_db(&pick(&input))
    }

    #[test]
    fn neutral_settings_are_transparent() {
        let settings = ShaperSettings { enabled: true, ..Default::default() };
        let mut shaper = Shaper::new(RATE);
        for frame in hits(2, PERIOD, 4_000.0, 0.3) {
            assert_eq!(shaper.process(frame, &settings).0, frame);
        }
    }

    #[test]
    fn attack_shapes_the_onset_and_sustain_the_tail() {
        let sharper = render(12.0, 0.0);
        let (onset, tail) = (change_db(&sharper, ONSET), change_db(&sharper, TAIL));
        assert!(onset > 3.0 && tail.abs() < 2.0, "attack +12: onset {onset:+.2} dB, tail {tail:+.2} dB");
        let softer = change_db(&render(-12.0, 0.0), ONSET);
        assert!(softer < -3.0, "attack −12: onset {softer:+.2} dB");
        let longer = render(0.0, 12.0);
        let (onset, tail) = (change_db(&longer, ONSET), change_db(&longer, TAIL));
        assert!(tail > 3.0 && onset.abs() < 1.5, "sustain +12: onset {onset:+.2} dB, tail {tail:+.2} dB");
        let shorter = change_db(&render(0.0, -12.0), TAIL);
        assert!(shorter < -3.0, "sustain −12: tail {shorter:+.2} dB");
    }
}
