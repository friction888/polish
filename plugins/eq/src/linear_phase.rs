//! Linear-phase mode: the bands' summed magnitude as zero-phase FIR kernels.
//!
//! Each band is a 2×2 matrix on [L, R] at every frequency (Left/Right touch one channel, Mid/Side mix
//! them), multiplied in band order like the zero-latency cascade. The product gives four kernels
//! (L→L, R→L, L→R, R→R); the cross pair is skipped when no band uses Mid or Side. Kernels are built off
//! the audio thread and swapped in with a warm-up and a short crossfade, as Polish Mastering's Match EQ.

use crate::filters::{BandDesign, BandFilter, Placement};
use fft_convolver::FFTConvolver;
use realfft::RealFftPlanner;
use realfft::num_complex::Complex;

const STEREO: usize = 2;
const CONVOLVER_BLOCK: usize = 512;
const CROSSFADE_SECONDS: f32 = 0.05;

/// 16384 taps at 44.1/48 kHz: 2.9 Hz bins, enough for 20 Hz bands (RESEARCH.md "Phase").
pub fn kernel_length(sample_rate: f32) -> usize {
    const BASE: usize = 16_384;
    match sample_rate {
        rate if rate <= 50_000.0 => BASE,
        rate if rate <= 100_000.0 => 2 * BASE,
        _ => 4 * BASE,
    }
}

pub fn latency_samples(sample_rate: f32) -> usize {
    kernel_length(sample_rate) / 2
}

type Matrix = [[f64; STEREO]; STEREO];
const IDENTITY: Matrix = [[1.0, 0.0], [0.0, 1.0]];

fn band_matrix(placement: Placement, gain: f64) -> Matrix {
    let (sum, difference) = ((gain + 1.0) / 2.0, (gain - 1.0) / 2.0);
    match placement {
        Placement::Stereo => [[gain, 0.0], [0.0, gain]],
        Placement::Left => [[gain, 0.0], [0.0, 1.0]],
        Placement::Right => [[1.0, 0.0], [0.0, gain]],
        Placement::Mid => [[sum, difference], [difference, sum]],
        Placement::Side => [[sum, -difference], [-difference, sum]],
    }
}

fn multiply(after: &Matrix, before: &Matrix) -> Matrix {
    std::array::from_fn(|row| std::array::from_fn(|column| (0..STEREO).map(|k| after[row][k] * before[k][column]).sum()))
}

/// Linear magnitude matrix of every band together at `frequency_hz`; [output][input].
pub fn response_matrix(filters: &[(BandFilter, Placement)], frequency_hz: f32, sample_rate: f32) -> Matrix {
    filters.iter().fold(IDENTITY, |total, (filter, placement)| {
        multiply(&band_matrix(*placement, filter.magnitude(frequency_hz, sample_rate)), &total)
    })
}

/// Everything the audio thread needs for one EQ setting. Built (and allocated) off the audio thread.
pub struct Kernels {
    /// [output][input]; the cross terms are `None` when the matrix is diagonal.
    convolvers: [[Option<FFTConvolver<f32>>; STEREO]; STEREO],
}

impl Kernels {
    pub fn new(designs: &[BandDesign], sample_rate: f32) -> Self {
        let filters: Vec<(BandFilter, Placement)> = designs
            .iter()
            .filter(|design| !design.is_neutral())
            .map(|design| (BandFilter::design(design, sample_rate), design.placement))
            .collect();
        let crosses = filters.iter().any(|(_, placement)| matches!(placement, Placement::Mid | Placement::Side));
        let length = kernel_length(sample_rate);
        let matrices: Vec<Matrix> = (0..=length / 2)
            .map(|bin| response_matrix(&filters, (bin as f64 * sample_rate as f64 / length as f64) as f32, sample_rate))
            .collect();
        let convolvers = std::array::from_fn(|output| {
            std::array::from_fn(|input| {
                (output == input || crosses).then(|| {
                    let kernel = zero_phase_kernel(matrices.iter().map(|matrix| matrix[output][input]), length);
                    let mut convolver = FFTConvolver::default();
                    convolver.init(CONVOLVER_BLOCK, &kernel).expect("block size is non-zero");
                    convolver
                })
            })
        });
        Self { convolvers }
    }

