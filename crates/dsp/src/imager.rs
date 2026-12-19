//! Stereo imager: per-band width on the side signal, plus mono bass.
//!
//! Mid and side both go through the crossover, so they share its allpass phase; the side is rebuilt
//! from its bands scaled by width. Mono bass high-passes the side (LR4) and runs the mid through the
//! matching allpass, which keeps the two phase-aligned above the cutoff. With every setting neutral
//! the module is skipped, so the output is bit-identical to the input.

use crate::crossover::{BAND_COUNT, CROSSOVER_COUNT, Crossover};
use crate::equalizer::{BandSettings, BandShape, };
use crate::biquad::{BiquadState, Coefficients};

#[derive(Clone, Copy)]
struct MonoBassFilters {
    cutoff_hz: f32,
    side_high_pass: Coefficients,
    mid_allpass: Coefficients,
}

const STEREO: usize = 2;
/// Mono bass below this cutoff is treated as off.
const MONO_BASS_OFF_BELOW_HZ: f32 = 20.0;
const SECTIONS_PER_LR4: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ImagerSettings {
    /// 0.0 = mono, 1.0 = unchanged, 2.0 = double side level; lowest band first.
    pub widths: [f32; BAND_COUNT],
    pub mono_bass_hz: f32,
}

impl ImagerSettings {
    pub fn is_neutral(&self) -> bool {
        self.widths.iter().all(|&width| width == 1.0) && self.mono_bass_hz < MONO_BASS_OFF_BELOW_HZ
    }
}

pub struct Imager {
    sample_rate: f32,
    mid_side_crossover: Crossover,
    mono_bass: Option<MonoBassFilters>,
    side_high_pass_state: [BiquadState; SECTIONS_PER_LR4],
    mid_allpass_state: BiquadState,
}

impl Imager {
    pub fn new(crossovers_hz: [f32; CROSSOVER_COUNT], sample_rate: f32) -> Self {
        Self {
            sample_rate,
            mid_side_crossover: Crossover::new(crossovers_hz, sample_rate),
            mono_bass: None,
            side_high_pass_state: Default::default(),
            mid_allpass_state: BiquadState::default(),
        }
    }

    pub fn set_crossovers(&mut self, crossovers_hz: [f32; CROSSOVER_COUNT]) {
        self.mid_side_crossover.set_frequencies(crossovers_hz, self.sample_rate);
    }

    pub fn process(&mut self, [left, right]: [f32; STEREO], settings: &ImagerSettings) -> [f32; STEREO] {
        if settings.is_neutral() {
            return [left, right];
        }
        let mid = 0.5 * (left + right);
        let side = 0.5 * (left - right);

        let mut new_mid = 0.0;
        let mut new_side = 0.0;
        for (band, &width) in self.mid_side_crossover.split([mid, side]).iter().zip(&settings.widths) {
            new_mid += band[0];
            new_side += width as f64 * band[1];
        }

        if settings.mono_bass_hz >= MONO_BASS_OFF_BELOW_HZ {
            let filters = self.mono_bass_filters(settings.mono_bass_hz);
            new_side = self
                .side_high_pass_state
                .iter_mut()
                .fold(new_side, |x, state| state.process(x, &filters.side_high_pass));
            new_mid = self.mid_allpass_state.process(new_mid, &filters.mid_allpass);
        }

        [(new_mid + new_side) as f32, (new_mid - new_side) as f32]
    }

    fn mono_bass_filters(&mut self, cutoff_hz: f32) -> MonoBassFilters {
        match self.mono_bass {
            Some(filters) if filters.cutoff_hz == cutoff_hz => filters,
            _ => {
                let settings = BandSettings {
                    enabled: true,
                    shape: BandShape::LowCut,
                    frequency_hz: cutoff_hz,
                    gain_db: 0.0,
                    q: 0.0, // cut shapes always use the Butterworth Q
                };
                let filters = MonoBassFilters {
                    cutoff_hz,
                    side_high_pass: crate::equalizer::design(&settings, self.sample_rate),
                    mid_allpass: crate::equalizer::butterworth_allpass(cutoff_hz, self.sample_rate),
                };
                self.mono_bass = Some(filters);
                filters
            }
        }
    }
}

/// Stereo phase correlation: +1 mono-compatible, 0 unrelated, -1 out of phase.
pub struct CorrelationMeter {
    coefficient: f64,
    product: f64,
    left_power: f64,
    right_power: f64,
}

impl CorrelationMeter {
    const AVERAGING_MS: f64 = 300.0;
    /// Below this power the signal counts as silence and reads as fully correlated.
    const SILENCE_POWER: f64 = 1e-10;

