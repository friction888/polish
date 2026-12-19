//! Multiband exciter: per-band saturation with first-order ADAA, run at 2x oversampling.
//!
//! Signal path: upsample → 4-band crossover (at the 2x rate) → per-band drive into a waveshaper
//! (antiderivative anti-aliased) → per-band wet/dry mix → sum → downsample → DC blocker.
//!
//! ponytail: ADAA delays the wet signal by half a 2x-rate sample against the dry band, which
//! softens the mix by under 0.5 dB at 20 kHz. Upgrade path: fractional-delay the dry band.

use crate::shaper::log_cosh;
use crate::crossover::{BAND_COUNT, Crossover, DEFAULT_CROSSOVERS_HZ};
use crate::oversampling::{FACTOR, LATENCY_SAMPLES, Oversampler};

const STEREO: usize = 2;
/// Offset that makes the Tube curve asymmetric, adding even harmonics.
const TUBE_BIAS: f64 = 0.3;
const DC_BLOCKER_HZ: f64 = 5.0;
const ADAA_EPSILON: f64 = 1e-5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Curve {
    /// Asymmetric tanh: even and odd harmonics.
    Tube,
    /// Symmetric tanh: odd harmonics.
    Tape,
    /// Cubic soft clip: gentle, mostly third harmonic.
    Soft,
}

impl Curve {
    fn shape(self, x: f64) -> f64 {
        match self {
            Self::Tube => (x + TUBE_BIAS).tanh() - TUBE_BIAS.tanh(),
            Self::Tape => x.tanh(),
            Self::Soft => {
                if x.abs() < 1.0 {
                    x - x * x * x / 3.0
                } else {
                    x.signum() * 2.0 / 3.0
                }
            }
        }
    }

    fn antiderivative(self, x: f64) -> f64 {
        match self {
            Self::Tube => log_cosh(x + TUBE_BIAS) - x * TUBE_BIAS.tanh(),
            Self::Tape => log_cosh(x),
            Self::Soft => {
                if x.abs() < 1.0 {
                    x * x / 2.0 - x.powi(4) / 12.0
                } else {
                    2.0 / 3.0 * x.abs() - 0.25
                }
            }
        }
    }

    /// Slope at zero, so small signals pass at unity gain whatever the drive.
    fn small_signal_gain(self) -> f64 {
        match self {
            Self::Tube => 1.0 - TUBE_BIAS.tanh().powi(2),
            Self::Tape | Self::Soft => 1.0,
        }
    }

