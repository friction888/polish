//! What the assistant measures in a captured excerpt.

use super::targets::{ALL_GENRES, Genre};
use crate::chain::Frame;
use crate::equalizer::{BandSettings, BandShape, };
use crate::biquad::{BiquadState, Coefficients};
use crate::loudness::LoudnessMeter;
use realfft::RealFftPlanner;

const GRID_POINTS: usize = 120;
const GRID_MIN_HZ: f64 = 20.0;
const GRID_MAX_HZ: f64 = 20_000.0;
/// Long frames so 1/3-octave averaging still has many bins in the bass (2.9 Hz bins at 48 kHz).
const FFT_SIZE: usize = 16_384;
const HOP: usize = FFT_SIZE / 2;
/// Each grid point averages ±1/6 octave: 1/3-octave smoothing.
const HALF_BAND_OCTAVES: f64 = 1.0 / 6.0;
const NORMALIZE_LOW_HZ: f64 = 500.0;
const NORMALIZE_HIGH_HZ: f64 = 2_000.0;
const CREST_WINDOW_SECONDS: f32 = 3.0;
const LOW_BAND_HZ: f32 = 250.0;
const SIDE_ANALYSIS_ABOVE_HZ: f32 = 300.0;
const SILENT_RMS: f64 = 1e-5;
/// Genre suggestion compares tone only over the range most mixes share.
const SUGGESTION_RANGE_HZ: (f64, f64) = (40.0, 16_000.0);

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Features {
    /// Mid spectrum on `grid_frequencies()`, 1/3-octave smoothed, 500 Hz–2 kHz normalised to 0 dB.
    pub tone_db: Vec<f64>,
    pub integrated_lufs: f64,
    pub true_peak_dbtp: f64,
    /// Median peak-to-RMS over 3 s windows, full band.
    pub crest_db: f64,
    /// Same for 20–250 Hz.
    pub low_crest_db: f64,
    /// Side energy relative to mid above 300 Hz.
    pub side_to_mid_db: f64,
    /// Strongest narrow peak in 1–10 kHz: 1/12-octave level over the 1/3-octave level around it (dB).
    /// Lasting resonances stand out in the long-term spectrum; single notes average away.
    #[serde(default)]
    pub resonance_db: f64,
    pub suggested_genre: Genre,
}

pub fn grid_frequencies() -> Vec<f64> {
    let span = (GRID_MAX_HZ / GRID_MIN_HZ).ln();
    (0..GRID_POINTS).map(|i| GRID_MIN_HZ * (span * i as f64 / (GRID_POINTS - 1) as f64).exp()).collect()
}

/// Subtracts the 500 Hz–2 kHz mean so tone compares independently of level.
pub fn normalize_tone(levels_db: &mut [f64]) {
    let frequencies = grid_frequencies();
    let window: Vec<f64> = frequencies
        .iter()
        .zip(levels_db.iter())
        .filter(|(f, _)| (NORMALIZE_LOW_HZ..=NORMALIZE_HIGH_HZ).contains(*f))
        .map(|(_, level)| *level)
        .collect();
    let mean = window.iter().sum::<f64>() / window.len() as f64;
    levels_db.iter_mut().for_each(|level| *level -= mean);
}

pub fn analyze(audio: &[Frame], sample_rate: f32) -> Features {
    let mid: Vec<f64> = audio.iter().map(|[l, r]| 0.5 * (*l as f64 + *r as f64)).collect();
    let side: Vec<f64> = audio.iter().map(|[l, r]| 0.5 * (*l as f64 - *r as f64)).collect();

    let power = average_power_spectrum(&mid);
    let mut tone_db = smoothed_spectrum_db(&power, sample_rate as f64 / FFT_SIZE as f64);
    normalize_tone(&mut tone_db);
    let resonance_db = strongest_resonance_db(&power, sample_rate);

    let mut meter = LoudnessMeter::new(sample_rate as u32);
    let interleaved: Vec<f32> = audio.iter().flatten().copied().collect();
    meter.add_interleaved(&interleaved);
    let reading = meter.reading();

    let window = (CREST_WINDOW_SECONDS * sample_rate) as usize;
    let low_band = filtered(&mid, &[(BandShape::HighCut, LOW_BAND_HZ), (BandShape::HighCut, LOW_BAND_HZ), (BandShape::LowCut, 20.0)], sample_rate);
    let high_mid = filtered(&mid, &[(BandShape::LowCut, SIDE_ANALYSIS_ABOVE_HZ)], sample_rate);
    let high_side = filtered(&side, &[(BandShape::LowCut, SIDE_ANALYSIS_ABOVE_HZ)], sample_rate);
    let energy = |signal: &[f64]| signal.iter().map(|v| v * v).sum::<f64>().max(1e-20);

    let suggested_genre = nearest_genre(&tone_db);
    Features {
        tone_db,
        integrated_lufs: reading.integrated_lufs,
        true_peak_dbtp: reading.true_peak_dbtp,
        crest_db: median_crest_db(&mid, window),
        low_crest_db: median_crest_db(&low_band, window),
        side_to_mid_db: 10.0 * (energy(&high_side) / energy(&high_mid)).log10(),
        resonance_db,
        suggested_genre,
    }
}

