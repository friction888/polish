//! The audio chain: look-ahead delay → gate → transient shaper → compressor → output.
//! Numbers and sources: RESEARCH.md. Every block is stereo-linked (one gain for both channels).

pub mod compressor;
pub mod gate;
pub mod shaper;

pub use compressor::{Compressor, CompressorSettings, Style};
pub use gate::{Gate, GateSettings};
pub use shaper::{Shaper, ShaperSettings};

use polish_dsp::units::{gain_to_db, one_pole};
use polish_dsp::filters::FractionalDelay;
use polish_dsp::units::db_to_gain;

pub type Frame = [f64; 2];

/// The gate's key reads the signal this much before the audio reaches it, so it opens before a hit.
pub const LOOKAHEAD_SECONDS: f64 = 0.002;
pub const SILENCE_DB: f64 = -150.0;

/// Constant plugin latency at a sample rate (96 samples at 48 kHz).
pub fn latency_samples(rate: f64) -> usize {
    (LOOKAHEAD_SECONDS * rate).round() as usize
}

/// One-pole coefficient: a step gets ~63 % of the way in `ms`.
pub(crate) fn coefficient(ms: f64, rate: f64) -> f64 {
    one_pole(ms.max(0.001), rate)
}

pub(crate) fn amplitude_db(amplitude: f64) -> f64 {
    gain_to_db(amplitude.abs()).max(SILENCE_DB)
}

pub(crate) fn peak(frame: Frame) -> f64 {
    frame[0].abs().max(frame[1].abs())
}

pub(crate) fn scale(frame: Frame, gain: f64) -> Frame {
    [frame[0] * gain, frame[1] * gain]
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub gate: GateSettings,
    pub shaper: ShaperSettings,
    pub compressor: CompressorSettings,
    pub output_db: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self { gate: GateSettings::default(), shaper: ShaperSettings::default(), compressor: CompressorSettings::default(), output_db: 0.0 }
    }
}

/// What the blocks did during one frame, for the meters.
#[derive(Clone, Copy, Debug, Default)]
pub struct Readings {
    /// Positive dB each block turned the signal down (the shaper's is signed: + boosts).
    pub gate_db: f64,
    pub gate_open: bool,
    pub shaper_db: f64,
    pub compressor_db: f64,
}

pub struct Engine {
    latency: usize,
    delays: [FractionalDelay; 2],
    gate: Gate,
    shaper: Shaper,
    compressor: Compressor,
}

impl Engine {
    pub fn new(rate: f64) -> Self {
        let latency = latency_samples(rate);
        Self {
            latency,
            delays: [FractionalDelay::new(latency + 1), FractionalDelay::new(latency + 1)],
            gate: Gate::new(rate),
            shaper: Shaper::new(rate),
            compressor: Compressor::new(rate),
        }
    }

    pub fn latency(&self) -> usize {
        self.latency
    }

    /// `sidechain` is the external input, if the host sends one. It isn't delayed: as a key it opens the
    /// gate early, like the internal key; as a compressor detector it leads by the look-ahead (2 ms).
    pub fn process(&mut self, input: Frame, sidechain: Option<Frame>, settings: &Settings) -> (Frame, Readings) {
        let delayed: Frame = std::array::from_fn(|channel| {
            self.delays[channel].push(input[channel]);
            self.delays[channel].at(self.latency)
        });
        let mut readings = Readings::default();
        let mut frame = delayed;
        let gate_key = if settings.gate.external { sidechain.unwrap_or(input) } else { input };
        let (gated, reduction, open) = self.gate.process(frame, gate_key, &settings.gate);
        if settings.gate.enabled {
            (frame, readings.gate_db, readings.gate_open) = (gated, reduction, open);
        }
        if settings.shaper.enabled {
            (frame, readings.shaper_db) = self.shaper.process(frame, &settings.shaper);
        }
        if settings.compressor.enabled {
            let key = if settings.compressor.external { sidechain } else { None };
            (frame, readings.compressor_db) = self.compressor.process(frame, key, &settings.compressor);
        }
        (scale(frame, db_to_gain(settings.output_db)), readings)
    }
}

#[cfg(test)]
pub(crate) mod test_signals {
    use super::Frame;
    pub use polish_dsp::test_signals::{RATE, rms_db, sine};

    pub fn peak_db(frames: &[Frame]) -> f64 {
        20.0 * frames.iter().map(|f| f[0].abs()).fold(1e-15, f64::max).log10()
    }

    /// Noise hits every `period` samples: an instant rise, exponential decay over `decay` samples,
    /// silence for the last tenth of the period. A drum-like test signal.
    pub fn hits(count: usize, period: usize, decay: f64, amplitude: f64) -> Vec<Frame> {
        let mut seed = 1u32;
        (0..count * period)
            .map(|n| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 8) as f64 / (1u32 << 24) as f64 * 2.0 - 1.0;
                let position = n % period;
                let envelope = if position < period * 9 / 10 { (-(position as f64) / decay).exp() } else { 0.0 };
                let x = amplitude * noise * envelope;
                [x, x]
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::test_signals::RATE;
    use super::*;

    /// An impulse leaves exactly `latency_samples` later, at every common rate, with all blocks on.
    #[test]
    fn impulse_arrives_at_the_reported_latency() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            let mut settings = Settings::default();
            settings.gate.enabled = true;
            settings.gate.threshold_db = -60.0;
            settings.shaper.enabled = true;
            settings.compressor.auto_makeup = false;
            let mut engine = Engine::new(rate);
            let output: Vec<f64> = (0..1_000).map(|n| engine.process([if n == 0 { 0.5 } else { 0.0 }; 2], None, &settings).0[0]).collect();
            let loudest = output.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap().0;
            assert_eq!(loudest, latency_samples(rate), "at {rate} Hz");
            assert_eq!(engine.latency(), latency_samples(rate));
        }
        assert_eq!(latency_samples(RATE), 96);
    }
}
