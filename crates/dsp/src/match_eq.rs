//! Real-time reference matching built on the Matchering port.
//!
//! Offline part: a reference is analysed once into a small `ReferenceAnalysis` (no audio kept);
//! several references average into one; `learn` turns a captured excerpt of the target into
//! `MatchCurves`. Real-time part: the curves become linear-phase Mid/Side FIR kernels at the host
//! rate (with Tone / Width / Level amounts), run by `MatchEq` with warm-up and crossfaded swaps.

use crate::matchering::{FFT_SIZE, INTERNAL_SAMPLE_RATE, LevelAnalysis, SPECTRUM_BINS, Stereo, matching_curve};
use fft_convolver::FFTConvolver;
use realfft::RealFftPlanner;
use realfft::num_complex::Complex;
use serde::{Deserialize, Serialize};

const ANALYSIS_VERSION: u32 = 1;
/// Deliberate deviation from Matchering: never boost or cut more than this.
pub const MAX_CORRECTION_DB: f64 = 12.0;
const MIN_VALUE: f64 = 1e-6;
const CONVOLVER_BLOCK: usize = 512;
const CROSSFADE_SECONDS: f32 = 0.05;
const RESAMPLER_CHUNK: usize = 1024;
const STEREO: usize = 2;

/// What Polish keeps about a reference track: level and average spectra of its loudest pieces.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReferenceAnalysis {
    pub version: u32,
    pub match_rms: f64,
    #[serde(deserialize_with = "spectrum_bins")]
    pub mid_spectrum: Vec<f64>,
    #[serde(deserialize_with = "spectrum_bins")]
    pub side_spectrum: Vec<f64>,
    /// Polish's own loudness reading, used when the assistant matches the reference's loudness.
    #[serde(default)]
    pub integrated_lufs: Option<f64>,
    #[serde(default)]
    pub true_peak_dbtp: Option<f64>,
}

impl ReferenceAnalysis {
    /// `audio` must be at `INTERNAL_SAMPLE_RATE` (see `resample_to_internal`).
    pub fn analyze(audio: &Stereo) -> Self {
        let levels = LevelAnalysis::new(audio);
        let mut meter = crate::loudness::LoudnessMeter::new(INTERNAL_SAMPLE_RATE as u32);
        let interleaved: Vec<f32> = audio.left.iter().zip(&audio.right).flat_map(|(l, r)| [*l as f32, *r as f32]).collect();
        meter.add_interleaved(&interleaved);
        let reading = meter.reading();
        Self {
            version: ANALYSIS_VERSION,
            match_rms: levels.match_rms,
            mid_spectrum: levels.mid_spectrum(),
            side_spectrum: levels.side_spectrum(),
            integrated_lufs: Some(reading.integrated_lufs),
            true_peak_dbtp: Some(reading.true_peak_dbtp),
        }
    }

    /// Loudness-equalised geometric mean, so every reference counts equally whatever its level.
    pub fn average(references: &[ReferenceAnalysis]) -> Option<Self> {
        let count = references.len() as f64;
        let first = references.first()?;
        let common_rms = (references.iter().map(|r| r.match_rms.max(MIN_VALUE).ln()).sum::<f64>() / count).exp();
        let average_spectrum = |spectrum: fn(&ReferenceAnalysis) -> &Vec<f64>| {
            (0..spectrum(first).len())
                .map(|bin| {
                    let log_sum: f64 = references
                        .iter()
                        .map(|r| (spectrum(r)[bin] * common_rms / r.match_rms.max(MIN_VALUE)).max(MIN_VALUE).ln())
                        .sum();
                    (log_sum / count).exp()
                })
                .collect()
        };
        let loudness: Vec<f64> = references.iter().filter_map(|r| r.integrated_lufs).collect();
        Some(Self {
            version: ANALYSIS_VERSION,
            match_rms: common_rms,
            mid_spectrum: average_spectrum(|r| &r.mid_spectrum),
            side_spectrum: average_spectrum(|r| &r.side_spectrum),
            integrated_lufs: (!loudness.is_empty()).then(|| loudness.iter().sum::<f64>() / loudness.len() as f64),
            true_peak_dbtp: references.iter().filter_map(|r| r.true_peak_dbtp).reduce(f64::max),
        })
    }
}

