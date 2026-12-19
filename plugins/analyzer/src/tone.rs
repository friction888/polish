//! Long-term tone, measured exactly like `polish_dsp::assistant::features` (the measurement the genre
//! targets were calibrated with), but fed block by block so a whole song needs no buffer. Plus the
//! comparison with a genre target or a reference: per-band difference and the genre's tunnel.
//!
//! The smoothing and the nearest genre are `polish_dsp::assistant::features`' own (shared 2026-11-22); only
//! the power averaging is local, because it runs block by block. A test keeps the result equal to `analyze`.

pub use polish_dsp::assistant::features::nearest_genre;
use polish_dsp::assistant::features::{grid_frequencies, normalize_tone, smoothed_spectrum_db};
use polish_dsp::assistant::targets::{BAND_EDGES_HZ, Genre};
use realfft::{RealFftPlanner, RealToComplex};
use polish_dsp::match_eq::ReferenceAnalysis;
use polish_dsp::matchering::{self, INTERNAL_SAMPLE_RATE};
use std::sync::Arc;

const FFT_SIZE: usize = 16_384;
const HOP: usize = FFT_SIZE / 2;
pub const BAND_COUNT: usize = 6;
/// The 500 Hz–2 kHz band carries the normalisation, so it always reads ~0 and is never judged.
pub const NORMALIZATION_BAND: usize = 3;
pub const BAND_NAMES: [&str; BAND_COUNT] = ["Sub", "Bass", "Low-mids", "Mids", "Presence", "Air"];

/// Average power spectrum of the mid signal, Hann window, 50 % overlap, one value per FFT bin.
pub struct ToneMeter {
    fft: Arc<dyn RealToComplex<f64>>,
    window: Vec<f64>,
    pending: Vec<f64>,
    input: Vec<f64>,
    output: Vec<realfft::num_complex::Complex<f64>>,
    power_sum: Vec<f64>,
    frames: usize,
    sample_rate: f64,
}

impl ToneMeter {
    pub fn new(sample_rate: f64) -> Self {
        let fft = RealFftPlanner::<f64>::new().plan_fft_forward(FFT_SIZE);
        let window = (0..FFT_SIZE).map(|n| 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / FFT_SIZE as f64).cos()).collect();
        Self {
            input: fft.make_input_vec(),
            output: fft.make_output_vec(),
            fft,
            window,
            pending: Vec::with_capacity(FFT_SIZE),
            power_sum: vec![0.0; FFT_SIZE / 2 + 1],
            frames: 0,
            sample_rate,
        }
    }

    pub fn add(&mut self, mid: f64) {
        self.pending.push(mid);
        if self.pending.len() == FFT_SIZE {
            self.analyse_frame();
            self.pending.drain(..HOP);
        }
    }

    fn analyse_frame(&mut self) {
        for ((input, sample), weight) in self.input.iter_mut().zip(&self.pending).zip(&self.window) {
            *input = sample * weight;
        }
        self.fft.process(&mut self.input, &mut self.output).expect("planner-sized buffers");
        for (total, bin) in self.power_sum.iter_mut().zip(&self.output) {
            *total += bin.norm_sqr();
        }
        self.frames += 1;
    }

    /// Tone on `grid_frequencies()`, 500 Hz–2 kHz at 0 dB; `None` before the first full FFT frame.
    pub fn tone_db(&self) -> Option<Vec<f64>> {
        if self.frames == 0 {
            return None;
        }
        let power: Vec<f64> = self.power_sum.iter().map(|sum| sum / self.frames as f64).collect();
        Some(normalized_tone(&power, self.sample_rate / FFT_SIZE as f64))
    }
}

/// Power per bin (bins `bin_hz` apart) → 1/3-octave-smoothed, normalised tone on the grid.
/// A library reference's tone on the Analyzer's grid, normalised like a measured tone. Matchering keeps
/// the mean magnitude of boxcar frames of the loudest pieces; squared, it stands in for power.
/// ponytail: mean magnitude squared is not mean power, and boxcar frames leak more than Hann; both
/// shift the 1/3-octave curve by a fraction of a dB on music. Upgrade path: store a power spectrum.
pub fn reference_tone_db(analysis: &ReferenceAnalysis) -> Vec<f64> {
    let power: Vec<f64> = analysis.mid_spectrum.iter().map(|magnitude| magnitude * magnitude).collect();
    normalized_tone(&power, INTERNAL_SAMPLE_RATE / matchering::FFT_SIZE as f64)
}

pub fn normalized_tone(power: &[f64], bin_hz: f64) -> Vec<f64> {
    let mut tone = smoothed_spectrum_db(power, bin_hz);
    normalize_tone(&mut tone);
    tone
}


