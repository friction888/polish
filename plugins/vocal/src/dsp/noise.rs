//! Spectral noise reduction: Wiener gain from a decision-directed a-priori SNR (Ephraim & Malah 1984;
//! Cappé 1994 shows this smoothing is what removes musical noise), with a gain floor at −Amount dB.
//! The noise spectrum is tracked by minimum statistics (Martin 2001) or learned from a quiet stretch.
//! One gain per bin for both channels (linked), from their average power.

use super::{NoiseMode, NoiseSettings};
use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::f64::consts::TAU;
use std::sync::Arc;

/// Frames of ≈ 21 ms (speech-enhancement practice: 20–32 ms).
const FRAME_SECONDS: f64 = 0.0213;
/// 75 % overlap.
const HOPS_PER_FRAME: usize = 4;
/// √Hann on both sides sums to this over the overlapping frames.
const WINDOW_OVERLAP_SUM: f64 = HOPS_PER_FRAME as f64 / 2.0;
/// Decision-directed weight (Ephraim & Malah; Cappé).
const DECISION_DIRECTED_ALPHA: f64 = 0.98;
/// Lower limit of the a-priori SNR (Cappé: −15…−25 dB keeps a natural residual).
const MIN_PRIOR_SNR: f64 = 0.003_162; // −25 dB
/// Power smoothing for the minimum search (Martin's fixed-α simplification).
const POWER_SMOOTHING: f64 = 0.85;
/// The minimum is searched over this long (spans a pause between phrases)…
const MINIMUM_WINDOW_SECONDS: f64 = 1.5;
/// …in this many sub-windows, so a rising noise floor is followed within one sub-window.
const SUB_WINDOWS: usize = 8;
/// Minimum of the smoothed power ÷ its mean for steady noise at these settings, measured by
/// `minimum_statistics_bias_is_measured` (1.6 read 2.7 dB low; 75 % overlap makes neighbouring frames
/// correlated, so the minimum sits further under the mean than Martin 2006's ≈ 1.5–2).
const MINIMUM_BIAS: f64 = 3.0;
const SILENCE: f64 = 1e-20;

/// FFT length at `rate`: the power of two closest to 21 ms (1024 at 44.1/48 kHz, 2048 at 88.2/96 kHz).
pub fn frame_size(rate: f64) -> usize {
    let ideal = FRAME_SECONDS * rate;
    let below = (ideal as usize).next_power_of_two() / 2;
    if ideal / below as f64 > (2 * below) as f64 / ideal { 2 * below } else { below }.max(256)
}

pub struct NoiseReducer {
    size: usize,
    hop: usize,
    fill: usize,
    window: Vec<f64>,
    input: [Vec<f64>; 2],
    output: [Vec<f64>; 2],
    forward: Arc<dyn RealToComplex<f64>>,
    inverse: Arc<dyn ComplexToReal<f64>>,
    time: Vec<f64>,
    spectra: [Vec<Complex<f64>>; 2],
    scratch_forward: Vec<Complex<f64>>,
    scratch_inverse: Vec<Complex<f64>>,
    /// Per bin: smoothed power, current sub-window minimum, minima of the finished sub-windows.
    smoothed: Vec<f64>,
    current_minimum: Vec<f64>,
    minima: Vec<[f64; SUB_WINDOWS]>,
    frames_per_sub_window: usize,
    frames_in_sub_window: usize,
    sub_window: usize,
    adaptive_noise: Vec<f64>,
    /// Learned profile: sum of powers and frame count while learning.
    learned_sum: Vec<f64>,
    learned_frames: usize,
    learning: bool,
    learned_noise: Vec<f64>,
    /// Clean-speech power estimate of the previous frame (decision-directed).
    previous_clean: Vec<f64>,
    /// Average reduction over the last frame, dB (for the GUI).
    reduction_db: f64,
}

