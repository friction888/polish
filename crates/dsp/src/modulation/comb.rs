//! Chorus and flanger: one modulated delay per channel, blended with the dry signal, with optional
//! feedback (a flanger's comb; Dattorro 1997, JOS PASP). The delay is read with
//! `polish_dsp::filters::FractionalDelay`'s cubic interpolation.

use super::Frame;
use super::lfo::{Lfo, Smoothed, mix_gains};
use crate::filters::FractionalDelay;

/// Longest centre + peak any knob can ask for (chorus 30 + 8 ms), with room to spare.
const MAX_DELAY_MS: f64 = 40.0;
/// Feedback is clamped here so the comb always stays stable (|g| < 1, JOS).
pub const MAX_FEEDBACK: f64 = 0.95;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChorusSettings {
    pub enabled: bool,
    pub rate_hz: f64,
    /// Centre of the sweep.
    pub delay_ms: f64,
    /// Peak excursion either side of the centre.
    pub depth_ms: f64,
    pub spread_degrees: f64,
    pub mix: f64,
}

impl Default for ChorusSettings {
    /// RESEARCH.md "Chorus".
    fn default() -> Self {
        Self { enabled: true, rate_hz: 0.5, delay_ms: 7.0, depth_ms: 1.47, spread_degrees: 90.0, mix: 0.39 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlangerSettings {
    pub enabled: bool,
    pub rate_hz: f64,
    /// Shortest delay of the sweep.
    pub delay_ms: f64,
    /// Sweep width: the delay moves from `delay_ms` to `delay_ms + depth_ms`.
    pub depth_ms: f64,
    /// −1…1 (clamped to ±`MAX_FEEDBACK`).
    pub feedback: f64,
    pub spread_degrees: f64,
    pub mix: f64,
}

impl Default for FlangerSettings {
    /// RESEARCH.md "Flanger".
    fn default() -> Self {
        Self { enabled: false, rate_hz: 0.2, delay_ms: 1.0, depth_ms: 7.4, feedback: -0.71, spread_degrees: 0.0, mix: 0.5 }
    }
}

/// The comb's shape in one form for both modules.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CombShape {
    pub rate_hz: f64,
    pub centre_ms: f64,
    pub peak_ms: f64,
    pub feedback: f64,
    pub spread_degrees: f64,
    pub mix: f64,
}

impl From<&ChorusSettings> for CombShape {
    fn from(s: &ChorusSettings) -> Self {
        Self { rate_hz: s.rate_hz, centre_ms: s.delay_ms, peak_ms: s.depth_ms, feedback: 0.0, spread_degrees: s.spread_degrees, mix: s.mix }
    }
}

impl From<&FlangerSettings> for CombShape {
    fn from(s: &FlangerSettings) -> Self {
        let half = 0.5 * s.depth_ms;
        Self { rate_hz: s.rate_hz, centre_ms: s.delay_ms + half, peak_ms: half, feedback: s.feedback, spread_degrees: s.spread_degrees, mix: s.mix }
    }
}

impl CombShape {
    /// Delay of each channel, ms, at an LFO position.
    pub fn delays_ms(&self, lfo: &Lfo) -> [f64; 2] {
        lfo.values(self.spread_degrees).map(|value| self.centre_ms + self.peak_ms * value)
    }
}

pub struct Comb {
    sample_rate: f64,
    lines: [FractionalDelay; 2],
    pub lfo: Lfo,
    centre: Smoothed,
    peak: Smoothed,
    feedback: Smoothed,
    mix: Smoothed,
}

impl Comb {
    pub fn new(sample_rate: f64) -> Self {
        let capacity = (MAX_DELAY_MS * 1e-3 * sample_rate).ceil() as usize + 2;
        Self {
            sample_rate,
            lines: [FractionalDelay::new(capacity), FractionalDelay::new(capacity)],
            lfo: Lfo::default(),
            centre: Smoothed::new(sample_rate),
            peak: Smoothed::new(sample_rate),
            feedback: Smoothed::new(sample_rate),
            mix: Smoothed::new(sample_rate),
        }
    }

    pub fn process(&mut self, input: Frame, shape: &CombShape) -> Frame {
        let smoothed = CombShape {
            centre_ms: self.centre.next(shape.centre_ms),
            peak_ms: self.peak.next(shape.peak_ms),
            feedback: self.feedback.next(shape.feedback.clamp(-MAX_FEEDBACK, MAX_FEEDBACK)),
            mix: self.mix.next(shape.mix),
            ..*shape
        };
        let delays = smoothed.delays_ms(&self.lfo);
        let (dry, wet) = mix_gains(smoothed.mix);
        let output = std::array::from_fn(|channel| {
            let line = &mut self.lines[channel];
            // The newest sample in the line is one sample old, so read one sample less.
            let samples = (delays[channel] * 1e-3 * self.sample_rate - 1.0).max(1.0);
            let delayed = line.read(samples);
            line.push(input[channel] + smoothed.feedback * delayed);
            dry * input[channel] + wet * delayed
        });
        self.lfo.advance(shape.rate_hz, self.sample_rate);
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_signals::{RATE, sine, tone_db};

    fn frozen(centre_ms: f64, feedback: f64) -> CombShape {
        CombShape { rate_hz: 0.0, centre_ms, peak_ms: 0.0, feedback, spread_degrees: 0.0, mix: 0.5 }
    }

    fn response_db(shape: &CombShape, hz: f64) -> f64 {
        let mut comb = Comb::new(RATE);
        let output: Vec<Frame> = sine(hz, 0.5, 1.0).into_iter().map(|frame| comb.process(frame, shape)).collect();
        tone_db(&output[(0.5 * RATE) as usize..], hz) - 20.0 * 0.5f64.log10()
    }

    /// A frozen 1 ms comb at 50 % mix notches 500 Hz and peaks at 1 kHz (+3 dB on the equal-power law).
    #[test]
    fn frozen_flanger_notches_where_the_comb_says() {
        let shape = frozen(1.0, 0.0);
        assert!(response_db(&shape, 500.0) < -30.0, "notch {}", response_db(&shape, 500.0));
        assert!((response_db(&shape, 1_000.0) - 3.01).abs() < 0.1);
    }

    /// Feedback g lifts the comb's peak: there the wet path is 1/(1−g), so the output is dry + wet/(1−g).
    #[test]
    fn feedback_raises_the_peaks_as_derived() {
        let g = 0.71;
        let shape = frozen(1.0, g);
        let (dry, wet) = mix_gains(0.5);
        let expected = 20.0 * (dry + wet / (1.0 - g)).log10();
        assert!((response_db(&shape, 1_000.0) - expected).abs() < 0.2, "{} vs {expected}", response_db(&shape, 1_000.0));
    }

    /// At the most feedback allowed, a loud input for 10 s stays finite and bounded.
    #[test]
    fn full_feedback_stays_stable() {
        let mut comb = Comb::new(RATE);
        let shape = CombShape { feedback: 1.0, ..CombShape::from(&FlangerSettings::default()) };
        let peak = sine(220.0, 1.0, 10.0).into_iter().map(|frame| comb.process(frame, &shape)[0].abs()).fold(0.0, f64::max);
        assert!(peak.is_finite() && peak < 40.0, "{peak}");
    }

    /// Mix 0 is the input, untouched.
    #[test]
    fn mix_zero_passes_the_input() {
        let mut comb = Comb::new(RATE);
        let shape = CombShape { mix: 0.0, ..CombShape::from(&ChorusSettings::default()) };
        for frame in sine(1_000.0, 0.5, 0.1) {
            assert_eq!(comb.process(frame, &shape), frame);
        }
    }
}
