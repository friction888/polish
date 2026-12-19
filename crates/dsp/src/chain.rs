//! Offline render of Polish's full chain, in the plugin's order:
//! Match EQ → Spectral → EQ → Dynamic EQ → Dynamics → Character → Exciter → Imager → Maximizer → output gain.
//!
//! Used by the assistant to simulate its proposals, and later by the standalone renderer.
//! Settings are static for the whole render (no parameter smoothing).

use crate::character::{CharacterRack, CharacterSettings};
use crate::compressor::{CompressorSettings, MultibandCompressor};
use crate::crossover::{BAND_COUNT, CROSSOVER_COUNT, DEFAULT_CROSSOVERS_HZ};
use crate::dynamic_eq::{self, DynamicBandSettings, DynamicEq};
use crate::equalizer::{self, BandSettings, Equalizer};
use crate::exciter::{Exciter, ExciterSettings};
use crate::imager::{Imager, ImagerSettings};
use crate::match_eq::{ConvolverPair, MatchAmounts, MatchCurves, MatchEq, MatchSource};
use crate::maximizer::{Maximizer, MaximizerSettings};
use crate::spectral::{SpectralEngine, SpectralSettings};

pub type Frame = [f32; 2];
const MATCH_EQ_BLOCK: usize = 1024;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ChainSettings {
    pub match_eq: Option<(MatchCurves, MatchAmounts)>,
    /// Resonance tamer, spectral shaper, adaptive tonal balance; missing in older files.
    #[serde(default)]
    pub spectral: SpectralSettings,
    pub eq: [BandSettings; equalizer::BAND_COUNT],
    pub dynamic_eq: [DynamicBandSettings; dynamic_eq::BAND_COUNT],
    pub crossovers_hz: [f32; CROSSOVER_COUNT],
    pub dynamics: Option<[CompressorSettings; BAND_COUNT]>,
    /// Phase 2 character modules; missing in files saved before they existed.
    #[serde(default)]
    pub character: CharacterSettings,
    pub exciter: Option<ExciterSettings>,
    pub imager: ImagerSettings,
    pub maximizer: MaximizerSettings,
    pub output_gain_db: f32,
}

impl ChainSettings {
    /// Everything neutral: flat EQ, dynamics and exciter off, full width, maximizer at 0 dB drive.
    pub fn neutral() -> Self {
        let flat_bell = BandSettings {
            enabled: true,
            shape: equalizer::BandShape::Bell,
            frequency_hz: 1_000.0,
            gain_db: 0.0,
            q: 1.0,
        };
        Self {
            match_eq: None,
            spectral: SpectralSettings::default(),
            eq: [flat_bell; equalizer::BAND_COUNT],
            dynamic_eq: [DynamicBandSettings {
                enabled: false,
                frequency_hz: 1_000.0,
                q: 1.0,
                threshold_db: 0.0,
                ratio: 2.0,
                attack_ms: 5.0,
                release_ms: 100.0,
                range_db: 0.0,
            }; dynamic_eq::BAND_COUNT],
            crossovers_hz: DEFAULT_CROSSOVERS_HZ,
            dynamics: None,
            character: CharacterSettings::default(),
            exciter: None,
            imager: ImagerSettings {
                widths: [1.0; BAND_COUNT],
                mono_bass_hz: 0.0,
            },
            maximizer: MaximizerSettings::default(),
            output_gain_db: 0.0,
        }
    }
}

/// Match EQ only (it is block-based and needs warm-up, so it is rendered separately and aligned).
pub fn render_match_eq(input: &[Frame], sample_rate: f32, settings: &ChainSettings) -> Vec<Frame> {
    let Some((curves, amounts)) = &settings.match_eq else {
        return input.to_vec();
    };
    let mut match_eq = MatchEq::new(sample_rate, MATCH_EQ_BLOCK);
    let latency = match_eq.latency_samples();
    // Feed `latency` extra zeros so the aligned output covers the whole input.
    let mut left: Vec<f32> = input.iter().map(|f| f[0]).chain(std::iter::repeat_n(0.0, latency)).collect();
    let mut right: Vec<f32> = input.iter().map(|f| f[1]).chain(std::iter::repeat_n(0.0, latency)).collect();
    match_eq.start_with(MatchSource::Convolvers(Box::new(ConvolverPair::new(curves, *amounts, sample_rate))));
    match_eq.process(&mut left, &mut right, |_| {});
    left.iter().zip(&right).skip(latency).map(|(l, r)| [*l, *r]).collect()
}

/// Spectral stage, aligned (its fixed STFT latency removed); untouched when every module is off.
pub fn render_spectral(input: &[Frame], sample_rate: f32, settings: &ChainSettings) -> Vec<Frame> {
    if !settings.spectral.is_active() {
        return input.to_vec();
    }
    let mut engine = SpectralEngine::new(sample_rate);
    let latency = engine.latency_samples();
    let mut left: Vec<f32> = input.iter().map(|f| f[0]).chain(std::iter::repeat_n(0.0, latency)).collect();
    let mut right: Vec<f32> = input.iter().map(|f| f[1]).chain(std::iter::repeat_n(0.0, latency)).collect();
    engine.process(&mut left, &mut right, &settings.spectral);
    left.iter().zip(&right).skip(latency).map(|(l, r)| [*l, *r]).collect()
}

