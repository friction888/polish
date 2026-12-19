// Rust port of Matchering 2.0.6, Copyright (C) 2016-2022 Sergree, GPL-3.0-or-later.
// Changed from the original: rewritten in Rust.
//! Port of Matchering 2.0.6 (Sergree, GPL-3.0): make a target track sound like a reference.
//!
//! Pipeline (stages.py): normalize the reference, match Mid levels on the loudest pieces, build
//! linear-phase Mid and Side FIRs from the ratio of average spectra (smoothed with LOWESS on a log
//! frequency grid), convolve, correct the level four times, then limit with Hyrax.
//! Everything runs in f64 at `INTERNAL_SAMPLE_RATE`; resampling is the caller's job.

mod hyrax;
mod lowess;
mod spline;

use realfft::RealFftPlanner;
use realfft::num_complex::Complex;
use spline::CubicSpline;

pub const INTERNAL_SAMPLE_RATE: f64 = 44_100.0;
/// (2^15 - 61) / 2^15: sample-peak ceiling, about -0.016 dBFS.
pub const THRESHOLD: f64 = (32_768.0 - 61.0) / 32_768.0;
const MIN_VALUE: f64 = 1e-6;
const MAX_PIECE_SECONDS: f64 = 15.0;
pub const FFT_SIZE: usize = 4096;
pub const SPECTRUM_BINS: usize = FFT_SIZE / 2 + 1;
const LIN_LOG_OVERSAMPLING: usize = 4;
const LOWESS_FRAC: f64 = 0.0375;
const LOWESS_DELTA: f64 = 0.001;
const RMS_CORRECTION_STEPS: usize = 4;
/// Block length for offline overlap-add convolution.
const CONVOLUTION_BLOCK: usize = 1 << 16;

pub(crate) fn ms_to_samples(ms: f64, sample_rate: f64) -> usize {
    (sample_rate * ms * 1e-3) as usize
}

pub struct Stereo {
    pub left: Vec<f64>,
    pub right: Vec<f64>,
}

impl Stereo {
    fn to_mid_side(&self) -> (Vec<f64>, Vec<f64>) {
        let mid: Vec<f64> = self.left.iter().zip(&self.right).map(|(l, r)| (l + r) * 0.5).collect();
        let side = mid.iter().zip(&self.right).map(|(m, r)| m - r).collect();
        (mid, side)
    }

    fn from_mid_side(mid: &[f64], side: &[f64]) -> Self {
        Self {
            left: mid.iter().zip(side).map(|(m, s)| m + s).collect(),
            right: mid.iter().zip(side).map(|(m, s)| m - s).collect(),
        }
    }

    fn peak(&self) -> f64 {
        self.left.iter().chain(&self.right).fold(0.0, |peak, v| peak.max(v.abs()))
    }

    fn scale(&mut self, gain: f64) {
        self.left.iter_mut().chain(self.right.iter_mut()).for_each(|v| *v *= gain);
    }
}

pub struct MatchResult {
    pub audio: Stereo,
    pub mid_fir: Vec<f64>,
    pub side_fir: Vec<f64>,
}

/// The analysis Matchering keeps about one track: its level and average spectra on the loudest pieces.
pub struct LevelAnalysis {
    pub mid: Vec<f64>,
    pub side: Vec<f64>,
    pub piece_size: usize,
    pub divisions: usize,
    loudest: Vec<usize>,
    pub match_rms: f64,
}

impl LevelAnalysis {
    pub fn new(audio: &Stereo) -> Self {
        let (mid, side) = audio.to_mid_side();
        let max_piece_size = (MAX_PIECE_SECONDS * INTERNAL_SAMPLE_RATE) as usize;
        let divisions = mid.len() / max_piece_size + 1;
        let piece_size = mid.len() / divisions;
        let (loudest, match_rms) = loudest_pieces(&mid, piece_size, divisions);
        Self {
            mid,
            side,
            piece_size,
            divisions,
            loudest,
            match_rms,
        }
    }

