//! Spectral stage (after Match EQ): one STFT shared by three modules that each contribute a per-bin
//! gain in dB, summed before resynthesis.
//!
//! - **Resonance tamer**: how far each bin pokes above its 1/3-octave neighbourhood ("prominence"),
//!   minus a threshold, scaled by depth, smoothed per bin with times that shorten as frequency rises.
//! - **Spectral shaper**: above a low limit, pulls the slow spectrum toward a straight line on a
//!   log-frequency axis (pink noise plus tilt), small boosts and larger cuts.
//! - **Adaptive tonal balance**: the assistant's EQ rule run continuously: slow per-band levels compared
//!   to a genre target, applied through the target's six smooth bands, updated with hysteresis.
//!
//! 2048-point FFT, 75 % overlap, sqrt-Hann analysis and synthesis (perfect reconstruction).
//! Latency is the same whether or not any module is on, so switching modules never shifts timing.

use crate::assistant::targets::{BAND_EDGES_HZ, Genre, band_weights};
use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;

pub const FFT_SIZE: usize = 2048;
const HOP: usize = FFT_SIZE / 4;
const BINS: usize = FFT_SIZE / 2 + 1;
/// sqrt-Hann² at 75 % overlap sums to 2.
const OVERLAP_GAIN: f64 = 2.0;
pub const LATENCY_SAMPLES: usize = FFT_SIZE;
const STEREO: usize = 2;
const SILENT_DB: f64 = -100.0;
/// Total per-bin change from all three modules. Two-octave changes become audible around 3.5–7 dB and
/// mastering moves past ~3 dB usually signal a mix problem (TUNING_RESEARCH.md), so stay near that.
const MAX_CUT_DB: f64 = 6.0;
const MAX_BOOST_DB: f64 = 6.0;
const THIRD_OCTAVE_HALF_WIDTH: f64 = 1.122_462_048_309_373; // 2^(1/6)

/// Evidence supports at most ~6 dB of resonance reduction (TUNING_RESEARCH.md).
const TAMER_MAX_DB: f64 = 6.0;
/// Attack and release at 1 kHz; they scale with sqrt(1 kHz / f) so bass moves more slowly.
const TAMER_TIMES_AT_1K_MS: (f64, f64) = (5.0, 80.0);
const TAMER_TIME_REFERENCE_HZ: f64 = 1_000.0;

const SHAPER_MAX_BOOST_DB: f64 = 4.0;
const SHAPER_MAX_CUT_DB: f64 = 6.0;
const SHAPER_SMOOTHING_MS: f64 = 300.0;
const PINK_DB_PER_OCTAVE: f64 = -3.0;
/// Commercial pop/rock falls ~5.7 dB/oct per FFT bin (Pestana et al. 2013), 2.7 dB/oct below pink.
/// Pulling toward plain pink would brighten every genre by ~3 dB/oct.
pub const POP_ROCK_TILT_DB_PER_OCTAVE: f32 = -2.7;

const ADAPTIVE_MAX_DB: f64 = 6.0;
/// Long-term band levels average over this long.
const ADAPTIVE_AVERAGE_MS: f64 = 3_000.0;
/// Applied gains glide over this long...
const ADAPTIVE_GLIDE_MS: f64 = 1_000.0;
/// ...and only move once the wanted gain differs by more than this (no constant wobble).
const ADAPTIVE_HYSTERESIS_DB: f64 = 0.5;
/// Frames quieter than this (dB, mean bin power) don't update the long-term levels.
const ADAPTIVE_GATE_DB: f64 = -70.0;
const MID_BAND: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ResonanceTamerSettings {
    /// 0–1: how strongly resonances are pulled down.
    pub depth: f32,
    /// How far (dB) a bin must stand above its neighbourhood before it is touched.
    pub selectivity_db: f32,
    pub low_hz: f32,
    pub high_hz: f32,
    /// Speed multiplier: 0.5 = twice as fast, 2 = twice as slow.
    pub speed: f32,
    /// Output only what is being removed.
    pub delta: bool,
}

