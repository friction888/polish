//! Tape machine colour, following ChowTape's signal order (GPL-3.0, behaviour only, no code ported):
//! pre-emphasis → saturation → exact de-emphasis → head bump → HF loss.
//! Speed sets the head-bump frequency and how much top end the tape loses.
//!
//! ponytail: the saturation is a memoryless tanh, not a Jiles–Atherton hysteresis solver. Upgrade path: port ChowTape's RK4 J-A model for Render quality.

use super::{STEREO, StereoBiquad};
use crate::equalizer::BandShape;

/// Pre-emphasis shelf: highs are saturated harder, then restored, as on a real recorder.
const EMPHASIS_HZ: f32 = 3_000.0;
const EMPHASIS_DB: f32 = 6.0;
const EMPHASIS_Q: f32 = 0.7;
const HEAD_BUMP_DB: f32 = 2.0;
/// Where 0 dB drive sits on the tape's curve: tuned so a mastered programme (−14 dBFS RMS multitone)
/// measures ~0.45 % distortion at 0 dB and ~3 % around +7.5 dB, like real tape at its reference and
/// maximum output levels (RTM LPR35 datasheet, TUNING_RESEARCH.md).
const TAPE_HEADROOM: f64 = 0.41;
const HEAD_BUMP_Q: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TapeSpeed {
    Ips7_5,
    Ips15,
    Ips30,
}

impl TapeSpeed {
    /// Head bump centre: it moves up with tape speed.
    fn head_bump_hz(self) -> f32 {
        match self {
            Self::Ips7_5 => 40.0,
            Self::Ips15 => 60.0,
            Self::Ips30 => 100.0,
        }
    }

    /// HF loss as a high shelf: (corner Hz, cut dB).
    fn hf_loss(self) -> (f32, f32) {
        match self {
            Self::Ips7_5 => (8_000.0, -4.0),
            Self::Ips15 => (12_000.0, -2.0),
            Self::Ips30 => (16_000.0, -0.75),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TapeSettings {
    /// Drive into the tape in dB; louder level is compensated, only the saturation changes.
    pub drive_db: f32,
    pub speed: TapeSpeed,
    /// 0–1: head bump and HF loss amount.
    pub color: f32,
    /// 0–1 dry/wet.
    pub mix: f32,
}

impl Default for TapeSettings {
    fn default() -> Self {
        Self { drive_db: 3.0, speed: TapeSpeed::Ips15, color: 0.5, mix: 1.0 }
    }
}

pub struct Tape {
    pre_emphasis: StereoBiquad,
    de_emphasis: StereoBiquad,
    head_bump: StereoBiquad,
    hf_loss: StereoBiquad,
}

impl Tape {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            pre_emphasis: StereoBiquad::new(sample_rate),
            de_emphasis: StereoBiquad::new(sample_rate),
            head_bump: StereoBiquad::new(sample_rate),
            hf_loss: StereoBiquad::new(sample_rate),
        }
    }

    pub fn process(&mut self, frame: [f32; STEREO], settings: &TapeSettings) -> [f32; STEREO] {
        let dry = frame.map(f64::from);
        self.pre_emphasis.set(BandShape::HighShelf, EMPHASIS_HZ, EMPHASIS_DB, EMPHASIS_Q);
        self.de_emphasis.set(BandShape::HighShelf, EMPHASIS_HZ, -EMPHASIS_DB, EMPHASIS_Q);
        let color = settings.color.clamp(0.0, 1.0);
        self.head_bump.set(BandShape::Bell, settings.speed.head_bump_hz(), HEAD_BUMP_DB * color, HEAD_BUMP_Q);
        let (loss_hz, loss_db) = settings.speed.hf_loss();
        self.hf_loss.set(BandShape::HighShelf, loss_hz, loss_db * color, EMPHASIS_Q);

        let drive = 10f64.powf(settings.drive_db as f64 / 20.0) * TAPE_HEADROOM;
        let emphasised = self.pre_emphasis.process(dry);
        let saturated = emphasised.map(|sample| (drive * sample).tanh() / drive);
        let wet = self.hf_loss.process(self.head_bump.process(self.de_emphasis.process(saturated)));
        let mix = settings.mix.clamp(0.0, 1.0) as f64;
        [0, 1].map(|c| (dry[c] * (1.0 - mix) + wet[c] * mix) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::character::test_signals::{rms_db, sine, tone_amplitude};

    const RATE: f32 = 48_000.0;

    fn gain_db(frequency_hz: f64, settings: &TapeSettings, amplitude: f64) -> f64 {
        let mut tape = Tape::new(RATE);
        let input = sine(frequency_hz, amplitude, 0.5, RATE);
        let out: Vec<_> = input.iter().map(|f| tape.process(*f, settings)).collect();
        rms_db(&out[12_000..]) - rms_db(&input[12_000..])
    }

    #[test]
    fn slow_tape_loses_more_top_end_than_fast_tape() {
        let slow = TapeSettings { speed: TapeSpeed::Ips7_5, color: 1.0, drive_db: 0.0, ..Default::default() };
        let fast = TapeSettings { speed: TapeSpeed::Ips30, ..slow };
        let slow_loss = gain_db(14_000.0, &slow, 0.01);
        let fast_loss = gain_db(14_000.0, &fast, 0.01);
        assert!(slow_loss < fast_loss - 1.5, "7.5 ips {slow_loss:.2} dB, 30 ips {fast_loss:.2} dB");
    }

    #[test]
    fn quiet_midrange_passes_nearly_unchanged() {
        let settings = TapeSettings { color: 0.0, ..Default::default() };
        assert!(gain_db(1_000.0, &settings, 0.001).abs() < 0.2);
    }

    #[test]
    fn drive_adds_odd_harmonics() {
        let measure = |drive_db| {
            let settings = TapeSettings { drive_db, color: 0.0, ..Default::default() };
            let mut tape = Tape::new(RATE);
            let out: Vec<_> = sine(500.0, 0.5, 0.5, RATE).iter().map(|f| tape.process(*f, &settings)).collect();
            tone_amplitude(&out[12_000..], 1_500.0, RATE) / tone_amplitude(&out[12_000..], 500.0, RATE)
        };
        assert!(measure(12.0) > 4.0 * measure(0.0));
    }
}