/// EQ → Dynamic EQ → Dynamics → Character → Exciter → Imager, i.e. everything between Match EQ and the maximizer.
pub fn render_middle(input: &[Frame], sample_rate: f32, settings: &ChainSettings) -> Vec<Frame> {
    let mut equalizer = Equalizer::default();
    for (index, band) in settings.eq.iter().enumerate() {
        equalizer.set_band(index, band, sample_rate);
    }
    let mut dynamic_eq = DynamicEq::new(sample_rate);
    let mut dynamics = MultibandCompressor::new(settings.crossovers_hz, sample_rate);
    let mut character = CharacterRack::new(settings.crossovers_hz, sample_rate);
    let mut exciter = Exciter::new(sample_rate);
    exciter.set_crossovers(settings.crossovers_hz);
    let mut imager = Imager::new(settings.crossovers_hz, sample_rate);

    input
        .iter()
        .map(|&frame| {
            let mut frame = equalizer.process(frame);
            frame = dynamic_eq.process(frame, &settings.dynamic_eq);
            if let Some(bands) = &settings.dynamics {
                frame = dynamics.process(frame, bands);
            }
            frame = character.process(frame, &settings.character);
            if let Some(exciter_settings) = &settings.exciter {
                frame = exciter.process(frame, exciter_settings);
            }
            imager.process(frame, &settings.imager)
        })
        .collect()
}

/// Maximizer and output gain.
pub fn render_maximizer(input: &[Frame], sample_rate: f32, settings: &ChainSettings) -> Vec<Frame> {
    let mut maximizer = Maximizer::new(sample_rate);
    let output_gain = 10f32.powf(settings.output_gain_db / 20.0);
    input
        .iter()
        .map(|&frame| maximizer.process(frame, &settings.maximizer).map(|sample| sample * output_gain))
        .collect()
}

/// Delay `render` adds (Match EQ and Spectral output are already aligned).
pub fn latency_samples(settings: &ChainSettings, sample_rate: f32) -> usize {
    let exciter = if settings.exciter.is_some() { crate::oversampling::LATENCY_SAMPLES } else { 0 };
    exciter + Maximizer::new(sample_rate).latency_samples()
}

/// `render` with the latency removed: output sample n lines up with input sample n, and the tail
/// that the delay would cut off is flushed. Used for offline renders to files.
pub fn render_aligned(input: &[Frame], sample_rate: f32, settings: &ChainSettings) -> Vec<Frame> {
    let latency = latency_samples(settings, sample_rate);
    let mut padded = input.to_vec();
    padded.resize(input.len() + latency, [0.0; 2]);
    render(&padded, sample_rate, settings).split_off(latency)
}

pub fn render(input: &[Frame], sample_rate: f32, settings: &ChainSettings) -> Vec<Frame> {
    let matched = render_match_eq(input, sample_rate, settings);
    let shaped = render_spectral(&matched, sample_rate, settings);
    let middle = render_middle(&shaped, sample_rate, settings);
    render_maximizer(&middle, sample_rate, settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_chain_only_delays_quiet_audio() {
        let rate = 48_000.0;
        let input: Vec<Frame> = (0..9_600).map(|n| [0.1 * (n as f32 * 0.03).sin(), 0.05 * (n as f32 * 0.07).cos()]).collect();
        let output = render(&input, rate, &ChainSettings::neutral());
        let delay = Maximizer::new(rate).latency_samples();
        for n in delay + 200..input.len() {
            for channel in 0..2 {
                assert!((output[n][channel] - input[n - delay][channel]).abs() < 1e-5, "frame {n}");
            }
        }
    }

    #[test]
    fn aligned_render_lines_up_and_repeats_bit_for_bit() {
        let rate = 48_000.0;
        let input: Vec<Frame> = (0..9_600).map(|n| [0.1 * (n as f32 * 0.03).sin(), 0.05 * (n as f32 * 0.07).cos()]).collect();
        let neutral = render_aligned(&input, rate, &ChainSettings::neutral());
        assert_eq!(neutral.len(), input.len());
        for (n, (out, inp)) in neutral.iter().zip(&input).enumerate().skip(200) {
            assert!((out[0] - inp[0]).abs() < 1e-5 && (out[1] - inp[1]).abs() < 1e-5, "frame {n}");
        }

        let mut busy = ChainSettings::neutral();
        busy.maximizer.drive_db = 12.0;
        busy.exciter = Some(crate::exciter::ExciterSettings {
            curve: crate::exciter::Curve::Tube,
            drives_db: [6.0; BAND_COUNT],
            mixes: [0.5; BAND_COUNT],
        });
        let first = render_aligned(&input, rate, &busy);
        let second = render_aligned(&input, rate, &busy);
        assert!(first.iter().zip(&second).all(|(a, b)| a[0].to_bits() == b[0].to_bits() && a[1].to_bits() == b[1].to_bits()));
    }
}