    /// Adds this setting's output for `input` into `output` (both [channel][sample]).
    fn render(&mut self, input: &[&[f32]; STEREO], output: &mut [Vec<f32>; STEREO], scratch: &mut [f32]) {
        let length = input[0].len();
        for (row, out) in self.convolvers.iter_mut().zip(output.iter_mut()) {
            out[..length].fill(0.0);
            for (convolver, channel_input) in row.iter_mut().zip(input) {
                if let Some(convolver) = convolver {
                    // Lengths always match, so the convolver cannot fail.
                    let _ = convolver.process(channel_input, &mut scratch[..length]);
                    out[..length].iter_mut().zip(&scratch[..length]).for_each(|(sum, sample)| *sum += sample);
                }
            }
        }
    }
}

/// Real, symmetric FIR for a zero-phase magnitude given per bin (DC to Nyquist), centred at length / 2.
fn zero_phase_kernel(magnitudes: impl Iterator<Item = f64>, length: usize) -> Vec<f32> {
    let inverse = RealFftPlanner::<f64>::new().plan_fft_inverse(length);
    let mut spectrum: Vec<Complex<f64>> = magnitudes.map(|gain| Complex::new(gain, 0.0)).collect();
    let mut impulse = inverse.make_output_vec();
    inverse.process(&mut spectrum, &mut impulse).expect("buffers come from the planner");
    impulse.rotate_right(length / 2);
    let last = (length - 1) as f64;
    impulse
        .iter()
        .enumerate()
        .map(|(n, sample)| {
            let hann = 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / last).cos();
            (sample / length as f64 * hann) as f32
        })
        .collect()
}

pub struct LinearPhaseEq {
    current: Box<Kernels>,
    incoming: Option<Box<Kernels>>,
    warm_up_left: usize,
    warm_up_length: usize,
    fade_position: usize,
    fade_length: usize,
    current_output: [Vec<f32>; STEREO],
    incoming_output: [Vec<f32>; STEREO],
    scratch: Vec<f32>,
}

impl LinearPhaseEq {
    /// Allocates; call outside the audio thread. Longer blocks are split into `max_block` chunks.
    pub fn new(kernels: Box<Kernels>, sample_rate: f32, max_block: usize) -> Self {
        let buffer = || vec![0.0; max_block.max(1)];
        Self {
            current: kernels,
            incoming: None,
            warm_up_left: 0,
            warm_up_length: kernel_length(sample_rate),
            fade_position: 0,
            fade_length: (CROSSFADE_SECONDS * sample_rate) as usize,
            current_output: [buffer(), buffer()],
            incoming_output: [buffer(), buffer()],
            scratch: buffer(),
        }
    }

    /// Ready for new kernels (no crossfade running).
    pub fn is_idle(&self) -> bool {
        self.incoming.is_none()
    }

    /// Starts warming up `kernels`; they fade in once their history is full.
    pub fn switch_to(&mut self, kernels: Box<Kernels>) -> Option<Box<Kernels>> {
        self.warm_up_left = self.warm_up_length;
        self.fade_position = 0;
        self.incoming.replace(kernels)
    }