    /// First-order ADAA from the previous input and its antiderivative; also returns `F(x)`, which is
    /// the next call's previous antiderivative.
    fn anti_aliased(self, x: f64, previous: f64, previous_antiderivative: f64) -> (f64, f64) {
        let antiderivative = self.antiderivative(x);
        let difference = x - previous;
        let y = if difference.abs() < ADAA_EPSILON {
            self.shape(0.5 * (x + previous))
        } else {
            (antiderivative - previous_antiderivative) / difference
        };
        (y, antiderivative)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ExciterSettings {
    pub curve: Curve,
    pub drives_db: [f32; BAND_COUNT],
    /// Wet amount per band, 0.0..=1.0.
    pub mixes: [f32; BAND_COUNT],
}

/// One-pole high-pass that removes the DC an asymmetric curve produces.
#[derive(Default)]
struct DcBlocker {
    previous_input: f64,
    previous_output: f64,
}

impl DcBlocker {
    fn process(&mut self, input: f64, coefficient: f64) -> f64 {
        let output = input - self.previous_input + coefficient * self.previous_output;
        self.previous_input = input;
        self.previous_output = output;
        output
    }
}

pub struct Exciter {
    oversampled_rate: f32,
    sample_rate: f32,
    crossover: Crossover,
    /// Base-rate crossover for Eco quality (no oversampling).
    base_rate_crossover: Crossover,
    oversamplers: [Oversampler; STEREO],
    previous_driven: [[f64; STEREO]; BAND_COUNT],
    /// `curve.antiderivative(previous_driven)`, for the curve it was computed with.
    previous_antiderivative: [[f64; STEREO]; BAND_COUNT],
    antiderivative_curve: Curve,
    /// Drive gains for the last `drives_db` seen.
    drives: ([f32; BAND_COUNT], [f64; BAND_COUNT]),
    dc_blockers: [DcBlocker; STEREO],
    dc_coefficient: f64,
    bypass_delay: [[f32; LATENCY_SAMPLES]; STEREO],
    bypass_position: usize,
}

impl Exciter {
    pub fn new(sample_rate: f32) -> Self {
        let oversampled_rate = sample_rate * FACTOR as f32;
        Self {
            oversampled_rate,
            sample_rate,
            crossover: Crossover::new(DEFAULT_CROSSOVERS_HZ, oversampled_rate),
            base_rate_crossover: Crossover::new(DEFAULT_CROSSOVERS_HZ, sample_rate),
            oversamplers: Default::default(),
            previous_driven: [[0.0; STEREO]; BAND_COUNT],
            previous_antiderivative: [[Curve::Tube.antiderivative(0.0); STEREO]; BAND_COUNT],
            antiderivative_curve: Curve::Tube,
            drives: ([0.0; BAND_COUNT], [1.0; BAND_COUNT]),
            dc_blockers: Default::default(),
            dc_coefficient: (-std::f64::consts::TAU * DC_BLOCKER_HZ / sample_rate as f64).exp(),
            bypass_delay: [[0.0; LATENCY_SAMPLES]; STEREO],
            bypass_position: 0,
        }
    }

    /// Delays by the oversampling latency without processing, so host latency stays constant.
    pub fn bypass(&mut self, frame: [f32; STEREO]) -> [f32; STEREO] {
        let position = self.bypass_position;
        self.bypass_position = (position + 1) % LATENCY_SAMPLES;
        std::array::from_fn(|channel| std::mem::replace(&mut self.bypass_delay[channel][position], frame[channel]))
    }

    /// Per-block state for `settings`: drive gains, and the previous antiderivatives for its curve.
    fn prepare(&mut self, settings: &ExciterSettings) -> [f64; BAND_COUNT] {
        if self.antiderivative_curve != settings.curve {
            self.antiderivative_curve = settings.curve;
            for (antiderivatives, driven) in self.previous_antiderivative.iter_mut().zip(&self.previous_driven) {
                *antiderivatives = driven.map(|x| settings.curve.antiderivative(x));
            }
        }
        if self.drives.0 != settings.drives_db {
            self.drives = (settings.drives_db, settings.drives_db.map(|db| 10f64.powf(db as f64 / 20.0)));
        }
        self.drives.1
    }

    /// One band sample through the drive, ADAA curve and wet/dry mix.
    fn shape_band(&mut self, sample: f64, band_index: usize, channel: usize, drive: f64, mix: f64, curve: Curve) -> f64 {
        let driven = sample * drive;
        let previous = std::mem::replace(&mut self.previous_driven[band_index][channel], driven);
        let (shaped, antiderivative) = curve.anti_aliased(driven, previous, self.previous_antiderivative[band_index][channel]);
        self.previous_antiderivative[band_index][channel] = antiderivative;
        let wet = shaped / (drive * curve.small_signal_gain());
        sample + mix * (wet - sample)
    }

    pub fn set_crossovers(&mut self, crossovers_hz: [f32; BAND_COUNT - 1]) {
        self.crossover.set_frequencies(crossovers_hz, self.oversampled_rate);
        self.base_rate_crossover.set_frequencies(crossovers_hz, self.sample_rate);
    }

    /// Eco quality: the same saturation at the base rate (ADAA only, more aliasing, far less CPU),
    /// delayed so the latency matches the oversampled path.
    pub fn process_without_oversampling(&mut self, frame: [f32; STEREO], settings: &ExciterSettings) -> [f32; STEREO] {
        let drives = self.prepare(settings);
        let mut processed = [0.0f64; STEREO];
        for (band_index, band) in self.base_rate_crossover.split(frame).iter().enumerate() {
            let mix = settings.mixes[band_index] as f64;
            for channel in 0..STEREO {
                processed[channel] += self.shape_band(band[channel], band_index, channel, drives[band_index], mix, settings.curve);
            }
        }
        let output: [f32; STEREO] = std::array::from_fn(|channel| {
            let sample = if settings.curve == Curve::Tube {
                self.dc_blockers[channel].process(processed[channel], self.dc_coefficient)
            } else {
                processed[channel]
            };
            sample as f32
        });
        self.bypass(output)
    }

    pub fn process(&mut self, frame: [f32; STEREO], settings: &ExciterSettings) -> [f32; STEREO] {
        let upsampled: [[f64; FACTOR]; STEREO] =
            std::array::from_fn(|channel| self.oversamplers[channel].upsample(frame[channel] as f64));
        let drives = self.prepare(settings);

        let mut processed = [[0.0f64; FACTOR]; STEREO];
        for phase in 0..FACTOR {
            let bands = self
                .crossover
                .split([upsampled[0][phase] as f32, upsampled[1][phase] as f32]);
            for (band_index, band) in bands.iter().enumerate() {
                let mix = settings.mixes[band_index] as f64;
                for channel in 0..STEREO {
                    processed[channel][phase] += self.shape_band(band[channel], band_index, channel, drives[band_index], mix, settings.curve);
                }
            }
        }

        std::array::from_fn(|channel| {
            let downsampled = self.oversamplers[channel].downsample(processed[channel]);
            let output = if settings.curve == Curve::Tube {
                self.dc_blockers[channel].process(downsampled, self.dc_coefficient)
            } else {
                downsampled
            };
            output as f32
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use realfft::RealFftPlanner;

    const RATE: f32 = 48_000.0;

    fn render(settings: &ExciterSettings, tone_hz: f32, amplitude: f32, frames: usize) -> Vec<f32> {
        let mut exciter = Exciter::new(RATE);
        (0..frames)
            .map(|n| {
                // f64 phase: f32 loses enough precision over 2^17 samples to fake -60 dB spurs.
                let phase = std::f64::consts::TAU * tone_hz as f64 * n as f64 / RATE as f64;
                let sample = (amplitude as f64 * phase.sin()) as f32;
                exciter.process([sample, sample], settings)[0]
            })
            .collect()
    }

    #[test]
    fn cached_antiderivatives_match_recomputing_both() {
        let mut exciter = Exciter::new(RATE);
        let mut crossover = Crossover::new(DEFAULT_CROSSOVERS_HZ, RATE);
        let mut previous = [[0.0f64; STEREO]; BAND_COUNT];
        let mut dc_blockers: [DcBlocker; STEREO] = Default::default();
        let mut bypass: Vec<[f32; STEREO]> = vec![[0.0; STEREO]; LATENCY_SAMPLES];
        for n in 0..4_000 {
            // Switch curve and drive mid-stream: the cache must follow both.
            let curve = [Curve::Tube, Curve::Tape, Curve::Soft][n / 1_500];
            let settings = ExciterSettings { curve, drives_db: [6.0 + (n / 1_000) as f32, 12.0, 3.0, 9.0], mixes: [0.5, 1.0, 0.25, 0.75] };
            let frame = [(n as f32 * 0.05).sin() * 0.8, (n as f32 * 0.031).cos() * 0.6];
            // The pre-cache formula: both antiderivatives every sample, powf per sample.
            let mut processed = [0.0f64; STEREO];
            for (band_index, band) in crossover.split(frame).iter().enumerate() {
                let drive = 10f64.powf(settings.drives_db[band_index] as f64 / 20.0);
                for channel in 0..STEREO {
                    let driven = band[channel] * drive;
                    let last = std::mem::replace(&mut previous[band_index][channel], driven);
                    let difference = driven - last;
                    let shaped = if difference.abs() < ADAA_EPSILON {
                        curve.shape(0.5 * (driven + last))
                    } else {
                        (curve.antiderivative(driven) - curve.antiderivative(last)) / difference
                    };
                    let wet = shaped / (drive * curve.small_signal_gain());
                    processed[channel] += band[channel] + settings.mixes[band_index] as f64 * (wet - band[channel]);
                }
            }
            let expected: [f32; STEREO] = std::array::from_fn(|channel| {
                (if curve == Curve::Tube { dc_blockers[channel].process(processed[channel], exciter.dc_coefficient) } else { processed[channel] }) as f32
            });
            bypass.push(expected);
            assert_eq!(exciter.process_without_oversampling(frame, &settings), bypass[n], "frame {n}");
        }
    }

    #[test]
    fn dry_mix_keeps_level() {
        let settings = ExciterSettings {
            curve: Curve::Tape,
            drives_db: [12.0; BAND_COUNT],
            mixes: [0.0; BAND_COUNT],
        };
        let output = render(&settings, 1_000.0, 0.5, RATE as usize);
        let settled = &output[RATE as usize / 2..];
        let rms = (settled.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / settled.len() as f64).sqrt();
        let gain_db = 20.0 * (rms / (0.5 / 2f64.sqrt())).log10();
        assert!(gain_db.abs() < 0.05, "gain {gain_db}");
    }

    /// Worst spectral line that is neither the tone nor one of its in-band harmonics, in dBFS.
    fn worst_alias_dbfs(output: &[f32], tone_hz: f32) -> f64 {
        const FFT_SIZE: usize = 1 << 16;
        let signal = &output[output.len() - FFT_SIZE..];
        // Blackman-Harris: sidelobes far below the -90 dB being checked.
        let window: Vec<f64> = (0..FFT_SIZE)
            .map(|n| {
                let x = std::f64::consts::TAU * n as f64 / FFT_SIZE as f64;
                0.35875 - 0.48829 * x.cos() + 0.14128 * (2.0 * x).cos() - 0.01168 * (3.0 * x).cos()
            })
            .collect();
        let coherent_gain: f64 = window.iter().sum();
        let mut input: Vec<f64> = signal.iter().zip(&window).map(|(x, w)| *x as f64 * w).collect();
        let fft = RealFftPlanner::<f64>::new().plan_fft_forward(FFT_SIZE);
        let mut spectrum = fft.make_output_vec();
        fft.process(&mut input, &mut spectrum).unwrap();

        let bin_hz = RATE as f64 / FFT_SIZE as f64;
        const GUARD_BINS: f64 = 8.0;
        let is_expected = |bin: usize| {
            let frequency = bin as f64 * bin_hz;
            frequency < 20.0 * GUARD_BINS * bin_hz
                || (1..=((RATE as f64 / 2.0) / tone_hz as f64) as usize)
                    .any(|harmonic| (frequency - harmonic as f64 * tone_hz as f64).abs() <= GUARD_BINS * bin_hz)
        };
        spectrum
            .iter()
            .enumerate()
            .filter(|(bin, _)| !is_expected(*bin))
            .map(|(_, value)| 20.0 * (2.0 * value.norm() / coherent_gain).max(1e-15).log10())
            .fold(f64::NEG_INFINITY, f64::max)
    }

    #[test]
    fn oversampled_exciter_keeps_aliasing_below_minus_90_dbfs() {
        let settings = ExciterSettings {
            curve: Curve::Tape,
            drives_db: [12.0; BAND_COUNT],
            mixes: [1.0; BAND_COUNT],
        };
        let output = render(&settings, 10_000.0, 0.5, 1 << 17);
        let alias = worst_alias_dbfs(&output, 10_000.0);
        assert!(alias < -90.0, "worst alias {alias:.1} dBFS");
    }

    #[test]
    fn tube_curve_adds_no_dc() {
        let settings = ExciterSettings {
            curve: Curve::Tube,
            drives_db: [18.0; BAND_COUNT],
            mixes: [1.0; BAND_COUNT],
        };
        let output = render(&settings, 200.0, 0.5, 4 * RATE as usize);
        let tail = &output[3 * RATE as usize..];
        let mean = tail.iter().map(|x| *x as f64).sum::<f64>() / tail.len() as f64;
        assert!(mean.abs() < 1e-3, "dc {mean}");
    }

    #[test]
    fn bypass_is_a_pure_delay_of_the_oversampling_latency() {
        let mut exciter = Exciter::new(RATE);
        let input: Vec<[f32; STEREO]> = (0..500).map(|n| [n as f32, -(n as f32)]).collect();
        let output: Vec<[f32; STEREO]> = input.iter().map(|&frame| exciter.bypass(frame)).collect();
        for n in LATENCY_SAMPLES..input.len() {
            assert_eq!(output[n], input[n - LATENCY_SAMPLES]);
        }
    }
}