impl Default for ResonanceTamerSettings {
    fn default() -> Self {
        Self { depth: 0.5, selectivity_db: 6.0, low_hz: 200.0, high_hz: 12_000.0, speed: 1.0, delta: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SpectralShaperSettings {
    /// 0–1.
    pub amount: f32,
    /// dB per octave added to the pink-noise slope (positive = brighter).
    pub tilt_db_per_octave: f32,
    pub low_hz: f32,
}

impl Default for SpectralShaperSettings {
    fn default() -> Self {
        Self { amount: 0.5, tilt_db_per_octave: POP_ROCK_TILT_DB_PER_OCTAVE, low_hz: 300.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AdaptiveBalanceSettings {
    pub genre: Genre,
    /// 0–1 of the full correction.
    pub amount: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SpectralSettings {
    pub resonance_tamer: Option<ResonanceTamerSettings>,
    pub shaper: Option<SpectralShaperSettings>,
    pub adaptive: Option<AdaptiveBalanceSettings>,
}

impl SpectralSettings {
    pub fn is_active(&self) -> bool {
        self.resonance_tamer.is_some() || self.shaper.is_some() || self.adaptive.is_some()
    }
}

pub struct SpectralEngine {
    sample_rate: f32,
    forward: Arc<dyn RealToComplex<f64>>,
    inverse: Arc<dyn ComplexToReal<f64>>,
    window: Vec<f64>,
    input: [Vec<f64>; STEREO],
    output: [Vec<f64>; STEREO],
    filled: usize,
    time_buffer: Vec<f64>,
    spectra: [Vec<Complex<f64>>; STEREO],
    scratch: Vec<Complex<f64>>,
    frequencies: Vec<f64>,
    power_db: Vec<f64>,
    envelope_db: Vec<f64>,
    prefix_power: Vec<f64>,
    tamer_db: Vec<f64>,
    tamer_times: Vec<(f64, f64)>,
    /// Per-bin (attack, release) frame coefficients for `tamer_speed`.
    tamer_coefficients: Vec<(f64, f64)>,
    tamer_speed: f64,
    slow_envelope_db: Vec<f64>,
    shaper_db: Vec<f64>,
    band_levels_db: [f64; 6],
    band_levels_ready: bool,
    adaptive_band_db: [f64; 6],
    adaptive_wanted_db: [f64; 6],
    adaptive_db: Vec<f64>,
    gains: Vec<f64>,
}

impl SpectralEngine {
    pub fn new(sample_rate: f32) -> Self {
        let mut planner = RealFftPlanner::<f64>::new();
        let forward = planner.plan_fft_forward(FFT_SIZE);
        let inverse = planner.plan_fft_inverse(FFT_SIZE);
        let window = (0..FFT_SIZE)
            .map(|n| (0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / FFT_SIZE as f64).cos()).sqrt())
            .collect();
        let frequencies: Vec<f64> = (0..BINS).map(|k| k as f64 * sample_rate as f64 / FFT_SIZE as f64).collect();
        let tamer_times = frequencies
            .iter()
            .map(|&f| {
                let scale = (TAMER_TIME_REFERENCE_HZ / f.max(20.0)).sqrt();
                (TAMER_TIMES_AT_1K_MS.0 * scale, TAMER_TIMES_AT_1K_MS.1 * scale)
            })
            .collect();
        let scratch = forward.make_scratch_vec();
        Self {
            sample_rate,
            spectra: [forward.make_output_vec(), forward.make_output_vec()],
            forward,
            inverse,
            window,
            input: [vec![0.0; FFT_SIZE], vec![0.0; FFT_SIZE]],
            output: [vec![0.0; FFT_SIZE], vec![0.0; FFT_SIZE]],
            filled: 0,
            time_buffer: vec![0.0; FFT_SIZE],
            scratch,
            frequencies,
            power_db: vec![SILENT_DB; BINS],
            envelope_db: vec![SILENT_DB; BINS],
            prefix_power: vec![0.0; BINS + 1],
            tamer_db: vec![0.0; BINS],
            tamer_coefficients: vec![(0.0, 0.0); BINS],
            tamer_speed: f64::NAN,
            tamer_times,
            slow_envelope_db: vec![SILENT_DB; BINS],
            shaper_db: vec![0.0; BINS],
            band_levels_db: [SILENT_DB; 6],
            band_levels_ready: false,
            adaptive_band_db: [0.0; 6],
            adaptive_wanted_db: [0.0; 6],
            adaptive_db: vec![0.0; BINS],
            gains: vec![1.0; BINS],
        }
    }

    pub fn latency_samples(&self) -> usize {
        LATENCY_SAMPLES
    }

    /// Gain each module applies at `frequency_hz` right now, in dB: (tamer, shaper, tonal balance).
    /// Real-time safe; the GUI samples a few dozen frequencies per block.
    pub fn gains_at_db(&self, frequency_hz: f32) -> (f32, f32, f32) {
        let bin_hz = self.sample_rate / FFT_SIZE as f32;
        let k = ((frequency_hz / bin_hz).round() as usize).min(BINS - 1);
        (-self.tamer_db[k] as f32, self.shaper_db[k] as f32, self.adaptive_db[k] as f32)
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], settings: &SpectralSettings) {
        let start = FFT_SIZE - HOP;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            self.input[0][start + self.filled] = *l as f64;
            self.input[1][start + self.filled] = *r as f64;
            *l = self.output[0][self.filled] as f32;
            *r = self.output[1][self.filled] as f32;
            self.filled += 1;
            if self.filled == HOP {
                self.filled = 0;
                self.process_frame(settings);
            }
        }
    }

    fn process_frame(&mut self, settings: &SpectralSettings) {
        let active = settings.is_active();
        for channel in 0..STEREO {
            for (n, sample) in self.time_buffer.iter_mut().enumerate() {
                *sample = self.input[channel][n] * self.window[n];
            }
            if !active {
                // All gains are 0 dB, so resynthesis is the windowed frame itself: overlap-add it in the
                // time domain and skip the inverse FFT (same output to rounding, same latency, and the
                // overlap stays seamless when a module switches on).
                let output = &mut self.output[channel];
                output.copy_within(HOP.., 0);
                output[FFT_SIZE - HOP..].iter_mut().for_each(|sample| *sample = 0.0);
                for ((sample, framed), window) in output.iter_mut().zip(&self.time_buffer).zip(&self.window) {
                    *sample += framed * window / OVERLAP_GAIN;
                }
            }
            // Analysis keeps running while off, so the shaper's slow envelope is warm when it switches on.
            self.forward
                .process_with_scratch(&mut self.time_buffer, &mut self.spectra[channel], &mut self.scratch)
                .expect("planner-sized buffers");
            self.input[channel].copy_within(HOP.., 0);
        }

        self.measure();
        self.update_tamer(settings.resonance_tamer.as_ref());
        self.update_shaper(settings.shaper.as_ref());
        self.update_adaptive(settings.adaptive.as_ref());
        if !active {
            return;
        }
        let delta = settings.resonance_tamer.is_some_and(|tamer| tamer.delta);
        for k in 0..BINS {
            let total_db = (self.shaper_db[k] + self.adaptive_db[k] - self.tamer_db[k]).clamp(-MAX_CUT_DB, MAX_BOOST_DB);
            let gain = 10f64.powf(total_db / 20.0);
            self.gains[k] = if delta { 1.0 - 10f64.powf(-self.tamer_db[k] / 20.0) } else { gain };
        }

        let scale = 1.0 / (FFT_SIZE as f64 * OVERLAP_GAIN);
        for channel in 0..STEREO {
            for (bin, gain) in self.spectra[channel].iter_mut().zip(&self.gains) {
                *bin *= *gain;
            }
            // The inverse transform needs purely real DC and Nyquist bins.
            self.spectra[channel][0].im = 0.0;
            self.spectra[channel][BINS - 1].im = 0.0;
            self.inverse
                .process_with_scratch(&mut self.spectra[channel], &mut self.time_buffer, &mut self.scratch)
                .expect("planner-sized buffers");
            let output = &mut self.output[channel];
            output.copy_within(HOP.., 0);
            output[FFT_SIZE - HOP..].iter_mut().for_each(|sample| *sample = 0.0);
            for (n, sample) in output.iter_mut().enumerate() {
                *sample += self.time_buffer[n] * self.window[n] * scale;
            }
        }
    }

    /// Linked power spectrum (mean of both channels) and its 1/3-octave envelope, both in dB.
    fn measure(&mut self) {
        let norm = 1.0 / (FFT_SIZE as f64).powi(2);
        self.prefix_power[0] = 0.0;
        for k in 0..BINS {
            let power = 0.5 * (self.spectra[0][k].norm_sqr() + self.spectra[1][k].norm_sqr()) * norm;
            self.power_db[k] = 10.0 * power.max(1e-20).log10();
            self.prefix_power[k + 1] = self.prefix_power[k] + power;
        }
        for k in 1..BINS {
            let low = ((k as f64 / THIRD_OCTAVE_HALF_WIDTH).floor() as usize).max(1);
            let high = ((k as f64 * THIRD_OCTAVE_HALF_WIDTH).ceil() as usize).min(BINS - 1);
            let mean = (self.prefix_power[high + 1] - self.prefix_power[low]) / (high - low + 1) as f64;
            self.envelope_db[k] = 10.0 * mean.max(1e-20).log10();
        }
        self.envelope_db[0] = self.envelope_db[1];
    }

    fn frame_coefficient(&self, time_ms: f64) -> f64 {
        (-(HOP as f64) / (time_ms.max(0.1) * 0.001 * self.sample_rate as f64)).exp()
    }

    fn update_tamer(&mut self, settings: Option<&ResonanceTamerSettings>) {
        let Some(settings) = settings else {
            self.tamer_db.iter_mut().for_each(|value| *value = 0.0);
            return;
        };
        let depth = settings.depth.clamp(0.0, 1.0) as f64;
        let speed = settings.speed.clamp(0.1, 10.0) as f64;
        if speed != self.tamer_speed {
            self.tamer_speed = speed;
            for k in 0..BINS {
                let (attack_ms, release_ms) = self.tamer_times[k];
                self.tamer_coefficients[k] = (self.frame_coefficient(attack_ms * speed), self.frame_coefficient(release_ms * speed));
            }
        }
        for k in 0..BINS {
            let frequency = self.frequencies[k];
            let in_range = (settings.low_hz as f64..=settings.high_hz as f64).contains(&frequency);
            let prominence = self.power_db[k] - self.envelope_db[k];
            let audible = self.power_db[k] > SILENT_DB;
            let target = if in_range && audible {
                (depth * (prominence - settings.selectivity_db as f64).max(0.0)).min(TAMER_MAX_DB)
            } else {
                0.0
            };
            let (attack, release) = self.tamer_coefficients[k];
            let coefficient = if target > self.tamer_db[k] { attack } else { release };
            self.tamer_db[k] = target + (self.tamer_db[k] - target) * coefficient;
        }
    }

    fn update_shaper(&mut self, settings: Option<&SpectralShaperSettings>) {
        let smoothing = self.frame_coefficient(SHAPER_SMOOTHING_MS);
        for k in 0..BINS {
            let level = self.envelope_db[k];
            let slow = &mut self.slow_envelope_db[k];
            *slow = if *slow <= SILENT_DB { level } else { level + (*slow - level) * smoothing };
        }
        let Some(settings) = settings else {
            self.shaper_db.iter_mut().for_each(|value| *value = 0.0);
            return;
        };
        let slope = PINK_DB_PER_OCTAVE + settings.tilt_db_per_octave as f64;
        let nyquist_guard = 0.45 * self.sample_rate as f64;
        let range = |f: f64| f >= settings.low_hz as f64 && f <= nyquist_guard;
        // Line offset so the target passes through the spectrum's octave-weighted mean.
        let (mut weighted, mut total_weight) = (0.0, 0.0);
        for k in 1..BINS {
            let f = self.frequencies[k];
            if range(f) {
                let weight = 1.0 / f;
                weighted += weight * (self.slow_envelope_db[k] - slope * (f / 1_000.0).log2());
                total_weight += weight;
            }
        }
        if total_weight == 0.0 {
            return;
        }
        let offset = weighted / total_weight;
        let amount = settings.amount.clamp(0.0, 1.0) as f64;
        for k in 0..BINS {
            let f = self.frequencies[k];
            self.shaper_db[k] = if range(f) && self.slow_envelope_db[k] > SILENT_DB {
                let target = offset + slope * (f / 1_000.0).log2();
                amount * (target - self.slow_envelope_db[k]).clamp(-SHAPER_MAX_CUT_DB, SHAPER_MAX_BOOST_DB)
            } else {
                0.0
            };
        }
    }

    fn update_adaptive(&mut self, settings: Option<&AdaptiveBalanceSettings>) {
        let Some(settings) = settings else {
            self.adaptive_db.iter_mut().for_each(|value| *value = 0.0);
            self.adaptive_band_db = [0.0; 6];
            self.adaptive_wanted_db = [0.0; 6];
            return;
        };
        let mean_db = 10.0 * (self.prefix_power[BINS] / BINS as f64).max(1e-20).log10();
        if mean_db > ADAPTIVE_GATE_DB {
            let average = self.frame_coefficient(ADAPTIVE_AVERAGE_MS);
            for (band, &(low, high)) in BAND_EDGES_HZ.iter().enumerate() {
                let level = self.band_level_db(low, high);
                let stored = &mut self.band_levels_db[band];
                *stored = if self.band_levels_ready { level + (*stored - level) * average } else { level };
            }
            self.band_levels_ready = true;
        }
        if !self.band_levels_ready {
            return;
        }
        let target = settings.genre.target();
        let centre = |(low, high): (f64, f64)| (low * high).sqrt();
        let target_mid = target.level_db(centre(BAND_EDGES_HZ[MID_BAND]));
        let measured_mid = self.band_levels_db[MID_BAND];
        let amount = settings.amount.clamp(0.0, 1.0) as f64;
        let glide = self.frame_coefficient(ADAPTIVE_GLIDE_MS);
        for (band, &edges) in BAND_EDGES_HZ.iter().enumerate() {
            let wanted_curve = target.level_db(centre(edges)) - target_mid;
            let measured_curve = self.band_levels_db[band] - measured_mid;
            let wanted = amount * (wanted_curve - measured_curve).clamp(-ADAPTIVE_MAX_DB, ADAPTIVE_MAX_DB);
            if (wanted - self.adaptive_wanted_db[band]).abs() > ADAPTIVE_HYSTERESIS_DB {
                self.adaptive_wanted_db[band] = wanted;
            }
            let goal = self.adaptive_wanted_db[band];
            self.adaptive_band_db[band] = goal + (self.adaptive_band_db[band] - goal) * glide;
        }
        for k in 0..BINS {
            let weights = band_weights(self.frequencies[k].max(1.0));
            self.adaptive_db[k] = weights.iter().zip(&self.adaptive_band_db).map(|(w, g)| w * g).sum();
        }
    }

    /// Mean power density of a band, dB (comparable across bands of different widths).
    fn band_level_db(&self, low_hz: f64, high_hz: f64) -> f64 {
        let bin_hz = self.sample_rate as f64 / FFT_SIZE as f64;
        let low = ((low_hz / bin_hz).ceil() as usize).clamp(1, BINS - 1);
        let high = ((high_hz / bin_hz).floor() as usize).clamp(low, BINS - 1);
        let mean = (self.prefix_power[high + 1] - self.prefix_power[low]) / (high - low + 1) as f64;
        10.0 * mean.max(1e-20).log10()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn noise(seconds: f64, seed: u32) -> Vec<f32> {
        let mut state = seed;
        (0..(seconds * RATE as f64) as usize)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((state >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.5
            })
            .collect()
    }

    fn run(input: &[f32], settings: &SpectralSettings) -> (Vec<f32>, SpectralEngine) {
        let mut engine = SpectralEngine::new(RATE);
        let mut left = input.to_vec();
        let mut right = input.to_vec();
        for (l, r) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
            engine.process(l, r, settings);
        }
        (left, engine)
    }

    #[test]
    fn skipping_resynthesis_while_off_matches_unity_gain_resynthesis() {
        // A shaper at amount 0 runs the full FFT path with 0 dB gains; switching between it and "all
        // off" every few hops must give the same output, transitions included.
        let input = noise(1.0, 3);
        let unity = SpectralSettings { shaper: Some(SpectralShaperSettings { amount: 0.0, ..Default::default() }), ..Default::default() };
        let (reference, _) = run(&input, &unity);
        let mut engine = SpectralEngine::new(RATE);
        let (mut left, mut right) = (input.clone(), input.clone());
        for (block, (l, r)) in left.chunks_mut(HOP).zip(right.chunks_mut(HOP)).enumerate() {
            let settings = if block % 7 < 3 { unity } else { SpectralSettings::default() };
            engine.process(l, r, &settings);
        }
        let worst = left.iter().zip(&reference).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(worst < 1e-6, "{worst:e}");
    }

    #[test]
    fn with_every_module_off_the_output_is_the_input_delayed() {
        let input = noise(0.5, 7);
        let (output, _) = run(&input, &SpectralSettings::default());
        for n in 4 * FFT_SIZE..input.len() {
            assert!((output[n] - input[n - LATENCY_SAMPLES]).abs() < 1e-5, "sample {n}");
        }
    }

    fn tone_amplitude(signal: &[f32], frequency_hz: f64) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (n, sample) in signal.iter().enumerate() {
            let phase = std::f64::consts::TAU * frequency_hz * n as f64 / RATE as f64;
            re += *sample as f64 * phase.cos();
            im += *sample as f64 * phase.sin();
        }
        2.0 * (re * re + im * im).sqrt() / signal.len() as f64
    }

    #[test]
    fn tamer_pulls_down_a_resonance_but_not_the_noise_around_it() {
        let resonance_hz = 46.875 * 64.0; // exactly on a bin: 3 kHz
        let input: Vec<f32> = noise(2.0, 3)
            .iter()
            .enumerate()
            .map(|(n, x)| x * 0.1 + 0.2 * (std::f64::consts::TAU * resonance_hz * n as f64 / RATE as f64).sin() as f32)
            .collect();
        let settings = SpectralSettings {
            resonance_tamer: Some(ResonanceTamerSettings { depth: 1.0, ..Default::default() }),
            ..Default::default()
        };
        let (output, _) = run(&input, &settings);
        let (dry, wet) = (&input[RATE as usize..], &output[RATE as usize + LATENCY_SAMPLES..]);
        let dry = &dry[..wet.len()];
        let tone_change = 20.0 * (tone_amplitude(wet, resonance_hz) / tone_amplitude(dry, resonance_hz)).log10();
        let noise_change = 20.0 * (tone_amplitude(wet, 9_000.0) / tone_amplitude(dry, 9_000.0)).log10();
        assert!(tone_change < -4.0, "resonance changed {tone_change:.2} dB");
        assert!(noise_change.abs() < 1.5, "noise at 9 kHz changed {noise_change:.2} dB");
    }

    fn band_slope_db(signal: &[f32]) -> f64 {
        // Energy above 4 kHz relative to 500 Hz–2 kHz, via a crude two-band FFT measure.
        let mut planner = RealFftPlanner::<f64>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let mut buffer = fft.make_input_vec();
        let mut spectrum = fft.make_output_vec();
        let (mut low, mut high) = (0.0, 0.0);
        for chunk in signal.as_chunks::<FFT_SIZE>().0 {
            for (b, s) in buffer.iter_mut().zip(chunk) {
                *b = *s as f64;
            }
            fft.process(&mut buffer, &mut spectrum).unwrap();
            for (k, bin) in spectrum.iter().enumerate() {
                let f = k as f64 * RATE as f64 / FFT_SIZE as f64;
                if (500.0..2_000.0).contains(&f) {
                    low += bin.norm_sqr() / 1_500.0;
                } else if (4_000.0..16_000.0).contains(&f) {
                    high += bin.norm_sqr() / 12_000.0;
                }
            }
        }
        10.0 * (high / low).log10()
    }

    #[test]
    fn shaper_pulls_white_noise_toward_a_pink_slope() {
        let input = noise(3.0, 11);
        let settings = SpectralSettings { shaper: Some(SpectralShaperSettings { amount: 1.0, ..Default::default() }), ..Default::default() };
        let (output, _) = run(&input, &settings);
        let before = band_slope_db(&input[RATE as usize..]);
        let after = band_slope_db(&output[RATE as usize..]);
        // White noise is flat; the pink target tilts the top down.
        assert!(after < before - 3.0, "before {before:.2} dB, after {after:.2} dB");
    }

    #[test]
    fn adaptive_balance_moves_toward_the_genre_and_holds_still() {
        let input = noise(8.0, 5);
        let settings = SpectralSettings {
            adaptive: Some(AdaptiveBalanceSettings { genre: Genre::Pop, amount: 1.0 }),
            ..Default::default()
        };
        let (output, engine) = run(&input, &settings);
        let before = band_slope_db(&input[6 * RATE as usize..]);
        let after = band_slope_db(&output[6 * RATE as usize..]);
        assert!(after < before - 2.0, "white noise should be tilted down: before {before:.2}, after {after:.2}");
        for frequency in [40.0, 200.0, 1_000.0, 5_000.0, 15_000.0] {
            let (_, _, adaptive) = engine.gains_at_db(frequency);
            assert!(adaptive.abs() <= ADAPTIVE_MAX_DB as f32 + 0.01, "{frequency} Hz: {adaptive} dB");
        }
    }
}