/// Learned correction: Mid and Side gain curves on the 44.1 kHz FFT grid, plus the level gain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatchCurves {
    #[serde(deserialize_with = "spectrum_bins")]
    pub mid: Vec<f64>,
    #[serde(deserialize_with = "spectrum_bins")]
    pub side: Vec<f64>,
    pub level_gain: f64,
}

/// A saved spectrum or curve: refuses anything but `SPECTRUM_BINS` finite values, so a damaged
/// project or library file loads as "nothing learned" instead of panicking on indexing.
fn spectrum_bins<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<f64>, D::Error> {
    let values = Vec::<f64>::deserialize(deserializer)?;
    if values.len() != SPECTRUM_BINS || !values.iter().all(|value| value.is_finite()) {
        return Err(serde::de::Error::custom(format!("expected {SPECTRUM_BINS} finite values, got {}", values.len())));
    }
    Ok(values)
}

/// Matchering's level and frequency matching of `target` (at `INTERNAL_SAMPLE_RATE`) to `reference`.
pub fn learn(target: &Stereo, reference: &ReferenceAnalysis) -> MatchCurves {
    let levels = LevelAnalysis::new(target);
    let level_gain = reference.match_rms / levels.match_rms.max(MIN_VALUE);
    let scaled = |spectrum: Vec<f64>| spectrum.into_iter().map(|v| v * level_gain).collect::<Vec<_>>();
    MatchCurves {
        mid: matching_curve(&scaled(levels.mid_spectrum()), &reference.mid_spectrum),
        side: matching_curve(&scaled(levels.side_spectrum()), &reference.side_spectrum),
        level_gain,
    }
}

/// High-quality resampling of a whole stereo signal to `INTERNAL_SAMPLE_RATE`.
pub fn resample_to_internal(audio: &Stereo, sample_rate: f64) -> Stereo {
    resample(audio, sample_rate, INTERNAL_SAMPLE_RATE)
}

/// High-quality resampling of a whole stereo signal (offline).
pub fn resample(audio: &Stereo, from_rate: f64, to_rate: f64) -> Stereo {
    use rubato::audioadapter::Adapter;
    use rubato::audioadapter_buffers::direct::SequentialSliceOfVecs;
    use rubato::{Fft, FixedSync, Resampler};

    let unchanged = || Stereo {
        left: audio.left.clone(),
        right: audio.right.clone(),
    };
    // A rate below 1 Hz (0 from a broken file header) can't be resampled. Callers validate rates;
    // this only keeps a bad one from panicking.
    if from_rate as usize == to_rate as usize || !(from_rate >= 1.0 && to_rate >= 1.0) {
        return unchanged();
    }
    let frames = audio.left.len();
    let channels = [audio.left.clone(), audio.right.clone()];
    let input = SequentialSliceOfVecs::new(&channels, STEREO, frames).expect("both channels have `frames` samples");
    let Ok(mut resampler) = Fft::<f64>::new(from_rate as usize, to_rate as usize, RESAMPLER_CHUNK, STEREO, FixedSync::Both)
    else {
        return unchanged();
    };
    let output = resampler.process_all(&input, frames, None).expect("buffers sized by rubato");
    let read = |channel| (0..output.frames()).map(|frame| output.read_sample(channel, frame).unwrap_or(0.0)).collect();
    Stereo {
        left: read(0),
        right: read(1),
    }
}

/// Tone (Mid curve), Width (Side curve) and Level amounts, each 0.0 = off to 1.0 = full match.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatchAmounts {
    pub tone: f64,
    pub width: f64,
    pub level: f64,
}

