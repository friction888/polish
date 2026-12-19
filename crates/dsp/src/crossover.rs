//! Four-band Linkwitz-Riley (LR4) crossover with allpass phase compensation.
//!
//! Tree split: low | rest → low-mid | rest → high-mid | high. Each lower band also passes the
//! allpass of every higher crossover, so all bands share one phase response and the dry sum is a
//! pure allpass (flat magnitude).

use crate::equalizer::{BandSettings, BandShape, };
use crate::biquad::{BiquadState, Coefficients};

pub const BAND_COUNT: usize = 4;
pub const CROSSOVER_COUNT: usize = BAND_COUNT - 1;
pub const DEFAULT_CROSSOVERS_HZ: [f32; CROSSOVER_COUNT] = [120.0, 1_000.0, 6_000.0];
const STEREO: usize = 2;
/// An LR4 filter is two cascaded second-order Butterworth sections.
const SECTIONS_PER_LR4: usize = 2;

#[derive(Clone, Copy)]
struct SplitCoefficients {
    low_pass: Coefficients,
    high_pass: Coefficients,
    allpass: Coefficients,
}

impl SplitCoefficients {
    fn design(frequency_hz: f32, sample_rate: f32) -> Self {
        let butterworth = |shape| BandSettings {
            enabled: true,
            shape,
            frequency_hz,
            gain_db: 0.0,
            q: 0.0, // cut shapes always use the Butterworth Q
        };
        Self {
            low_pass: crate::equalizer::design(&butterworth(BandShape::HighCut), sample_rate),
            high_pass: crate::equalizer::design(&butterworth(BandShape::LowCut), sample_rate),
            allpass: crate::equalizer::butterworth_allpass(frequency_hz, sample_rate),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct SplitState {
    low_pass: [BiquadState; SECTIONS_PER_LR4],
    high_pass: [BiquadState; SECTIONS_PER_LR4],
}

impl SplitState {
    fn split(&mut self, input: f64, c: &SplitCoefficients) -> (f64, f64) {
        let low = self.low_pass.iter_mut().fold(input, |x, s| s.process(x, &c.low_pass));
        let high = self.high_pass.iter_mut().fold(input, |x, s| s.process(x, &c.high_pass));
        (low, high)
    }
}

pub struct Crossover {
    coefficients: [SplitCoefficients; CROSSOVER_COUNT],
    frequencies_hz: [f32; CROSSOVER_COUNT],
    splits: [[SplitState; CROSSOVER_COUNT]; STEREO],
    /// Compensation allpasses: band b needs one per crossover above it.
    compensation: [[[BiquadState; CROSSOVER_COUNT]; BAND_COUNT]; STEREO],
}

impl Crossover {
    pub fn new(frequencies_hz: [f32; CROSSOVER_COUNT], sample_rate: f32) -> Self {
        let mut crossover = Self {
            coefficients: [SplitCoefficients::design(1_000.0, sample_rate); CROSSOVER_COUNT],
            frequencies_hz: [0.0; CROSSOVER_COUNT],
            splits: Default::default(),
            compensation: Default::default(),
        };
        crossover.set_frequencies(frequencies_hz, sample_rate);
        crossover
    }

    /// Redesigns only the crossovers that moved.
    pub fn set_frequencies(&mut self, frequencies_hz: [f32; CROSSOVER_COUNT], sample_rate: f32) {
        for (index, &frequency) in frequencies_hz.iter().enumerate() {
            if self.frequencies_hz[index] != frequency {
                self.frequencies_hz[index] = frequency;
                self.coefficients[index] = SplitCoefficients::design(frequency, sample_rate);
            }
        }
    }

    /// Splits one stereo frame into `BAND_COUNT` bands, lowest first.
    pub fn split(&mut self, frame: [f32; STEREO]) -> [[f64; STEREO]; BAND_COUNT] {
        let mut bands = [[0.0; STEREO]; BAND_COUNT];
        for (channel, &sample) in frame.iter().enumerate() {
            let mut rest = sample as f64;
            for crossover in 0..CROSSOVER_COUNT {
                let (low, high) = self.splits[channel][crossover].split(rest, &self.coefficients[crossover]);
                bands[crossover][channel] = low;
                rest = high;
            }
            bands[BAND_COUNT - 1][channel] = rest;

            for (band, value) in bands.iter_mut().enumerate() {
                for higher in band + 1..CROSSOVER_COUNT {
                    let state = &mut self.compensation[channel][band][higher];
                    value[channel] = state.process(value[channel], &self.coefficients[higher].allpass);
                }
            }
        }
        bands
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;
    const FLATNESS_TOLERANCE_DB: f64 = 0.01;

    /// Gain of the summed bands for a sine, after settling.
    fn summed_gain_db(frequency_hz: f32) -> f64 {
        let mut crossover = Crossover::new(DEFAULT_CROSSOVERS_HZ, RATE);
        let settle = RATE as usize;
        // Whole number of cycles so the RMS is exact.
        let measure = (RATE / frequency_hz).round() as usize * (frequency_hz as usize).max(1);
        let mut output_power = 0.0;
        let mut input_power = 0.0;
        for n in 0..settle + measure {
            let phase = 2.0 * std::f64::consts::PI * frequency_hz as f64 * n as f64 / RATE as f64;
            let input = phase.sin() as f32;
            let sum: f64 = crossover.split([input, input]).iter().map(|band| band[0]).sum();
            if n >= settle {
                output_power += sum * sum;
                input_power += (input as f64).powi(2);
            }
        }
        10.0 * (output_power / input_power).log10()
    }

    #[test]
    fn dry_sum_is_flat() {
        for frequency in [30.0, 120.0, 400.0, 1_000.0, 3_000.0, 6_000.0, 12_000.0] {
            let gain = summed_gain_db(frequency);
            assert!(gain.abs() <= FLATNESS_TOLERANCE_DB, "{frequency} Hz: {gain:.4} dB");
        }
    }

    #[test]
    fn each_band_carries_its_own_range() {
        let mut crossover = Crossover::new(DEFAULT_CROSSOVERS_HZ, RATE);
        let tone_hz = 3_000.0; // inside the high-mid band
        let mut band_power = [0.0f64; BAND_COUNT];
        for n in 0..RATE as usize {
            let input = (std::f32::consts::TAU * tone_hz * n as f32 / RATE).sin();
            let bands = crossover.split([input, input]);
            if n > RATE as usize / 2 {
                for (power, band) in band_power.iter_mut().zip(bands) {
                    *power += band[0] * band[0];
                }
            }
        }
        let loudest = (0..BAND_COUNT).max_by(|&a, &b| band_power[a].total_cmp(&band_power[b])).unwrap();
        assert_eq!(loudest, 2);
    }
}