    fn pieces<'a>(&self, signal: &'a [f64]) -> impl Iterator<Item = &'a [f64]> {
        let piece_size = self.piece_size;
        self.loudest.iter().map(move |&piece| &signal[piece * piece_size..(piece + 1) * piece_size])
    }

    pub fn mid_spectrum(&self) -> Vec<f64> {
        average_spectrum(self.pieces(&self.mid))
    }

    pub fn side_spectrum(&self) -> Vec<f64> {
        average_spectrum(self.pieces(&self.side))
    }
}

fn rms(signal: &[f64]) -> f64 {
    (signal.iter().map(|v| v * v).sum::<f64>() / signal.len() as f64).sqrt()
}

/// Indices of pieces at or above the average piece RMS, and the RMS over just those pieces.
fn loudest_pieces(mid: &[f64], piece_size: usize, divisions: usize) -> (Vec<usize>, f64) {
    let rmses: Vec<f64> = (0..divisions).map(|piece| rms(&mid[piece * piece_size..(piece + 1) * piece_size])).collect();
    let average = rms(&rmses);
    let loudest: Vec<usize> = (0..divisions).filter(|&piece| rmses[piece] >= average).collect();
    let loudest_rmses: Vec<f64> = loudest.iter().map(|&piece| rmses[piece]).collect();
    (loudest, rms(&loudest_rmses))
}

/// Mean magnitude of non-overlapping boxcar FFT frames over all pieces (scipy.signal.stft scaling).
fn average_spectrum<'a>(pieces: impl Iterator<Item = &'a [f64]>) -> Vec<f64> {
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(FFT_SIZE);
    let mut input = fft.make_input_vec();
    let mut output = fft.make_output_vec();
    let mut sum = vec![0.0; SPECTRUM_BINS];
    let mut frames = 0usize;
    for piece in pieces {
        for frame in piece.as_chunks::<FFT_SIZE>().0 {
            input.copy_from_slice(frame);
            fft.process(&mut input, &mut output).expect("buffers come from the planner");
            for (total, bin) in sum.iter_mut().zip(&output) {
                *total += bin.norm() / FFT_SIZE as f64;
            }
            frames += 1;
        }
    }
    sum.iter().map(|total| total / frames.max(1) as f64).collect()
}

/// Reference/target spectral ratio, smoothed on a log-frequency grid (match_frequencies.py).
pub fn matching_curve(target_spectrum: &[f64], reference_spectrum: &[f64]) -> Vec<f64> {
    let ratio: Vec<f64> = reference_spectrum
        .iter()
        .zip(target_spectrum)
        .map(|(reference, target)| reference / target.max(MIN_VALUE))
        .collect();

    let nyquist = INTERNAL_SAMPLE_RATE * 0.5;
    let linear_grid: Vec<f64> = (0..SPECTRUM_BINS).map(|i| nyquist * i as f64 / (SPECTRUM_BINS - 1) as f64).collect();
    let log_points = (FFT_SIZE / 2) * LIN_LOG_OVERSAMPLING + 1;
    let log_start = (4.0 / FFT_SIZE as f64).log10();
    let log_grid: Vec<f64> = (0..log_points)
        .map(|i| nyquist * 10f64.powf(log_start * (1.0 - i as f64 / (log_points - 1) as f64)))
        .collect();

    let to_log = CubicSpline::new(&linear_grid, &ratio);
    let on_log: Vec<f64> = log_grid.iter().map(|&f| to_log.evaluate(f)).collect();
    let position: Vec<f64> = (0..log_points).map(|i| i as f64 / (log_points - 1) as f64).collect();
    let smoothed = lowess::lowess(&position, &on_log, LOWESS_FRAC, LOWESS_DELTA);
    let to_linear = CubicSpline::new(&log_grid, &smoothed);
    let mut curve: Vec<f64> = linear_grid.iter().map(|&f| to_linear.evaluate(f)).collect();
    curve[0] = 0.0;
    curve[1] = ratio[1];
    curve
}