/// A genre's target curve on the grid, normalised like a measured tone.
pub fn genre_curve(genre: Genre) -> Vec<f64> {
    let target = genre.target();
    let mut curve: Vec<f64> = grid_frequencies().iter().map(|&f| target.level_db(f)).collect();
    normalize_tone(&mut curve);
    curve
}

/// Mean of (measured − target) over each band's grid points, in dB.
pub fn band_differences_db(tone_db: &[f64], target_db: &[f64]) -> [f64; BAND_COUNT] {
    let frequencies = grid_frequencies();
    BAND_EDGES_HZ.map(|(low, high)| {
        let differences: Vec<f64> = frequencies
            .iter()
            .zip(tone_db.iter().zip(target_db))
            .filter(|(f, _)| (low..high).contains(*f))
            .map(|(_, (measured, wanted))| measured - wanted)
            .collect();
        differences.iter().sum::<f64>() / differences.len().max(1) as f64
    })
}

/// "Bass (60–150 Hz)".
pub fn band_label(band: usize) -> String {
    let (low, high) = BAND_EDGES_HZ[band];
    let hz = |f: f64| if f >= 1_000.0 { format!("{}k", f / 1_000.0) } else { format!("{f}") };
    format!("{} ({}–{} Hz)", BAND_NAMES[band], hz(low), hz(high))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_references_tone_matches_the_measured_tone_of_the_same_audio() {
        use crate::test_signals::pink_noise;
        use polish_dsp::matchering::Stereo;
        let left = pink_noise(30 * INTERNAL_SAMPLE_RATE as usize, 11);
        let right = pink_noise(left.len(), 12);
        let analysis = ReferenceAnalysis::analyze(&Stereo { left: left.clone(), right: right.clone() });
        let mut meter = ToneMeter::new(INTERNAL_SAMPLE_RATE);
        left.iter().zip(&right).for_each(|(l, r)| meter.add(0.5 * (l + r)));
        let differences = band_differences_db(&meter.tone_db().unwrap(), &reference_tone_db(&analysis));
        for difference in differences {
            assert!(difference.abs() < 1.0, "{differences:?}");
        }
    }
    use crate::test_signals::pink_noise;
    use polish_dsp::assistant::features;

    const RATE: f64 = 48_000.0;

    #[test]
    fn incremental_tone_equals_the_calibration_measurement() {
        let noise = pink_noise(10 * RATE as usize, 1);
        let other = pink_noise(10 * RATE as usize, 2);
        let audio: Vec<[f32; 2]> = noise.iter().zip(&other).map(|(l, r)| [*l as f32, *r as f32]).collect();
        let reference = features::analyze(&audio, RATE as f32).tone_db;
        let mut meter = ToneMeter::new(RATE);
        audio.iter().for_each(|[l, r]| meter.add(0.5 * (*l as f64 + *r as f64)));
        let tone = meter.tone_db().unwrap();
        for (a, b) in tone.iter().zip(&reference) {
            assert!((a - b).abs() < 1e-9, "{a} vs {b}");
        }
    }

    #[test]
    fn pink_noise_has_no_offsets_against_pink() {
        let noise = pink_noise(30 * RATE as usize, 3);
        let mut meter = ToneMeter::new(RATE);
        noise.iter().for_each(|&x| meter.add(x));
        let pink_curve: Vec<f64> = {
            let mut curve: Vec<f64> = grid_frequencies().iter().map(|f| -3.0 * (f / 1_000.0).log2()).collect();
            normalize_tone(&mut curve);
            curve
        };
        let differences = band_differences_db(&meter.tone_db().unwrap(), &pink_curve);
        // Sub to Air: the Kellet filter is within ±0.5 dB of pink from 10 Hz up; allow FFT variance.
        for (band, difference) in differences.iter().enumerate() {
            assert!(difference.abs() < 1.0, "{} off by {difference:.2} dB", BAND_NAMES[band]);
        }
    }

    #[test]
    fn a_planted_bass_boost_shows_only_in_the_bass_band() {
        let pop = genre_curve(Genre::Pop);
        let planted: Vec<f64> = grid_frequencies()
            .iter()
            .zip(&pop)
            .map(|(&f, &level)| if (60.0..150.0).contains(&f) { level + 6.0 } else { level })
            .collect();
        let differences = band_differences_db(&planted, &pop);
        for (band, difference) in differences.iter().enumerate() {
            let expected = if band == 1 { 6.0 } else { 0.0 };
            assert!((difference - expected).abs() < 1e-9, "{}: {difference}", BAND_NAMES[band]);
        }
        assert_eq!(nearest_genre(&pop), Genre::Pop);
    }
}