impl NoiseReducer {
    pub fn new(rate: f64) -> Self {
        let size = frame_size(rate);
        let hop = size / HOPS_PER_FRAME;
        let bins = size / 2 + 1;
        let mut planner = RealFftPlanner::<f64>::new();
        let forward = planner.plan_fft_forward(size);
        let inverse = planner.plan_fft_inverse(size);
        let window = (0..size).map(|n| (0.5 - 0.5 * (TAU * n as f64 / size as f64).cos()).sqrt()).collect();
        let frames_per_sub_window = ((MINIMUM_WINDOW_SECONDS * rate / hop as f64) / SUB_WINDOWS as f64).ceil() as usize;
        Self {
            size,
            hop,
            fill: 0,
            window,
            input: [vec![0.0; size], vec![0.0; size]],
            output: [vec![0.0; size], vec![0.0; size]],
            time: forward.make_input_vec(),
            spectra: [forward.make_output_vec(), forward.make_output_vec()],
            scratch_forward: forward.make_scratch_vec(),
            scratch_inverse: inverse.make_scratch_vec(),
            forward,
            inverse,
            smoothed: vec![0.0; bins],
            current_minimum: vec![f64::MAX; bins],
            minima: vec![[f64::MAX; SUB_WINDOWS]; bins],
            frames_per_sub_window,
            frames_in_sub_window: 0,
            sub_window: 0,
            adaptive_noise: vec![SILENCE; bins],
            learned_sum: vec![0.0; bins],
            learned_frames: 0,
            learning: false,
            learned_noise: Vec::with_capacity(bins),
            previous_clean: vec![0.0; bins],
            reduction_db: 0.0,
        }
    }

    pub fn bins(&self) -> usize {
        self.size / 2 + 1
    }

    /// Starts or stops learning. Starting clears the old profile; stopping keeps what was heard.
    pub fn set_learning(&mut self, learning: bool) {
        if learning && !self.learning {
            self.learned_sum.iter_mut().for_each(|sum| *sum = 0.0);
            self.learned_frames = 0;
        }
        if !learning && self.learning && self.learned_frames > 0 {
            let frames = self.learned_frames as f64;
            self.learned_noise.clear();
            self.learned_noise.extend(self.learned_sum.iter().map(|sum| sum / frames));
        }
        self.learning = learning;
    }

    /// The learned noise power per bin, empty until something was learned.
    pub fn learned_profile(&self) -> &[f64] {
        &self.learned_noise
    }

    /// Restores a saved profile; ignored when it was saved at another frame size.
    pub fn set_learned_profile(&mut self, profile: &[f64]) {
        if profile.len() == self.bins() {
            self.learned_noise.clear();
            self.learned_noise.extend_from_slice(profile);
        }
    }

    /// The noise estimate in use per bin (power).
    fn noise(&self, mode: NoiseMode) -> &[f64] {
        match mode {
            NoiseMode::Learned if !self.learned_noise.is_empty() => &self.learned_noise,
            _ => &self.adaptive_noise,
        }
    }

    /// One stereo frame in, the frame from `latency` samples ago out, plus the last frame's average
    /// reduction in dB. `None` passes the signal (delayed) without reduction.
    pub fn process(&mut self, frame: [f64; 2], settings: Option<&NoiseSettings>) -> ([f64; 2], f64) {
        let out = [self.output[0][self.fill], self.output[1][self.fill]];
        let position = self.size - self.hop + self.fill;
        self.input[0][position] = frame[0];
        self.input[1][position] = frame[1];
        self.fill += 1;
        if self.fill == self.hop {
            self.fill = 0;
            self.run_frame(settings);
        }
        (out, if settings.is_some() { self.reduction_db } else { 0.0 })
    }

    fn run_frame(&mut self, settings: Option<&NoiseSettings>) {
        for channel in 0..2 {
            for (n, sample) in self.time.iter_mut().enumerate() {
                *sample = self.input[channel][n] * self.window[n];
            }
            let _ = self.forward.process_with_scratch(&mut self.time, &mut self.spectra[channel], &mut self.scratch_forward);
        }
        self.track_noise();
        match settings {
            Some(settings) => self.apply_gains(settings),
            None => self.reduction_db = 0.0,
        }
        let scale = 1.0 / (self.size as f64 * WINDOW_OVERLAP_SUM);
        for channel in 0..2 {
            let spectrum = &mut self.spectra[channel];
            spectrum[0].im = 0.0;
            if let Some(last) = spectrum.last_mut() {
                last.im = 0.0;
            }
            let _ = self.inverse.process_with_scratch(spectrum, &mut self.time, &mut self.scratch_inverse);
            let output = &mut self.output[channel];
            output.copy_within(self.hop.., 0);
            let tail = self.size - self.hop;
            output[tail..].iter_mut().for_each(|sample| *sample = 0.0);
            for (n, sample) in output.iter_mut().enumerate() {
                *sample += self.time[n] * self.window[n] * scale;
            }
            self.input[channel].copy_within(self.hop.., 0);
        }
    }

