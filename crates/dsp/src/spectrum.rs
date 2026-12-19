//! Display spectrum: Hann-windowed FFT of the mid signal, reduced to log-spaced points.

use realfft::{RealFftPlanner, RealToComplex};
use std::sync::Arc;

pub const FFT_SIZE: usize = 4096;
/// 75% overlap.
const HOP_SIZE: usize = FFT_SIZE / 4;
pub const DISPLAY_POINTS: usize = 192;
pub const DISPLAY_MIN_HZ: f32 = 20.0;
pub const DISPLAY_MAX_HZ: f32 = 20_000.0;
/// Each point covers ±1/12 octave, i.e. 1/6-octave smoothing.
const HALF_BAND_OCTAVES: f32 = 1.0 / 12.0;
pub const FLOOR_DB: f32 = -100.0;
/// Fraction of the way a falling point moves toward the new value per FFT frame.
const FALL_SMOOTHING: f32 = 0.25;

/// Log-spaced centre frequencies of the display points, shared with the GUI.
pub fn display_frequencies() -> [f32; DISPLAY_POINTS] {
    let span = (DISPLAY_MAX_HZ / DISPLAY_MIN_HZ).ln();
    std::array::from_fn(|point| {
        DISPLAY_MIN_HZ * (span * point as f32 / (DISPLAY_POINTS - 1) as f32).exp()
    })
}

pub struct SpectrumAnalyzer {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    history: Vec<f32>,
    write_position: usize,
    samples_since_frame: usize,
    fft_input: Vec<f32>,
    fft_output: Vec<realfft::num_complex::Complex<f32>>,
    /// Inclusive FFT bin range for each display point.
    bin_ranges: Vec<(usize, usize)>,
    display_db: [f32; DISPLAY_POINTS],
    magnitude_scale: f32,
}

impl SpectrumAnalyzer {
    pub fn new(sample_rate: f32) -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT_SIZE);
        let window: Vec<f32> = (0..FFT_SIZE)
            .map(|n| 0.5 - 0.5 * (std::f32::consts::TAU * n as f32 / FFT_SIZE as f32).cos())
            .collect();
        // A full-scale sine reads 0 dB: undo the window's coherent gain and the one-sided split.
        let magnitude_scale = 2.0 / window.iter().sum::<f32>();
        let bin_hz = sample_rate / FFT_SIZE as f32;
        let last_bin = FFT_SIZE / 2;
        let bin_ranges = display_frequencies()
            .iter()
            .map(|&centre| {
                let band_edge = 2f32.powf(HALF_BAND_OCTAVES);
                let low = ((centre / band_edge / bin_hz).floor() as usize).min(last_bin);
                let high = ((centre * band_edge / bin_hz).ceil() as usize).clamp(low, last_bin);
                (low, high)
            })
            .collect();
        Self {
            fft_input: fft.make_input_vec(),
            fft_output: fft.make_output_vec(),
            fft,
            window,
            history: vec![0.0; FFT_SIZE],
            write_position: 0,
            samples_since_frame: 0,
            bin_ranges,
            display_db: [FLOOR_DB; DISPLAY_POINTS],
            magnitude_scale,
        }
    }

    /// Feeds interleaved stereo frames; analyses the mid signal (L+R)/2.
    pub fn add_interleaved(&mut self, frames: &[f32]) {
        for frame in frames.as_chunks::<2>().0 {
            self.history[self.write_position] = 0.5 * (frame[0] + frame[1]);
            self.write_position = (self.write_position + 1) % FFT_SIZE;
            self.samples_since_frame += 1;
            if self.samples_since_frame == HOP_SIZE {
                self.samples_since_frame = 0;
                self.analyse_frame();
            }
        }
    }

    pub fn display_db(&self) -> [f32; DISPLAY_POINTS] {
        self.display_db
    }

    fn analyse_frame(&mut self) {
        for (n, input) in self.fft_input.iter_mut().enumerate() {
            let oldest_first = (self.write_position + n) % FFT_SIZE;
            *input = self.history[oldest_first] * self.window[n];
        }
        // Buffers are sized by the planner, so this cannot fail.
        let _ = self.fft.process(&mut self.fft_input, &mut self.fft_output);

        for (point, &(low, high)) in self.bin_ranges.iter().enumerate() {
            let peak = self.fft_output[low..=high]
                .iter()
                .map(|bin| bin.norm())
                .fold(0.0f32, f32::max);
            let level = (20.0 * (peak * self.magnitude_scale).max(1e-10).log10()).max(FLOOR_DB);
            let shown = &mut self.display_db[point];
            *shown = if level > *shown {
                level
            } else {
                *shown + (level - *shown) * FALL_SMOOTHING
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;
    /// Hann scalloping loses up to 1.42 dB between bins.
    const SCALLOP_TOLERANCE_DB: f32 = 1.5;

    #[test]
    fn half_scale_sine_peaks_at_minus_six_db_at_its_frequency() {
        let mut analyzer = SpectrumAnalyzer::new(RATE);
        let amplitude = 0.5;
        let frames: Vec<f32> = (0..RATE as usize)
            .flat_map(|n| {
                let sample = amplitude * (std::f32::consts::TAU * 1_000.0 * n as f32 / RATE).sin();
                [sample, sample]
            })
            .collect();
        analyzer.add_interleaved(&frames);

        let frequencies = display_frequencies();
        let display = analyzer.display_db();
        let nearest = |hz: f32| {
            (0..DISPLAY_POINTS)
                .min_by(|&a, &b| (frequencies[a] - hz).abs().total_cmp(&(frequencies[b] - hz).abs()))
                .unwrap()
        };
        let at_tone = display[nearest(1_000.0)];
        assert!((at_tone + 6.02).abs() <= SCALLOP_TOLERANCE_DB, "read {at_tone}");
        assert!(display[nearest(5_000.0)] < -60.0);
    }
}