/// Average power spectrum (Hann, 50% overlap), one value per FFT bin.
fn average_power_spectrum(signal: &[f64]) -> Vec<f64> {
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(FFT_SIZE);
    let window: Vec<f64> = (0..FFT_SIZE)
        .map(|n| 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / FFT_SIZE as f64).cos())
        .collect();
    let mut input = fft.make_input_vec();
    let mut output = fft.make_output_vec();
    let mut power = vec![0.0; FFT_SIZE / 2 + 1];
    let mut frames = 0;
    let mut start = 0;
    while start + FFT_SIZE <= signal.len() {
        for (n, sample) in input.iter_mut().enumerate() {
            *sample = signal[start + n] * window[n];
        }
        fft.process(&mut input, &mut output).expect("planner-sized buffers");
        for (total, bin) in power.iter_mut().zip(&output) {
            *total += bin.norm_sqr();
        }
        frames += 1;
        start += HOP;
    }
    let frames = frames.max(1) as f64;
    power.iter_mut().for_each(|bin| *bin /= frames);
    power
}

/// A power spectrum (bins `bin_hz` apart) sampled on the log grid with 1/3-octave averaging, in dB.
/// Public so Polish Analyzer measures tone exactly like the genre calibration.
pub fn smoothed_spectrum_db(power: &[f64], bin_hz: f64) -> Vec<f64> {
    let last_bin = power.len() - 1;
    grid_frequencies()
        .iter()
        .map(|&centre| {
            let edge = 2f64.powf(HALF_BAND_OCTAVES);
            let low = ((centre / edge / bin_hz).ceil() as usize).min(last_bin);
            let high = ((centre * edge / bin_hz).floor() as usize).min(last_bin);
            let mean = if high >= low {
                power[low..=high].iter().sum::<f64>() / (high - low + 1) as f64
            } else {
                power[((centre / bin_hz).round() as usize).min(last_bin)]
            };
            10.0 * mean.max(1e-30).log10()
        })
        .collect()
}

fn filtered(signal: &[f64], stages: &[(BandShape, f32)], sample_rate: f32) -> Vec<f64> {
    let designs: Vec<Coefficients> = stages
        .iter()
        .map(|&(shape, frequency_hz)| {
            crate::equalizer::design(
                &BandSettings {
                    enabled: true,
                    shape,
                    frequency_hz,
                    gain_db: 0.0,
                    q: 0.0,
                },
                sample_rate,
            )
        })
        .collect();
    let mut states = vec![BiquadState::default(); designs.len()];
    signal
        .iter()
        .map(|&x| states.iter_mut().zip(&designs).fold(x, |value, (state, c)| state.process(value, c)))
        .collect()
}

fn median_crest_db(signal: &[f64], window: usize) -> f64 {
    let mut crests: Vec<f64> = signal
        .chunks(window.max(1))
        .filter_map(|chunk| {
            let rms = (chunk.iter().map(|v| v * v).sum::<f64>() / chunk.len() as f64).sqrt();
            let peak = chunk.iter().fold(0.0f64, |p, v| p.max(v.abs()));
            (rms > SILENT_RMS).then(|| 20.0 * (peak / rms).log10())
        })
        .collect();
    if crests.is_empty() {
        return 0.0;
    }
    crests.sort_by(f64::total_cmp);
    crests[crests.len() / 2]
}

const RESONANCE_RANGE_HZ: (f64, f64) = (1_000.0, 10_000.0);
const TWELFTH_OCTAVE_HALF: f64 = 1.029_302_236_643_492; // 2^(1/24)
const THIRD_OCTAVE_HALF: f64 = 1.122_462_048_309_373; // 2^(1/6)

fn strongest_resonance_db(power: &[f64], sample_rate: f32) -> f64 {
    let bin_hz = sample_rate as f64 / FFT_SIZE as f64;
    let mut prefix = vec![0.0; power.len() + 1];
    for (k, value) in power.iter().enumerate() {
        prefix[k + 1] = prefix[k] + value;
    }
    let mean = |centre: f64, half_width: f64| {
        let low = ((centre / half_width / bin_hz).floor() as usize).max(1);
        let high = ((centre * half_width / bin_hz).ceil() as usize).min(power.len() - 1);
        (prefix[high + 1] - prefix[low]) / (high - low + 1) as f64
    };
    let first = (RESONANCE_RANGE_HZ.0 / bin_hz) as usize;
    let last = ((RESONANCE_RANGE_HZ.1 / bin_hz) as usize).min(power.len() - 2);
    (first..=last)
        .map(|k| {
            let centre = k as f64 * bin_hz;
            10.0 * (mean(centre, TWELFTH_OCTAVE_HALF).max(1e-30) / mean(centre, THIRD_OCTAVE_HALF).max(1e-30)).log10()
        })
        .fold(0.0, f64::max)
}

/// The genre whose target curve is closest to the measured tone (a hint, not a classifier).
pub fn nearest_genre(tone_db: &[f64]) -> Genre {
    let frequencies = grid_frequencies();
    let distance = |genre: &Genre| {
        let target = genre.target();
        let mut curve: Vec<f64> = frequencies.iter().map(|&f| target.level_db(f)).collect();
        normalize_tone(&mut curve);
        frequencies
            .iter()
            .zip(tone_db.iter().zip(&curve))
            .filter(|(f, _)| (SUGGESTION_RANGE_HZ.0..=SUGGESTION_RANGE_HZ.1).contains(*f))
            .map(|(_, (measured, wanted))| (measured - wanted).powi(2))
            .sum::<f64>()
    };
    *ALL_GENRES
        .iter()
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        .expect("there are genres")
}