/// FIR length that keeps about the same frequency resolution at every host rate.
pub fn kernel_length(sample_rate: f32) -> usize {
    match sample_rate {
        rate if rate <= 50_000.0 => FFT_SIZE,
        rate if rate <= 100_000.0 => 2 * FFT_SIZE,
        _ => 4 * FFT_SIZE,
    }
}

/// Gain (linear) of `curve` at `frequency_hz`, clamped to ±`MAX_CORRECTION_DB`.
pub fn curve_gain(curve: &[f64], frequency_hz: f64) -> f64 {
    let bin_hz = INTERNAL_SAMPLE_RATE / FFT_SIZE as f64;
    let position = (frequency_hz / bin_hz).min((SPECTRUM_BINS - 1) as f64);
    let lower = position.floor() as usize;
    let upper = (lower + 1).min(SPECTRUM_BINS - 1);
    let fraction = position - lower as f64;
    let gain = curve[lower] * (1.0 - fraction) + curve[upper] * fraction;
    let limit = 10f64.powf(MAX_CORRECTION_DB / 20.0);
    gain.clamp(1.0 / limit, limit)
}

/// Linear-phase kernel for `curve` raised to `amount` (scales the correction in dB), at the host rate.
fn build_kernel(curve: &[f64], amount: f64, sample_rate: f32) -> Vec<f32> {
    let length = kernel_length(sample_rate);
    let inverse = RealFftPlanner::<f64>::new().plan_fft_inverse(length);
    let mut spectrum: Vec<Complex<f64>> = (0..=length / 2)
        .map(|bin| {
            let frequency = bin as f64 * sample_rate as f64 / length as f64;
            Complex::new(curve_gain(curve, frequency).powf(amount), 0.0)
        })
        .collect();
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

/// Everything the audio thread needs for one match setting. Built (and allocated) off the audio thread.
pub struct ConvolverPair {
    mid: FFTConvolver<f32>,
    side: FFTConvolver<f32>,
    gain: f32,
}

impl ConvolverPair {
    pub fn new(curves: &MatchCurves, amounts: MatchAmounts, sample_rate: f32) -> Self {
        let convolver = |kernel: Vec<f32>| {
            let mut convolver = FFTConvolver::default();
            convolver.init(CONVOLVER_BLOCK, &kernel).expect("block size is non-zero");
            convolver
        };
        Self {
            mid: convolver(build_kernel(&curves.mid, amounts.tone, sample_rate)),
            side: convolver(build_kernel(&curves.side, amounts.width, sample_rate)),
            gain: curves.level_gain.max(MIN_VALUE).powf(amounts.level) as f32,
        }
    }
}

/// What the Match EQ currently plays: a pure delay (off) or a convolver pair.
pub enum MatchSource {
    Bypass,
    Convolvers(Box<ConvolverPair>),
}

/// Scratch buffers for one processing chunk.
struct Scratch {
    mid: Vec<f32>,
    side: Vec<f32>,
    current: [Vec<f32>; STEREO],
    incoming: [Vec<f32>; STEREO],
}

pub struct MatchEq {
    latency: usize,
    delay: [Vec<f32>; STEREO],
    delay_position: usize,
    current: MatchSource,
    incoming: Option<MatchSource>,
    /// Samples the incoming convolvers still need before their output is valid.
    warm_up_left: usize,
    fade_position: usize,
    fade_length: usize,
    scratch: Scratch,
}

impl MatchEq {
    /// Allocates; call outside the audio thread. Blocks longer than `max_block` are split.
    pub fn new(sample_rate: f32, max_block: usize) -> Self {
        let latency = kernel_length(sample_rate) / 2;
        let buffer = || vec![0.0; max_block.max(1)];
        Self {
            latency,
            delay: [vec![0.0; latency], vec![0.0; latency]],
            delay_position: 0,
            current: MatchSource::Bypass,
            incoming: None,
            warm_up_left: 0,
            fade_position: 0,
            fade_length: (CROSSFADE_SECONDS * sample_rate) as usize,
            scratch: Scratch {
                mid: buffer(),
                side: buffer(),
                current: [buffer(), buffer()],
                incoming: [buffer(), buffer()],
            },
        }
    }

    /// Delay of the linear-phase kernel (and of the bypass path); report it to the host.
    pub fn latency_samples(&self) -> usize {
        self.latency
    }

    /// Makes `source` current immediately, with no warm-up or crossfade (offline rendering).
    pub fn start_with(&mut self, source: MatchSource) {
        self.current = source;
        self.incoming = None;
    }

    /// Starts a crossfade to `source`. Returns a source that was waiting and is now dropped
    /// from the queue; free it off the audio thread.
    pub fn switch_to(&mut self, source: MatchSource) -> Option<MatchSource> {
        if matches!(source, MatchSource::Bypass) && matches!(self.current, MatchSource::Bypass) {
            // Already bypassed: just cancel any pending switch (the delay line must not run twice).
            return self.incoming.take();
        }
        self.warm_up_left = match source {
            MatchSource::Bypass => 0,
            MatchSource::Convolvers(_) => 2 * self.latency,
        };
        self.fade_position = 0;
        self.incoming.replace(source)
    }

    /// Processes in place. Sources retired by a finished crossfade are handed to `retire`.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], mut retire: impl FnMut(MatchSource)) {
        let chunk_size = self.scratch.mid.len();
        for (left, right) in left.chunks_mut(chunk_size).zip(right.chunks_mut(chunk_size)) {
            self.process_chunk(left, right, &mut retire);
        }
    }

    fn process_chunk(&mut self, left: &mut [f32], right: &mut [f32], retire: &mut impl FnMut(MatchSource)) {
        let length = left.len();
        let scratch = &mut self.scratch;
        for n in 0..length {
            scratch.mid[n] = 0.5 * (left[n] + right[n]);
            scratch.side[n] = 0.5 * (left[n] - right[n]);
        }
        let (mid, side) = (&scratch.mid[..length], &scratch.side[..length]);

        // The delay line always runs so the bypass source is ready whenever it is faded in.
        render(&mut self.current, mid, side, &mut scratch.current, length, &mut self.delay, self.delay_position);
        if let Some(incoming) = self.incoming.as_mut() {
            render(incoming, mid, side, &mut scratch.incoming, length, &mut self.delay, self.delay_position);
        }
        let bypass_rendered = matches!(self.current, MatchSource::Bypass)
            || matches!(self.incoming, Some(MatchSource::Bypass));
        if !bypass_rendered {
            advance_delay(&mut self.delay, self.delay_position, mid, side);
        }
        self.delay_position = (self.delay_position + length) % self.latency;

        for n in 0..length {
            let (mut out_mid, mut out_side) = (scratch.current[0][n], scratch.current[1][n]);
            if self.incoming.is_some() {
                if self.warm_up_left > 0 {
                    self.warm_up_left -= 1;
                } else {
                    let fade = (self.fade_position as f32 / self.fade_length as f32).min(1.0);
                    out_mid += fade * (scratch.incoming[0][n] - out_mid);
                    out_side += fade * (scratch.incoming[1][n] - out_side);
                    self.fade_position += 1;
                }
            }
            left[n] = out_mid + out_side;
            right[n] = out_mid - out_side;
        }

        if self.incoming.is_some() && self.warm_up_left == 0 && self.fade_position >= self.fade_length {
            let finished = self.incoming.take().expect("checked above");
            retire(std::mem::replace(&mut self.current, finished));
        }
    }
}

