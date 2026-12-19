//! Low-end focus: punch or smooth only the low end, below a cutoff.
//!
//! The low part is split off with an LR4 crossover and processed with the same differential envelope
//! as Impact; the high part passes untouched (at neutral settings the module is a flat allpass).
//! Positive contrast = punchier kick and bass attacks, negative = smoother, more even low end.

use crate::units::db_to_gain;
use super::{DifferentialEnvelope, Lr4Split, STEREO, one_pole, transient_gain_db};

/// Low-band gain changes kept within the 2–3 dB mastering range (TUNING_RESEARCH.md).
const MAX_GAIN_DB: f64 = 3.0;
const FAST_MS: (f64, f64) = (2.0, 60.0);
const SLOW_MS: (f64, f64) = (40.0, 60.0);

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LowEndFocusSettings {
    pub cutoff_hz: f32,
    /// −1 smooth … +1 punchy.
    pub contrast: f32,
    /// Static level of the low end, dB.
    pub gain_db: f32,
}

impl Default for LowEndFocusSettings {
    fn default() -> Self {
        Self { cutoff_hz: 150.0, contrast: 0.0, gain_db: 0.0 }
    }
}

pub struct LowEndFocus {
    split: Lr4Split,
    envelope: DifferentialEnvelope,
    fast: (f64, f64),
    slow: (f64, f64),
}

impl LowEndFocus {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            split: Lr4Split::new(sample_rate),
            envelope: DifferentialEnvelope::new(),
            fast: (one_pole(FAST_MS.0, sample_rate), one_pole(FAST_MS.1, sample_rate)),
            slow: (one_pole(SLOW_MS.0, sample_rate), one_pole(SLOW_MS.1, sample_rate)),
        }
    }

    pub fn process(&mut self, frame: [f32; STEREO], settings: &LowEndFocusSettings) -> [f32; STEREO] {
        let x = frame.map(f64::from);
        let (low, high) = self.split.split(x, settings.cutoff_hz);
        let rise_db = self.envelope.next(low[0].abs().max(low[1].abs()), self.fast, self.slow);
        let dynamic_db = transient_gain_db(settings.contrast as f64, rise_db, MAX_GAIN_DB);
        let gain = db_to_gain(dynamic_db + settings.gain_db as f64);
        [0, 1].map(|c| (high[c] + low[c] * gain) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    /// A 60 Hz "kick": sine bursts with a sharp start and exponential decay.
    fn kicks() -> Vec<[f32; 2]> {
        (0..RATE as usize)
            .map(|n| {
                let position = n % 12_000;
                let t = position as f64 / RATE as f64;
                let value = (0.5 * (-t / 0.08).exp() * (std::f64::consts::TAU * 60.0 * t).sin()) as f32;
                [value, value]
            })
            .collect()
    }

    fn crest_db(frames: &[[f32; 2]]) -> f64 {
        let peak = frames.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max) as f64;
        let rms = (frames.iter().map(|f| (f[0] as f64).powi(2)).sum::<f64>() / frames.len() as f64).sqrt();
        20.0 * (peak / rms).log10()
    }

    fn render(contrast: f32) -> f64 {
        let mut focus = LowEndFocus::new(RATE);
        let settings = LowEndFocusSettings { contrast, ..Default::default() };
        let out: Vec<_> = kicks().iter().map(|f| focus.process(*f, &settings)).collect();
        crest_db(&out[12_000..])
    }

    #[test]
    fn punchy_raises_and_smooth_lowers_low_end_crest() {
        let neutral = render(0.0);
        assert!(render(1.0) > neutral + 0.5, "neutral {neutral:.2} punchy {:.2}", render(1.0));
        assert!(render(-1.0) < neutral - 0.5, "neutral {neutral:.2} smooth {:.2}", render(-1.0));
    }

    #[test]
    fn neutral_settings_keep_every_frequency_at_its_level() {
        for frequency in [40.0, 150.0, 1_000.0] {
            let mut focus = LowEndFocus::new(RATE);
            let input = crate::character::test_signals::sine(frequency, 0.3, 0.5, RATE);
            let out: Vec<_> = input.iter().map(|f| focus.process(*f, &LowEndFocusSettings::default())).collect();
            let change = crate::character::test_signals::rms_db(&out[12_000..]) - crate::character::test_signals::rms_db(&input[12_000..]);
            assert!(change.abs() < 0.05, "{frequency} Hz: {change:.3} dB");
        }
    }
}
