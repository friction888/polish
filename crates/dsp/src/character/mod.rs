//! Phase 2 "character" modules, run per sample between Dynamics and the Exciter:
//! Vintage EQ → Vintage Comp → Impact → Low-end focus → Bass control → Tape → Vintage Limiter.
//! A module whose settings are `None` is skipped and leaves the signal untouched. None add latency.

pub mod bass_control;
pub mod impact;
pub mod low_end_focus;
pub mod tape;
pub mod vintage_comp;
pub mod vintage_eq;
pub mod vintage_limiter;

use crate::units;
use crate::crossover::CROSSOVER_COUNT;
use crate::equalizer::{BandSettings, BandShape, };
use crate::biquad::{BiquadState, Coefficients};

pub use bass_control::{BassControl, BassControlSettings};
pub use impact::{Impact, ImpactSettings};
pub use low_end_focus::{LowEndFocus, LowEndFocusSettings};
pub use tape::{Tape, TapeSettings, TapeSpeed};
pub use vintage_comp::{VintageComp, VintageCompSettings};
pub use vintage_eq::{VintageEq, VintageEqSettings};
pub use vintage_limiter::{VintageLimiter, VintageLimiterSettings, VintageTiming};

pub(crate) const STEREO: usize = 2;
pub type Frame = [f32; STEREO];

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CharacterSettings {
    pub vintage_eq: Option<VintageEqSettings>,
    pub vintage_comp: Option<VintageCompSettings>,
    pub impact: Option<ImpactSettings>,
    pub low_end_focus: Option<LowEndFocusSettings>,
    pub bass_control: Option<BassControlSettings>,
    pub tape: Option<TapeSettings>,
    pub vintage_limiter: Option<VintageLimiterSettings>,
}

/// Gain reduction the character dynamics applied since the last call (positive dB).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CharacterReduction {
    pub vintage_comp_db: f32,
    pub vintage_limiter_db: f32,
}

pub struct CharacterRack {
    vintage_eq: VintageEq,
    vintage_comp: VintageComp,
    impact: Impact,
    low_end_focus: LowEndFocus,
    bass_control: BassControl,
    tape: Tape,
    vintage_limiter: VintageLimiter,
}

impl CharacterRack {
    pub fn new(crossovers_hz: [f32; CROSSOVER_COUNT], sample_rate: f32) -> Self {
        Self {
            vintage_eq: VintageEq::new(sample_rate),
            vintage_comp: VintageComp::new(sample_rate),
            impact: Impact::new(crossovers_hz, sample_rate),
            low_end_focus: LowEndFocus::new(sample_rate),
            bass_control: BassControl::new(sample_rate),
            tape: Tape::new(sample_rate),
            vintage_limiter: VintageLimiter::new(sample_rate),
        }
    }

    pub fn set_crossovers(&mut self, crossovers_hz: [f32; CROSSOVER_COUNT]) {
        self.impact.set_crossovers(crossovers_hz);
    }

    pub fn take_gain_reduction_db(&mut self) -> CharacterReduction {
        CharacterReduction {
            vintage_comp_db: self.vintage_comp.take_gain_reduction_db(),
            vintage_limiter_db: self.vintage_limiter.take_gain_reduction_db(),
        }
    }

    pub fn process(&mut self, mut frame: Frame, settings: &CharacterSettings) -> Frame {
        if let Some(s) = &settings.vintage_eq {
            frame = self.vintage_eq.process(frame, s);
        }
        if let Some(s) = &settings.vintage_comp {
            frame = self.vintage_comp.process(frame, s);
        }
        if let Some(s) = &settings.impact {
            frame = self.impact.process(frame, s);
        }
        if let Some(s) = &settings.low_end_focus {
            frame = self.low_end_focus.process(frame, s);
        }
        if let Some(s) = &settings.bass_control {
            frame = self.bass_control.process(frame, s);
        }
        if let Some(s) = &settings.tape {
            frame = self.tape.process(frame, s);
        }
        if let Some(s) = &settings.vintage_limiter {
            frame = self.vintage_limiter.process(frame, s);
        }
        frame
    }
}

/// Coefficient for a one-pole smoother reaching ~63 % of a step in `time_ms`.
pub(crate) fn one_pole(time_ms: f64, sample_rate: f32) -> f64 {
    units::one_pole(time_ms.max(0.001), sample_rate as f64)
}

/// Level in dB with a floor, so silence reads very low instead of minus infinity.
pub(crate) fn level_db(gain: f64) -> f64 {
    units::gain_to_db(gain.abs().max(1e-12))
}

pub(crate) fn design(shape: BandShape, frequency_hz: f32, gain_db: f32, q: f32, sample_rate: f32) -> Coefficients {
    crate::equalizer::design(&BandSettings { enabled: true, shape, frequency_hz, gain_db, q }, sample_rate)
}

/// A stereo biquad that is redesigned only when its parameters change.
pub(crate) struct StereoBiquad {
    key: Option<(BandShape, f32, f32, f32)>,
    coefficients: Coefficients,
    state: [BiquadState; STEREO],
    sample_rate: f32,
}

impl StereoBiquad {
    pub(crate) fn new(sample_rate: f32) -> Self {
        Self {
            key: None,
            coefficients: design(BandShape::Bell, 1_000.0, 0.0, 1.0, sample_rate),
            state: [BiquadState::default(); STEREO],
            sample_rate,
        }
    }