    /// Processes in place. Kernels retired by a finished crossfade go to `retire` (free them elsewhere).
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], mut retire: impl FnMut(Box<Kernels>)) {
        let chunk = self.scratch.len();
        for (left, right) in left.chunks_mut(chunk).zip(right.chunks_mut(chunk)) {
            self.process_chunk(left, right, &mut retire);
        }
    }

    fn process_chunk(&mut self, left: &mut [f32], right: &mut [f32], retire: &mut impl FnMut(Box<Kernels>)) {
        let length = left.len();
        let input: [&[f32]; STEREO] = [left, right];
        self.current.render(&input, &mut self.current_output, &mut self.scratch);
        if let Some(incoming) = self.incoming.as_mut() {
            incoming.render(&input, &mut self.incoming_output, &mut self.scratch);
        }
        for n in 0..length {
            let mut frame = [self.current_output[0][n], self.current_output[1][n]];
            if self.incoming.is_some() {
                if self.warm_up_left > 0 {
                    self.warm_up_left -= 1;
                } else {
                    let fade = (self.fade_position as f32 / self.fade_length as f32).min(1.0);
                    for (channel, sample) in frame.iter_mut().enumerate() {
                        *sample += fade * (self.incoming_output[channel][n] - *sample);
                    }
                    self.fade_position += 1;
                }
            }
            left[n] = frame[0];
            right[n] = frame[1];
        }
        if self.incoming.is_some() && self.warm_up_left == 0 && self.fade_position >= self.fade_length {
            let finished = self.incoming.take().expect("checked above");
            retire(std::mem::replace(&mut self.current, finished));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::BandType;
    use crate::filters::tests::{RATE, band};
    use crate::zero_latency::BAND_COUNT;

    fn designs(bands: &[BandDesign]) -> [BandDesign; BAND_COUNT] {
        let off = BandDesign { enabled: false, ..band(BandType::Bell, 1_000.0, 0.0, 1.0) };
        std::array::from_fn(|index| bands.get(index).copied().unwrap_or(off))
    }

    /// Runs `seconds` of a stereo signal through, returning both output channels.
    fn run(eq: &mut LinearPhaseEq, signal: impl Fn(usize) -> [f32; 2], frames: usize) -> [Vec<f32>; 2] {
        let mut left: Vec<f32> = (0..frames).map(|n| signal(n)[0]).collect();
        let mut right: Vec<f32> = (0..frames).map(|n| signal(n)[1]).collect();
        for (left, right) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
            eq.process(left, right, drop);
        }
        [left, right]
    }

    #[test]
    fn an_impulse_arrives_exactly_latency_samples_late() {
        let kernels = Box::new(Kernels::new(&designs(&[]), RATE));
        let mut eq = LinearPhaseEq::new(kernels, RATE, 1024);
        let latency = latency_samples(RATE);
        let [left, _] = run(&mut eq, |n| if n == 0 { [1.0, 1.0] } else { [0.0, 0.0] }, 2 * latency);
        let peak = left.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap();
        assert_eq!(peak.0, latency);
        assert!((peak.1 - 1.0).abs() < 1e-3, "peak {}", peak.1);
    }

    #[test]
    fn mid_bell_matches_its_curve_and_leaves_side_alone() {
        let mid_bell = BandDesign { placement: Placement::Mid, ..band(BandType::Bell, 1_000.0, -6.0, 1.0) };
        let kernels = Box::new(Kernels::new(&designs(&[mid_bell]), RATE));
        let mut eq = LinearPhaseEq::new(kernels, RATE, 1024);
        let frames = 3 * kernel_length(RATE);
        let sine = |n: usize| (std::f64::consts::TAU * 1_000.0 * n as f64 / RATE as f64).sin() as f32;
        let rms_db = |samples: &[f32]| {
            let tail = &samples[samples.len() / 2..];
            (10.0 * (tail.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / tail.len() as f64 / 0.5).log10()) as f32
        };
        let [mono, _] = run(&mut eq, |n| [sine(n), sine(n)], frames);
        assert!((rms_db(&mono) + 6.0).abs() < 0.1, "mid {}", rms_db(&mono));
        let mut eq = LinearPhaseEq::new(Box::new(Kernels::new(&designs(&[mid_bell]), RATE)), RATE, 1024);
        let [side, _] = run(&mut eq, |n| [sine(n), -sine(n)], frames);
        assert!(rms_db(&side).abs() < 0.05, "side {}", rms_db(&side));
    }
}