    fn bin_power(&self, bin: usize) -> f64 {
        0.5 * (self.spectra[0][bin].norm_sqr() + self.spectra[1][bin].norm_sqr())
    }

    /// Minimum statistics (smoothed power, minimum over sub-windows, bias) and the learned average.
    fn track_noise(&mut self) {
        let finished_sub_window = self.frames_in_sub_window + 1 >= self.frames_per_sub_window;
        for bin in 0..self.bins() {
            let power = self.bin_power(bin);
            if self.learning {
                self.learned_sum[bin] += power;
            }
            let smoothed = POWER_SMOOTHING * self.smoothed[bin] + (1.0 - POWER_SMOOTHING) * power;
            self.smoothed[bin] = smoothed;
            self.current_minimum[bin] = self.current_minimum[bin].min(smoothed);
            let minimum = self.minima[bin].iter().copied().fold(self.current_minimum[bin], f64::min);
            self.adaptive_noise[bin] = (minimum * MINIMUM_BIAS).max(SILENCE);
            if finished_sub_window {
                self.minima[bin][self.sub_window] = self.current_minimum[bin];
                self.current_minimum[bin] = f64::MAX;
            }
        }
        if self.learning {
            self.learned_frames += 1;
        }
        if finished_sub_window {
            self.frames_in_sub_window = 0;
            self.sub_window = (self.sub_window + 1) % SUB_WINDOWS;
        } else {
            self.frames_in_sub_window += 1;
        }
    }

