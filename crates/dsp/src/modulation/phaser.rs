//! Phaser: first-order allpasses swept in octaves by a sine LFO, feedback from the last stage to the
//! first, blended with the dry signal (Eichas et al. 2014's Phase 90; JOS PASP). N stages make N/2 notches.

use super::Frame;
use super::lfo::{Lfo, Smoothed, mix_gains};
#[cfg(feature = "params")]
use nice_plug::prelude::Enum;
use std::f64::consts::PI;

pub const MAX_STAGES: usize = 8;
/// Feedback is clamped here so the loop stays stable.
pub const MAX_FEEDBACK: f64 = 0.9;
/// Stage corners never go above this fraction of the sample rate (tan() blows up at Nyquist).
const HIGHEST_CORNER: f64 = 0.45;
const LOWEST_CORNER_HZ: f64 = 10.0;

#[cfg_attr(feature = "params", derive(Enum))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stages {
    #[cfg_attr(feature = "params", name = "4")]
    Four,
    #[cfg_attr(feature = "params", name = "6")]
    Six,
    #[cfg_attr(feature = "params", name = "8")]
    Eight,
}

impl Stages {
    pub fn count(self) -> usize {
        match self {
            Self::Four => 4,
            Self::Six => 6,
            Self::Eight => 8,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhaserSettings {
    pub enabled: bool,
    pub rate_hz: f64,
    /// Geometric centre of the stage corners' sweep.
    pub centre_hz: f64,
    /// Sweep width, octaves (half above, half below the centre).
    pub depth_octaves: f64,
    pub feedback: f64,
    pub stages: Stages,
    pub spread_degrees: f64,
    pub mix: f64,
}

impl Default for PhaserSettings {
    /// RESEARCH.md "Phaser".
    fn default() -> Self {
        Self { enabled: false, rate_hz: 0.78, centre_hz: 670.0, depth_octaves: 2.0, feedback: 0.0, stages: Stages::Four, spread_degrees: 90.0, mix: 0.5 }
    }
}

impl PhaserSettings {
    /// Stage corner of each channel at an LFO position, Hz.
    pub fn corners_hz(&self, lfo: &Lfo) -> [f64; 2] {
        lfo.values(self.spread_degrees).map(|value| self.centre_hz * 2f64.powf(0.5 * self.depth_octaves * value))
    }
}

/// Coefficient of the bilinear first-order allpass (a + z⁻¹)/(1 + a z⁻¹) with 90° at `corner_hz`.
pub fn allpass_coefficient(corner_hz: f64, sample_rate: f64) -> f64 {
    let corner = corner_hz.clamp(LOWEST_CORNER_HZ, HIGHEST_CORNER * sample_rate);
    let t = (PI * corner / sample_rate).tan();
    (t - 1.0) / (t + 1.0)
}

pub struct Phaser {
    sample_rate: f64,
    states: [[f64; MAX_STAGES]; 2],
    last: Frame,
    pub lfo: Lfo,
    centre: Smoothed,
    depth: Smoothed,
    feedback: Smoothed,
    mix: Smoothed,
}

impl Phaser {
    pub fn new(sample_rate: f64) -> Self {
        Self {
            sample_rate,
            states: [[0.0; MAX_STAGES]; 2],
            last: [0.0; 2],
            lfo: Lfo::default(),
            centre: Smoothed::new(sample_rate),
            depth: Smoothed::new(sample_rate),
            feedback: Smoothed::new(sample_rate),
            mix: Smoothed::new(sample_rate),
        }
    }

    pub fn process(&mut self, input: Frame, settings: &PhaserSettings) -> Frame {
        let smoothed = PhaserSettings {
            centre_hz: self.centre.next(settings.centre_hz),
            depth_octaves: self.depth.next(settings.depth_octaves),
            ..*settings
        };
        let feedback = self.feedback.next(settings.feedback.clamp(-MAX_FEEDBACK, MAX_FEEDBACK));
        let (dry, wet) = mix_gains(self.mix.next(settings.mix));
        let corners = smoothed.corners_hz(&self.lfo);
        let stages = settings.stages.count();
        let output = std::array::from_fn(|channel| {
            let a = allpass_coefficient(corners[channel], self.sample_rate);
            let mut signal = input[channel] + feedback * self.last[channel];
            for state in &mut self.states[channel][..stages] {
                let out = a * signal + *state;
                *state = signal - a * out;
                signal = out;
            }
            self.last[channel] = signal;
            dry * input[channel] + wet * signal
        });
        self.lfo.advance(settings.rate_hz, self.sample_rate);
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_signals::{RATE, sine, tone_db};

    fn frozen(mix: f64) -> PhaserSettings {
        PhaserSettings { enabled: true, rate_hz: 0.0, depth_octaves: 0.0, centre_hz: 1_000.0, mix, ..PhaserSettings::default() }
    }

    fn response_db(settings: &PhaserSettings, hz: f64) -> f64 {
        let mut phaser = Phaser::new(RATE);
        let output: Vec<Frame> = sine(hz, 0.5, 0.5).into_iter().map(|frame| phaser.process(frame, settings)).collect();
        tone_db(&output[(0.25 * RATE) as usize..], hz) - 20.0 * 0.5f64.log10()
    }

    /// Where 4 equal stages turn 180° and 540°: each stage at 45° / 135°, i.e. tan(πf/fs) = tan(πfc/fs)·tan(22.5° / 67.5°).
    fn notch_hz(stage_degrees: f64, corner_hz: f64) -> f64 {
        let warped = (PI * corner_hz / RATE).tan() * (0.5 * stage_degrees.to_radians()).tan();
        warped.atan() * RATE / PI
    }

    #[test]
    fn four_stages_notch_where_the_phase_says() {
        let settings = frozen(0.5);
        for stage_degrees in [45.0, 135.0] {
            let hz = notch_hz(stage_degrees, 1_000.0);
            assert!(response_db(&settings, hz) < -30.0, "{hz:.0} Hz: {}", response_db(&settings, hz));
        }
    }

    /// The allpass chain alone (mix 100 %) is flat.
    #[test]
    fn allpass_chain_is_flat() {
        let settings = frozen(1.0);
        for hz in [100.0, 1_000.0, 8_000.0] {
            assert!(response_db(&settings, hz).abs() < 0.01, "{hz} Hz");
        }
    }

    /// Mix 0 is the input, untouched.
    #[test]
    fn mix_zero_passes_the_input() {
        let mut phaser = Phaser::new(RATE);
        let settings = PhaserSettings { mix: 0.0, ..PhaserSettings::default() };
        for frame in sine(1_000.0, 0.5, 0.1) {
            assert_eq!(phaser.process(frame, &settings), frame);
        }
    }
}
