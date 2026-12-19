//! Level-matched bypass: plays the dry input at the processed signal's loudness, so a comparison
//! is never won by "louder". A plugin with latency delays the dry input by that latency first.

use crate::filters::FractionalDelay;

/// The match follows loudness over this long, so it doesn't pump with the playing.
const MATCH_SECONDS: f64 = 0.4;
const MAX_GAIN_DB: f64 = 24.0;

#[derive(Clone, Debug, Default)]
pub struct LevelMatch {
    input_power: f64,
    output_power: f64,
    coefficient: f64,
}

impl LevelMatch {
    pub fn new(sample_rate: f64) -> Self {
        Self { coefficient: (-1.0 / (MATCH_SECONDS * sample_rate)).exp(), ..Self::default() }
    }

    /// Returns `dry` scaled to `processed`'s level (both stereo frames at the same moment).
    pub fn process(&mut self, dry: [f32; 2], processed: [f32; 2]) -> [f32; 2] {
        let power = |frame: [f32; 2]| 0.5 * (frame[0] as f64 * frame[0] as f64 + frame[1] as f64 * frame[1] as f64);
        let c = self.coefficient;
        self.input_power = power(dry) + (self.input_power - power(dry)) * c;
        self.output_power = power(processed) + (self.output_power - power(processed)) * c;
        let gain = self.gain();
        dry.map(|sample| (sample as f64 * gain) as f32)
    }

    /// The gain applied to the dry signal, at most ±24 dB.
    pub fn gain(&self) -> f64 {
        let limit = 10f64.powf(MAX_GAIN_DB / 20.0);
        ((self.output_power + 1e-12) / (self.input_power + 1e-12)).sqrt().clamp(1.0 / limit, limit)
    }

    pub fn gain_db(&self) -> f64 {
        20.0 * self.gain().log10()
    }
}

/// [`LevelMatch`] for a plugin with latency: the dry input is delayed by the latency first, so
/// bypass lines up in time with the processed signal.
pub struct DelayedLevelMatch {
    latency: usize,
    delays: [FractionalDelay; 2],
    level: LevelMatch,
}

impl DelayedLevelMatch {
    /// `latency` is also the longest latency [`Self::set_latency`] accepts.
    pub fn new(sample_rate: f64, latency: usize) -> Self {
        let delay = || FractionalDelay::new(latency + 1);
        Self { latency, delays: [delay(), delay()], level: LevelMatch::new(sample_rate) }
    }

    /// For plugins whose latency changes with a setting; at most the latency given to `new`.
    pub fn set_latency(&mut self, latency: usize) {
        self.latency = latency;
    }

    /// Returns the dry frame from `latency` samples ago, scaled to `processed`'s level.
    pub fn process(&mut self, input: [f32; 2], processed: [f32; 2]) -> [f32; 2] {
        let dry = [0, 1].map(|channel| {
            self.delays[channel].push(input[channel] as f64);
            self.delays[channel].at(self.latency) as f32
        });
        self.level.process(dry, processed)
    }

    pub fn gain_db(&self) -> f64 {
        self.level.gain_db()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_bypass_lines_up_with_the_latency() {
        let latency = 64;
        let mut matcher = DelayedLevelMatch::new(48_000.0, latency);
        let outputs: Vec<[f32; 2]> = (0..2 * latency).map(|n| matcher.process(if n == 0 { [1.0, -1.0] } else { [0.0; 2] }, [0.0; 2])).collect();
        let arrival = outputs.iter().position(|frame| frame[0] != 0.0);
        assert_eq!(arrival, Some(latency));
        assert!(outputs[latency][0] > 0.0 && outputs[latency][1] < 0.0);
    }

    #[test]
    fn dry_is_raised_to_the_processed_level() {
        let rate = 48_000.0;
        let mut matcher = LevelMatch::new(rate);
        for n in 0..48_000 {
            let x = (std::f64::consts::TAU * 440.0 * n as f64 / rate).sin() as f32 * 0.1;
            matcher.process([x, x], [x * 2.0, x * 2.0]);
        }
        assert!((matcher.gain_db() - 6.02).abs() < 0.1, "{}", matcher.gain_db());
    }

    #[test]
    fn gain_is_limited_when_the_output_is_silent() {
        let mut matcher = LevelMatch::new(48_000.0);
        for _ in 0..48_000 {
            matcher.process([0.5, 0.5], [0.0, 0.0]);
        }
        assert!((matcher.gain_db() + MAX_GAIN_DB).abs() < 0.01);
    }
}