/// Writes one source's Mid/Side output for this chunk into `output`.
fn render(
    source: &mut MatchSource,
    mid: &[f32],
    side: &[f32],
    output: &mut [Vec<f32>; STEREO],
    length: usize,
    delay: &mut [Vec<f32>; STEREO],
    delay_position: usize,
) {
    match source {
        MatchSource::Bypass => {
            let latency = delay[0].len();
            for n in 0..length {
                let index = (delay_position + n) % latency;
                output[0][n] = std::mem::replace(&mut delay[0][index], mid[n]);
                output[1][n] = std::mem::replace(&mut delay[1][index], side[n]);
            }
        }
        MatchSource::Convolvers(pair) => {
            // Lengths always match, so the convolver cannot fail.
            let _ = pair.mid.process(mid, &mut output[0][..length]);
            let _ = pair.side.process(side, &mut output[1][..length]);
            for channel in output.iter_mut() {
                channel[..length].iter_mut().for_each(|sample| *sample *= pair.gain);
            }
        }
    }
}

fn advance_delay(delay: &mut [Vec<f32>; STEREO], delay_position: usize, mid: &[f32], side: &[f32]) {
    let latency = delay[0].len();
    for n in 0..mid.len() {
        let index = (delay_position + n) % latency;
        delay[0][index] = mid[n];
        delay[1][index] = side[n];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    #[test]
    fn saved_curves_with_short_vectors_are_refused() {
        let short = r#"{"mid":[1.0,1.0],"side":[1.0],"level_gain":1.0}"#;
        assert!(serde_json::from_str::<MatchCurves>(short).is_err());
        let full = vec![1.0; SPECTRUM_BINS];
        let curves = MatchCurves { mid: full.clone(), side: full, level_gain: 1.0 };
        let saved = serde_json::to_string(&curves).unwrap();
        assert_eq!(serde_json::from_str::<MatchCurves>(&saved).unwrap(), curves);
    }

    fn noise_track(seconds: f64, brightness: f64, level: f64, seed: u32) -> Stereo {
        let frames = (seconds * INTERNAL_SAMPLE_RATE) as usize;
        let mut state = seed;
        let mut noise = move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f64 / (1u32 << 24) as f64 * 2.0 - 1.0
        };
        let mut filtered = [0.0f64; 2];
        let mut left = Vec::with_capacity(frames);
        let mut right = Vec::with_capacity(frames);
        for _ in 0..frames {
            filtered[0] += brightness * (noise() - filtered[0]);
            filtered[1] += brightness * (noise() - filtered[1]);
            left.push(level * filtered[0]);
            right.push(level * filtered[1]);
        }
        Stereo { left, right }
    }

    fn some_curves() -> MatchCurves {
        let target = noise_track(16.0, 0.1, 0.3, 1);
        let reference = ReferenceAnalysis::analyze(&noise_track(16.0, 0.5, 0.6, 2));
        learn(&target, &reference)
    }

    #[test]
    fn library_entries_round_trip_without_audio() {
        let analysis = ReferenceAnalysis::analyze(&noise_track(16.0, 0.4, 0.5, 3));
        let json = serde_json::to_string(&analysis).unwrap();
        assert!(json.len() < 120_000, "entry is {} bytes", json.len());
        let reloaded: ReferenceAnalysis = serde_json::from_str(&json).unwrap();
        assert_eq!(reloaded, analysis);
        let target = noise_track(16.0, 0.1, 0.3, 4);
        assert_eq!(learn(&target, &reloaded), learn(&target, &analysis));
    }

    #[test]
    fn averaging_identical_references_changes_nothing_but_level_balance() {
        let one = ReferenceAnalysis::analyze(&noise_track(16.0, 0.4, 0.5, 5));
        let louder = ReferenceAnalysis {
            match_rms: one.match_rms * 2.0,
            mid_spectrum: one.mid_spectrum.iter().map(|v| v * 2.0).collect(),
            side_spectrum: one.side_spectrum.iter().map(|v| v * 2.0).collect(),
            ..one.clone()
        };
        let average = ReferenceAnalysis::average(&[one.clone(), louder]).unwrap();
        // Same tonal shape: the spectrum-to-level ratio is unchanged.
        for (averaged, original) in average.mid_spectrum.iter().zip(&one.mid_spectrum) {
            let ratio = (averaged / average.match_rms) / (original / one.match_rms);
            assert!((ratio - 1.0).abs() < 1e-9);
        }
        assert!(ReferenceAnalysis::average(&[]).is_none());
    }

    #[test]
    fn full_amount_kernel_follows_the_curve_within_the_clamp() {
        let curves = some_curves();
        let kernel = build_kernel(&curves.mid, 1.0, RATE);
        let length = kernel.len();
        let mut input: Vec<f64> = kernel.iter().map(|&v| v as f64).collect();
        let fft = RealFftPlanner::<f64>::new().plan_fft_forward(length);
        let mut spectrum = fft.make_output_vec();
        fft.process(&mut input, &mut spectrum).unwrap();
        for frequency in [200.0, 1_000.0, 5_000.0] {
            let bin = (frequency * length as f64 / RATE as f64).round() as usize;
            let measured = 20.0 * spectrum[bin].norm().log10();
            let wanted = 20.0 * curve_gain(&curves.mid, bin as f64 * RATE as f64 / length as f64).log10();
            assert!((measured - wanted).abs() < 0.2, "{frequency} Hz: {measured} vs {wanted}");
        }
    }

    /// Amount 0% must null against the dry signal delayed by the kernel latency.
    #[test]
    fn zero_amounts_null_against_the_delayed_dry_signal() {
        let block = 256;
        let mut match_eq = MatchEq::new(RATE, block);
        let latency = match_eq.latency_samples();
        let zero = MatchAmounts { tone: 0.0, width: 0.0, level: 0.0 };
        let mut retired = Vec::new();
        assert!(match_eq.switch_to(MatchSource::Convolvers(Box::new(ConvolverPair::new(&some_curves(), zero, RATE)))).is_none());

        let total = RATE as usize;
        let input: Vec<[f32; 2]> = (0..total)
            .map(|n| {
                let t = n as f32 / RATE;
                [(t * 440.0 * std::f32::consts::TAU).sin() * 0.5, (t * 97.0 * std::f32::consts::TAU).cos() * 0.3]
            })
            .collect();
        let mut output = Vec::with_capacity(total);
        for chunk in input.chunks(block) {
            let mut left: Vec<f32> = chunk.iter().map(|f| f[0]).collect();
            let mut right: Vec<f32> = chunk.iter().map(|f| f[1]).collect();
            match_eq.process(&mut left, &mut right, |source| retired.push(source));
            output.extend(left.into_iter().zip(right).map(|(l, r)| [l, r]));
        }
        assert_eq!(retired.len(), 1, "the bypass source is retired after the crossfade");
        for n in total / 2..total {
            for channel in 0..2 {
                let error = (output[n][channel] - input[n - latency][channel]).abs();
                assert!(error < 1e-5, "sample {n} channel {channel}: error {error}");
            }
        }
    }

    #[test]
    fn resampling_keeps_duration_and_level() {
        let rate = 48_000.0;
        let frames = 48_000;
        let tone: Vec<f64> = (0..frames).map(|n| 0.5 * (std::f64::consts::TAU * 1_000.0 * n as f64 / rate).sin()).collect();
        let resampled = resample_to_internal(&Stereo { left: tone.clone(), right: tone }, rate);
        assert!((resampled.left.len() as f64 - INTERNAL_SAMPLE_RATE).abs() <= 2.0, "{} frames", resampled.left.len());
        let middle = &resampled.left[4_000..40_000];
        let rms = (middle.iter().map(|v| v * v).sum::<f64>() / middle.len() as f64).sqrt();
        assert!((rms - 0.5 / 2f64.sqrt()).abs() < 1e-3, "rms {rms}");
    }
}