/// Linear-phase FIR from a magnitude curve: irfft, centre (ifftshift), symmetric Hann window.
fn fir_from_curve(curve: &[f64]) -> Vec<f64> {
    let inverse = RealFftPlanner::<f64>::new().plan_fft_inverse(FFT_SIZE);
    let mut spectrum: Vec<Complex<f64>> = curve.iter().map(|&magnitude| Complex::new(magnitude, 0.0)).collect();
    let mut impulse = inverse.make_output_vec();
    inverse.process(&mut spectrum, &mut impulse).expect("buffers come from the planner");
    impulse.rotate_right(FFT_SIZE / 2);
    let last = (FFT_SIZE - 1) as f64;
    impulse
        .iter()
        .enumerate()
        .map(|(n, sample)| {
            let hann = 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / last).cos();
            sample / FFT_SIZE as f64 * hann
        })
        .collect()
}

/// scipy.signal.fftconvolve(signal, kernel, "same"), via overlap-add.
fn convolve_same(signal: &[f64], kernel: &[f64]) -> Vec<f64> {
    let fft_size = (CONVOLUTION_BLOCK + kernel.len() - 1).next_power_of_two();
    let mut planner = RealFftPlanner::<f64>::new();
    let forward = planner.plan_fft_forward(fft_size);
    let inverse = planner.plan_fft_inverse(fft_size);

    let mut kernel_input = forward.make_input_vec();
    kernel_input[..kernel.len()].copy_from_slice(kernel);
    let mut kernel_spectrum = forward.make_output_vec();
    forward.process(&mut kernel_input, &mut kernel_spectrum).expect("planner-sized buffers");

    let full_length = signal.len() + kernel.len() - 1;
    let mut full = vec![0.0; full_length];
    let mut block_input = forward.make_input_vec();
    let mut block_spectrum = forward.make_output_vec();
    let mut block_output = inverse.make_output_vec();
    for (block_index, block) in signal.chunks(CONVOLUTION_BLOCK).enumerate() {
        block_input.fill(0.0);
        block_input[..block.len()].copy_from_slice(block);
        forward.process(&mut block_input, &mut block_spectrum).expect("planner-sized buffers");
        for (bin, kernel_bin) in block_spectrum.iter_mut().zip(&kernel_spectrum) {
            *bin *= kernel_bin;
        }
        inverse.process(&mut block_spectrum, &mut block_output).expect("planner-sized buffers");
        let start = block_index * CONVOLUTION_BLOCK;
        let length = (block.len() + kernel.len() - 1).min(full_length - start);
        for (out, value) in full[start..start + length].iter_mut().zip(&block_output) {
            *out += value / fft_size as f64;
        }
    }
    let offset = (kernel.len() - 1) / 2;
    full[offset..offset + signal.len()].to_vec()
}