    pub(crate) fn set(&mut self, shape: BandShape, frequency_hz: f32, gain_db: f32, q: f32) {
        let key = Some((shape, frequency_hz, gain_db, q));
        if self.key != key {
            self.key = key;
            self.coefficients = design(shape, frequency_hz, gain_db, q, self.sample_rate);
        }
    }

    pub(crate) fn process(&mut self, samples: [f64; STEREO]) -> [f64; STEREO] {
        [0, 1].map(|channel| self.state[channel].process(samples[channel], &self.coefficients))
    }
}

/// Linkwitz–Riley 4th-order two-way split. `low + high` is an allpass of the input (flat magnitude),
/// so changing the low part's gain changes only the low end, with no phase cancellation.
pub(crate) struct Lr4Split {
    low: [StereoBiquad; 2],
    high: [StereoBiquad; 2],
}

impl Lr4Split {
    pub(crate) fn new(sample_rate: f32) -> Self {
        let pair = || [StereoBiquad::new(sample_rate), StereoBiquad::new(sample_rate)];
        Self { low: pair(), high: pair() }
    }

    /// Returns (low, high).
    pub(crate) fn split(&mut self, samples: [f64; STEREO], frequency_hz: f32) -> ([f64; STEREO], [f64; STEREO]) {
        let mut low = samples;
        for stage in &mut self.low {
            stage.set(BandShape::HighCut, frequency_hz, 0.0, 0.0);
            low = stage.process(low);
        }
        let mut high = samples;
        for stage in &mut self.high {
            stage.set(BandShape::LowCut, frequency_hz, 0.0, 0.0);
            high = stage.process(high);
        }
        (low, high)
    }
}

/// How sharp a rise has to be (dB of fast-over-slow envelope) to get ~63 % of the maximum gain.
const TRANSIENT_SCALE_DB: f64 = 12.0;

/// Gain (dB) for a transient of `rise_db`: grows smoothly toward ±`max_db`, so steep onsets get
/// nearly all of it and the slower body of a note gets little, even with a small cap.
pub(crate) fn transient_gain_db(amount: f64, rise_db: f64, max_db: f64) -> f64 {
    amount.clamp(-1.0, 1.0) * max_db * (1.0 - (-rise_db / TRANSIENT_SCALE_DB).exp())
}

/// Fast/slow envelope pair in dB: their difference rises on transients (SPL-style differential envelope).
pub(crate) struct DifferentialEnvelope {
    fast: f64,
    slow: f64,
}

impl DifferentialEnvelope {
    pub(crate) fn new() -> Self {
        Self { fast: 0.0, slow: 0.0 }
    }

    /// Feeds one rectified sample; returns fast − slow in dB (≥ 0 while a transient rises).
    pub(crate) fn next(&mut self, level: f64, fast: (f64, f64), slow: (f64, f64)) -> f64 {
        let follow = |envelope: &mut f64, (attack, release): (f64, f64)| {
            let coefficient = if level > *envelope { attack } else { release };
            *envelope = level + (*envelope - level) * coefficient;
        };
        follow(&mut self.fast, fast);
        follow(&mut self.slow, slow);
        (level_db(self.fast.max(1e-9)) - level_db(self.slow.max(1e-9))).max(0.0)
    }
}

#[cfg(test)]
pub(crate) mod test_signals {
    use super::Frame;

    pub fn sine(frequency_hz: f64, amplitude: f64, seconds: f64, sample_rate: f32) -> Vec<Frame> {
        let count = (seconds * sample_rate as f64) as usize;
        (0..count)
            .map(|n| {
                let value = (amplitude * (std::f64::consts::TAU * frequency_hz * n as f64 / sample_rate as f64).sin()) as f32;
                [value, value]
            })
            .collect()
    }

    pub fn rms_db(frames: &[Frame]) -> f64 {
        let power = frames.iter().map(|f| (f[0] as f64).powi(2)).sum::<f64>() / frames.len().max(1) as f64;
        10.0 * power.max(1e-24).log10()
    }

    /// Energy in the first `attack` samples of each `period`, relative to the rest of it (dB).
    pub fn onset_ratio_db(frames: &[Frame], period: usize, attack: usize) -> f64 {
        let (mut onset, mut body) = (0.0, 0.0);
        for (n, frame) in frames.iter().enumerate() {
            let power = (frame[0] as f64).powi(2);
            if n % period < attack { onset += power } else { body += power }
        }
        10.0 * (onset / body.max(1e-24)).log10()
    }

    /// Amplitude of one frequency (single-bin DFT on the left channel).
    pub fn tone_amplitude(frames: &[Frame], frequency_hz: f64, sample_rate: f32) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (n, frame) in frames.iter().enumerate() {
            let phase = std::f64::consts::TAU * frequency_hz * n as f64 / sample_rate as f64;
            re += frame[0] as f64 * phase.cos();
            im += frame[0] as f64 * phase.sin();
        }
        2.0 * (re * re + im * im).sqrt() / frames.len() as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_rack_is_bit_transparent() {
        let mut rack = CharacterRack::new(crate::crossover::DEFAULT_CROSSOVERS_HZ, 48_000.0);
        let input = test_signals::sine(440.0, 0.5, 0.1, 48_000.0);
        for frame in &input {
            assert_eq!(rack.process(*frame, &CharacterSettings::default()), *frame);
        }
    }
}
