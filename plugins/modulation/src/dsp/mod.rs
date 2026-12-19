//! The audio chain: phaser → flanger → chorus → output. Numbers and sources: RESEARCH.md.

pub mod measure;
pub use polish_dsp::modulation::{comb, lfo, phaser};

pub use comb::{ChorusSettings, Comb, CombShape, FlangerSettings};
pub use lfo::Lfo;
pub use phaser::{Phaser, PhaserSettings, Stages};

use polish_dsp::units::db_to_gain;

pub type Frame = [f64; 2];

/// No look-ahead and no through-zero flanging, so nothing is delayed (RESEARCH.md "Shared").
pub const LATENCY_SAMPLES: usize = 0;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Settings {
    pub phaser: PhaserSettings,
    pub flanger: FlangerSettings,
    pub chorus: ChorusSettings,
    pub output_db: f64,
}

pub struct Engine {
    phaser: Phaser,
    flanger: Comb,
    chorus: Comb,
}

impl Engine {
    pub fn new(sample_rate: f64) -> Self {
        Self { phaser: Phaser::new(sample_rate), flanger: Comb::new(sample_rate), chorus: Comb::new(sample_rate) }
    }

    pub fn latency(&self) -> usize {
        LATENCY_SAMPLES
    }

    /// The three LFOs (phaser, flanger, chorus), for the graph.
    pub fn lfos(&self) -> [Lfo; 3] {
        [self.phaser.lfo, self.flanger.lfo, self.chorus.lfo]
    }

    pub fn process(&mut self, input: Frame, settings: &Settings) -> Frame {
        let mut frame = input;
        if settings.phaser.enabled {
            frame = self.phaser.process(frame, &settings.phaser);
        }
        if settings.flanger.enabled {
            frame = self.flanger.process(frame, &(&settings.flanger).into());
        }
        if settings.chorus.enabled {
            frame = self.chorus.process(frame, &(&settings.chorus).into());
        }
        let gain = db_to_gain(settings.output_db);
        [frame[0] * gain, frame[1] * gain]
    }
}

#[cfg(test)]
pub(crate) use polish_dsp::test_signals;

#[cfg(test)]
mod tests {
    use super::test_signals::RATE;
    use super::*;

    /// With every module on but dry (mix 0), an impulse leaves at the reported latency, at every rate.
    #[test]
    fn impulse_arrives_at_the_reported_latency() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            let mut settings = Settings::default();
            settings.phaser = PhaserSettings { enabled: true, mix: 0.0, ..settings.phaser };
            settings.flanger = FlangerSettings { enabled: true, mix: 0.0, ..settings.flanger };
            settings.chorus.mix = 0.0;
            let mut engine = Engine::new(rate);
            let output: Vec<f64> = (0..1_000).map(|n| engine.process([if n == 0 { 0.5 } else { 0.0 }; 2], &settings)[0]).collect();
            let loudest = output.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap().0;
            assert_eq!(loudest, LATENCY_SAMPLES, "at {rate} Hz");
            assert_eq!(engine.latency(), LATENCY_SAMPLES);
        }
    }

    /// All modules off is the identity, and Output scales.
    #[test]
    fn all_off_is_the_input() {
        let mut settings = Settings::default();
        settings.chorus.enabled = false;
        let mut engine = Engine::new(RATE);
        assert_eq!(engine.process([0.25, -0.5], &settings), [0.25, -0.5]);
        settings.output_db = -6.0206;
        let out = engine.process([0.5, 0.5], &settings);
        assert!((out[0] - 0.25).abs() < 1e-4);
    }
}