    pub fn new(sample_rate: f32) -> Self {
        Self {
            coefficient: (-1000.0 / (Self::AVERAGING_MS * sample_rate as f64)).exp(),
            product: 0.0,
            left_power: 0.0,
            right_power: 0.0,
        }
    }

    pub fn add_interleaved(&mut self, frames: &[f32]) {
        let c = self.coefficient;
        for frame in frames.as_chunks::<STEREO>().0 {
            let (left, right) = (frame[0] as f64, frame[1] as f64);
            self.product = c * self.product + (1.0 - c) * left * right;
            self.left_power = c * self.left_power + (1.0 - c) * left * left;
            self.right_power = c * self.right_power + (1.0 - c) * right * right;
        }
    }

    pub fn correlation(&self) -> f32 {
        let power = (self.left_power * self.right_power).sqrt();
        if power < Self::SILENCE_POWER {
            1.0
        } else {
            (self.product / power).clamp(-1.0, 1.0) as f32
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crossover::DEFAULT_CROSSOVERS_HZ;

    const RATE: f32 = 48_000.0;

    fn stereo_test_signal(frames: usize) -> Vec<[f32; STEREO]> {
        (0..frames)
            .map(|n| {
                let t = n as f32 / RATE;
                let left = 0.4 * (std::f32::consts::TAU * 80.0 * t).sin() + 0.2 * (std::f32::consts::TAU * 3_000.0 * t).sin();
                let right = 0.3 * (std::f32::consts::TAU * 80.0 * t + 1.0).sin() - 0.2 * (std::f32::consts::TAU * 3_000.0 * t).sin();
                [left, right]
            })
            .collect()
    }

    fn side_power(frames: &[[f32; STEREO]]) -> f64 {
        frames.iter().map(|[l, r]| (0.5 * (*l as f64 - *r as f64)).powi(2)).sum()
    }

    #[test]
    fn full_width_is_bit_identical_to_the_input() {
        let mut imager = Imager::new(DEFAULT_CROSSOVERS_HZ, RATE);
        let settings = ImagerSettings {
            widths: [1.0; BAND_COUNT],
            mono_bass_hz: 0.0,
        };
        for frame in stereo_test_signal(4_800) {
            assert_eq!(imager.process(frame, &settings), frame);
        }
    }

    #[test]
    fn zero_width_everywhere_collapses_to_mono() {
        let mut imager = Imager::new(DEFAULT_CROSSOVERS_HZ, RATE);
        let settings = ImagerSettings {
            widths: [0.0; BAND_COUNT],
            mono_bass_hz: 0.0,
        };
        let input = stereo_test_signal(RATE as usize);
        let output: Vec<_> = input.iter().map(|&frame| imager.process(frame, &settings)).collect();
        let settled = &output[RATE as usize / 2..];
        assert!(side_power(settled) < side_power(&input[RATE as usize / 2..]) * 1e-12);
    }

    #[test]
    fn mono_bass_removes_low_side_and_keeps_high_side() {
        let settings = ImagerSettings {
            widths: [1.0; BAND_COUNT],
            mono_bass_hz: 200.0,
        };
        let tone_side_power = |frequency: f32| {
            let mut imager = Imager::new(DEFAULT_CROSSOVERS_HZ, RATE);
            let mut power = 0.0f64;
            for n in 0..RATE as usize {
                let sample = (std::f32::consts::TAU * frequency * n as f32 / RATE).sin();
                let [l, r] = imager.process([sample, -sample], &settings);
                if n > RATE as usize / 2 {
                    power += (0.5 * (l as f64 - r as f64)).powi(2);
                }
            }
            power / (RATE as f64 / 2.0) / 0.5 // relative to the input side power
        };
        assert!(tone_side_power(40.0) < 0.01, "40 Hz side kept {}", tone_side_power(40.0));
        assert!((tone_side_power(4_000.0) - 1.0).abs() < 0.01);
    }

    #[test]
    fn correlation_reads_plus_one_minus_one_and_silence() {
        let tone: Vec<f32> = (0..RATE as usize).map(|n| (std::f32::consts::TAU * 440.0 * n as f32 / RATE).sin()).collect();
        let interleave = |sign: f32| tone.iter().flat_map(|&x| [x, sign * x]).collect::<Vec<f32>>();
        let read = |frames: &[f32]| {
            let mut meter = CorrelationMeter::new(RATE);
            meter.add_interleaved(frames);
            meter.correlation()
        };
        assert!((read(&interleave(1.0)) - 1.0).abs() < 1e-3);
        assert!((read(&interleave(-1.0)) + 1.0).abs() < 1e-3);
        assert_eq!(read(&vec![0.0; 2_000]), 1.0);
    }
}