/// The full Matchering pipeline: returns the mastered target.
pub fn master(target: &Stereo, reference: &Stereo) -> MatchResult {
    let mut reference = Stereo {
        left: reference.left.clone(),
        right: reference.right.clone(),
    };
    let reference_peak = reference.peak();
    let final_amplitude_coefficient = if reference_peak < THRESHOLD {
        (reference_peak / THRESHOLD).max(MIN_VALUE)
    } else {
        1.0
    };
    reference.scale(1.0 / final_amplitude_coefficient);

    let target_levels = LevelAnalysis::new(target);
    let reference_levels = LevelAnalysis::new(&reference);
    let level_gain = reference_levels.match_rms / target_levels.match_rms.max(MIN_VALUE);
    let target_mid: Vec<f64> = target_levels.mid.iter().map(|v| v * level_gain).collect();
    let target_side: Vec<f64> = target_levels.side.iter().map(|v| v * level_gain).collect();

    let scaled = |spectrum: Vec<f64>| spectrum.into_iter().map(|v| v * level_gain).collect::<Vec<_>>();
    let mid_fir = fir_from_curve(&matching_curve(
        &scaled(target_levels.mid_spectrum()),
        &reference_levels.mid_spectrum(),
    ));
    let side_fir = fir_from_curve(&matching_curve(
        &scaled(target_levels.side_spectrum()),
        &reference_levels.side_spectrum(),
    ));

    let mut result_mid = convolve_same(&target_mid, &mid_fir);
    let result_side = convolve_same(&target_side, &side_fir);
    let mut result = Stereo::from_mid_side(&result_mid, &result_side);

    for _ in 0..RMS_CORRECTION_STEPS {
        let clipped: Vec<f64> = result_mid.iter().map(|v| v.clamp(-1.0, 1.0)).collect();
        let (_, clipped_match_rms) = loudest_pieces(&clipped, target_levels.piece_size, target_levels.divisions);
        let correction = reference_levels.match_rms / clipped_match_rms.max(MIN_VALUE);
        result_mid.iter_mut().for_each(|v| *v *= correction);
        result.scale(correction);
    }

    hyrax::limit(&mut result.left, &mut result.right, INTERNAL_SAMPLE_RATE);
    result.scale(final_amplitude_coefficient);
    MatchResult {
        audio: result,
        mid_fir,
        side_fir,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_track(seconds: f64, brightness: f64, level: f64) -> Stereo {
        let frames = (seconds * INTERNAL_SAMPLE_RATE) as usize;
        let mut seed: u32 = 7;
        let mut noise = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f64 / (1u32 << 24) as f64 * 2.0 - 1.0
        };
        // One-pole low-pass on white noise: lower `brightness` means darker.
        let mut state = [0.0f64; 2];
        let mut left = Vec::with_capacity(frames);
        let mut right = Vec::with_capacity(frames);
        for _ in 0..frames {
            state[0] += brightness * (noise() - state[0]);
            state[1] += brightness * (noise() - state[1]);
            left.push(level * state[0]);
            right.push(level * state[1]);
        }
        Stereo { left, right }
    }

    #[test]
    fn matching_a_track_to_itself_gives_a_flat_curve() {
        let track = test_track(20.0, 0.3, 0.5);
        let levels = LevelAnalysis::new(&track);
        let curve = matching_curve(&levels.mid_spectrum(), &levels.mid_spectrum());
        for (bin, value) in curve.iter().enumerate().skip(1) {
            assert!((value - 1.0).abs() < 1e-6, "bin {bin}: {value}");
        }
    }

    #[test]
    fn fir_of_a_flat_curve_is_a_centred_impulse() {
        let curve = vec![1.0; SPECTRUM_BINS];
        let fir = fir_from_curve(&curve);
        // The symmetric Hann window (N - 1 denominator) peaks just below 1 at the centre sample.
        assert!((fir[FFT_SIZE / 2] - 1.0).abs() < 1e-6);
        let off_centre = fir.iter().enumerate().filter(|(n, _)| *n != FFT_SIZE / 2).map(|(_, v)| v.abs()).fold(0.0, f64::max);
        assert!(off_centre < 1e-9);
    }

    #[test]
    fn convolution_matches_direct_computation() {
        let signal: Vec<f64> = (0..70_000).map(|n| ((n * 31) % 17) as f64 - 8.0).collect();
        let kernel: Vec<f64> = (0..33).map(|n| 1.0 / (1.0 + n as f64)).collect();
        let fast = convolve_same(&signal, &kernel);
        let offset = (kernel.len() - 1) / 2;
        for n in [0, 1, 100, 65_535, 65_536, 69_999] {
            let direct: f64 = (0..kernel.len())
                .filter_map(|k| (n + offset).checked_sub(k).filter(|&i| i < signal.len()).map(|i| signal[i] * kernel[k]))
                .sum();
            assert!((fast[n] - direct).abs() < 1e-7, "sample {n}");
        }
    }

    #[test]
    fn mastering_a_dark_quiet_track_to_a_bright_loud_one_brightens_and_raises_it() {
        let target = test_track(20.0, 0.05, 0.2);
        let reference = test_track(20.0, 0.6, 0.9);
        let result = master(&target, &reference);
        let target_levels = LevelAnalysis::new(&target);
        let result_levels = LevelAnalysis::new(&result.audio);
        assert!(result_levels.match_rms > 2.0 * target_levels.match_rms);
        let high_bin = SPECTRUM_BINS * 3 / 4;
        let target_tilt = target_levels.mid_spectrum()[high_bin] / target_levels.mid_spectrum()[50];
        let result_tilt = result_levels.mid_spectrum()[high_bin] / result_levels.mid_spectrum()[50];
        assert!(result_tilt > 4.0 * target_tilt, "tilt {target_tilt} -> {result_tilt}");
        assert!(result.audio.peak() <= THRESHOLD + 1e-12);
    }
}