    fn apply_gains(&mut self, settings: &NoiseSettings) {
        let floor = 10f64.powf(-settings.amount_db.max(0.0) / 20.0);
        let mut gain_power_sum = 0.0;
        for bin in 0..self.bins() {
            let power = self.bin_power(bin);
            let noise = self.noise(settings.mode)[bin].max(SILENCE);
            let posterior = power / noise;
            let prior = (DECISION_DIRECTED_ALPHA * self.previous_clean[bin] / noise
                + (1.0 - DECISION_DIRECTED_ALPHA) * (posterior - 1.0).max(0.0))
            .max(MIN_PRIOR_SNR);
            let wiener = prior / (1.0 + prior);
            self.previous_clean[bin] = wiener * wiener * power;
            let gain = wiener.max(floor);
            gain_power_sum += gain * gain;
            self.spectra[0][bin] *= gain;
            self.spectra[1][bin] *= gain;
        }
        self.reduction_db = -10.0 * (gain_power_sum / self.bins() as f64).log10();
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_signal::*;
    use super::*;

    fn settings(amount_db: f64, mode: NoiseMode) -> NoiseSettings {
        NoiseSettings { on: true, amount_db, mode }
    }

    /// Sung phrases: 1 s of a 1 kHz tone (−20 dBFS peak), 0.6 s pause, over steady white noise at
    /// −50 dBFS RMS. (A tone that never stops is stationary, so minimum statistics would call it noise.)
    const PHRASE: f64 = 1.0;
    const PERIOD: f64 = 1.6;

    /// Output over the last full period: (tone part, pause part), skipping 100 ms after each change.
    fn phrases_in_noise(reducer: &mut NoiseReducer, settings: Option<&NoiseSettings>, periods: usize) -> (Vec<f64>, Vec<f64>) {
        let mut noise = Noise::default();
        let noise_amplitude = 10f64.powf(-50.0 / 20.0) * 3f64.sqrt();
        let period = (PERIOD * RATE) as usize;
        let latency = reducer.size;
        let (mut tone, mut pause) = (Vec::new(), Vec::new());
        for n in 0..period * periods + latency {
            let phase = n % period;
            let singing = (phase as f64) < PHRASE * RATE;
            let x = if singing { sine(1_000.0, 0.1, n) } else { 0.0 } + noise_amplitude * noise.next();
            let ([y, _], _) = reducer.process([x, x], settings);
            // Output sample n belongs to input n − latency.
            let Some(source) = n.checked_sub(latency) else { continue };
            if source < period * (periods - 1) {
                continue;
            }
            let at = (source % period) as f64 / RATE;
            let settle = 0.1;
            if at > settle && at < PHRASE {
                tone.push(y);
            } else if at > PHRASE + settle {
                pause.push(y);
            }
        }
        (tone, pause)
    }

    #[test]
    fn frame_size_is_about_21_ms() {
        assert_eq!(frame_size(44_100.0), 1024);
        assert_eq!(frame_size(48_000.0), 1024);
        assert_eq!(frame_size(96_000.0), 2048);
    }

    #[test]
    fn reduction_lowers_steady_noise_and_keeps_the_tone() {
        let amount = 12.0;
        let (tone_before, pause_before) = phrases_in_noise(&mut NoiseReducer::new(RATE), None, 4);
        let (tone_after, pause_after) = phrases_in_noise(&mut NoiseReducer::new(RATE), Some(&settings(amount, NoiseMode::Adaptive)), 4);
        let lowered = rms_db(&pause_before) - rms_db(&pause_after);
        let tone_change = tone_db(&tone_after, 1_000.0) - tone_db(&tone_before, 1_000.0);
        println!("noise reduction (adaptive): floor lowered {lowered:.1} dB at Amount {amount} dB, tone changed {tone_change:+.2} dB");
        assert!(lowered > amount - 3.0 && lowered < amount + 1.0, "floor lowered {lowered:.1} dB");
        assert!(tone_change.abs() < 1.0, "tone changed {tone_change:.2} dB");
    }

    #[test]
    fn learned_profile_works_like_the_adaptive_one() {
        let mut reducer = NoiseReducer::new(RATE);
        let mut noise = Noise::default();
        reducer.set_learning(true);
        for _ in 0..RATE as usize {
            let x = 10f64.powf(-50.0 / 20.0) * 3f64.sqrt() * noise.next();
            reducer.process([x, x], None);
        }
        reducer.set_learning(false);
        assert_eq!(reducer.learned_profile().len(), reducer.bins());
        let (tone_before, pause_before) = phrases_in_noise(&mut NoiseReducer::new(RATE), None, 2);
        let (tone_after, pause_after) = phrases_in_noise(&mut reducer, Some(&settings(12.0, NoiseMode::Learned)), 2);
        let lowered = rms_db(&pause_before) - rms_db(&pause_after);
        let tone_change = tone_db(&tone_after, 1_000.0) - tone_db(&tone_before, 1_000.0);
        println!("noise reduction (learned): floor lowered {lowered:.1} dB, tone changed {tone_change:+.2} dB");
        assert!(lowered > 9.0, "floor lowered {lowered:.1} dB");
        assert!(tone_change.abs() < 1.0, "tone changed {tone_change:.2} dB");
    }

    #[test]
    fn minimum_statistics_bias_is_measured() {
        // Steady white noise: the adaptive estimate should equal the true bin power.
        let mut reducer = NoiseReducer::new(RATE);
        let mut noise = Noise::default();
        for _ in 0..(4.0 * RATE) as usize {
            let x = 0.01 * noise.next();
            reducer.process([x, x], None);
        }
        // Uniform noise power 0.01²/3, √Hann window energy N/2, so E|X|² = σ²·N/2.
        let expected = 0.01f64.powi(2) / 3.0 * reducer.size as f64 / 2.0;
        let bins = reducer.bins();
        let mean_estimate = reducer.adaptive_noise[10..bins - 10].iter().sum::<f64>() / (bins - 20) as f64;
        let error_db = 10.0 * (mean_estimate / expected).log10();
        println!("minimum statistics: estimate {error_db:+.2} dB from the true noise power");
        assert!(error_db.abs() < 3.0, "{error_db:.2} dB");
    }
}
