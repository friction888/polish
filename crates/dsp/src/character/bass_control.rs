//! Bass control: low shelf, "tighten" (compress the low end so it sits still), and psychoacoustic
//! bass (harmonics that make the bass audible on small speakers).
//!
//! Harmonics: band-pass around the source frequency, normalise by its envelope, feed Chebyshev
//! polynomials T2 and T3 (exactly 2f and 3f for a unit-amplitude sine; no higher harmonics, which
//! degrade quality), restore the envelope, then band-pass the result above the source band.
//! The frequency-shifting approach to this effect is patented (US9794688B2) and is not used.

use crate::units::db_to_gain;
use super::{Lr4Split, STEREO, StereoBiquad, level_db, one_pole};
use crate::compressor::static_gain_reduction_db;
use crate::biquad::{BiquadState, Coefficients};
use crate::equalizer::BandShape;

const SHELF_Q: f32 = 0.7;
const SOURCE_Q: f32 = 0.9;
const HARMONIC_LOW_RATIO: f32 = 1.6;
const HARMONIC_HIGH_HZ: f32 = 400.0;
const HARMONIC_ENVELOPE_MS: (f64, f64) = (5.0, 50.0);
/// Mix of 2nd and 3rd harmonic.
const SECOND_HARMONIC: f64 = 0.6;
const THIRD_HARMONIC: f64 = 0.4;
/// Tighten: threshold (dBFS) and the ratio at full amount.
const TIGHTEN_THRESHOLD_DB: f32 = -24.0;
const TIGHTEN_MAX_RATIO: f32 = 4.0;
const TIGHTEN_KNEE_DB: f32 = 6.0;
const TIGHTEN_MS: (f64, f64) = (10.0, 120.0);

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BassControlSettings {
    /// Corner of the shelf and of the "tighten" band.
    pub frequency_hz: f32,
    pub shelf_db: f32,
    /// 0–1.
    pub tighten: f32,
    /// 0–1 level of added harmonics.
    pub harmonics: f32,
    /// Centre of the bass the harmonics are generated from.
    pub harmonics_source_hz: f32,
}

impl Default for BassControlSettings {
    fn default() -> Self {
        Self { frequency_hz: 100.0, shelf_db: 0.0, tighten: 0.0, harmonics: 0.0, harmonics_source_hz: 60.0 }
    }
}

pub struct BassControl {
    shelf: StereoBiquad,
    tighten_band: Lr4Split,
    tighten_reduction_db: f64,
    tighten_times: (f64, f64),
    source: Coefficients,
    source_hz: f32,
    source_state: [BiquadState; STEREO],
    sample_rate: f32,
    harmonic_high_pass: [StereoBiquad; 2],
    harmonic_low_pass: StereoBiquad,
    envelope: [f64; STEREO],
    envelope_times: (f64, f64),
}

impl BassControl {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            shelf: StereoBiquad::new(sample_rate),
            tighten_band: Lr4Split::new(sample_rate),
            tighten_reduction_db: 0.0,
            tighten_times: (one_pole(TIGHTEN_MS.0, sample_rate), one_pole(TIGHTEN_MS.1, sample_rate)),
            source: Coefficients::band_pass(60.0, SOURCE_Q as f64, sample_rate as f64),
            source_hz: 60.0,
            source_state: [BiquadState::default(); STEREO],
            sample_rate,
            harmonic_high_pass: [StereoBiquad::new(sample_rate), StereoBiquad::new(sample_rate)],
            harmonic_low_pass: StereoBiquad::new(sample_rate),
            envelope: [0.0; STEREO],
            envelope_times: (one_pole(HARMONIC_ENVELOPE_MS.0, sample_rate), one_pole(HARMONIC_ENVELOPE_MS.1, sample_rate)),
        }
    }

    pub fn process(&mut self, frame: [f32; STEREO], settings: &BassControlSettings) -> [f32; STEREO] {
        let x = frame.map(f64::from);
        self.shelf.set(BandShape::LowShelf, settings.frequency_hz, settings.shelf_db, SHELF_Q);
        let mut out = self.shelf.process(x);
        if settings.tighten > 0.0 {
            out = self.tighten(out, settings);
        }
        if settings.harmonics > 0.0 {
            let harmonics = self.harmonics(x, settings.harmonics_source_hz);
            for channel in 0..STEREO {
                out[channel] += harmonics[channel] * settings.harmonics as f64;
            }
        }
        out.map(|sample| sample as f32)
    }

    fn tighten(&mut self, x: [f64; STEREO], settings: &BassControlSettings) -> [f64; STEREO] {
        let (low, high) = self.tighten_band.split(x, settings.frequency_hz);
        let level = level_db(low[0].abs().max(low[1].abs())) as f32;
        let ratio = 1.0 + (TIGHTEN_MAX_RATIO - 1.0) * settings.tighten.clamp(0.0, 1.0);
        let target = static_gain_reduction_db(level, TIGHTEN_THRESHOLD_DB, ratio, TIGHTEN_KNEE_DB) as f64;
        let coefficient = if target > self.tighten_reduction_db { self.tighten_times.0 } else { self.tighten_times.1 };
        self.tighten_reduction_db = target + (self.tighten_reduction_db - target) * coefficient;
        let gain = db_to_gain(-self.tighten_reduction_db);
        [0, 1].map(|c| high[c] + low[c] * gain)
    }

    fn harmonics(&mut self, x: [f64; STEREO], source_hz: f32) -> [f64; STEREO] {
        if source_hz != self.source_hz {
            self.source_hz = source_hz;
            self.source = Coefficients::band_pass(source_hz as f64, SOURCE_Q as f64, self.sample_rate as f64);
        }
        let source = [0, 1].map(|c| self.source_state[c].process(x[c], &self.source));
        let mut generated = [0.0; STEREO];
        for channel in 0..STEREO {
            let level = source[channel].abs();
            let envelope = &mut self.envelope[channel];
            let coefficient = if level > *envelope { self.envelope_times.0 } else { self.envelope_times.1 };
            *envelope = level + (*envelope - level) * coefficient;
            if *envelope < 1e-9 {
                continue;
            }
            let normalised = (source[channel] / *envelope).clamp(-1.0, 1.0);
            let t2 = 2.0 * normalised * normalised - 1.0;
            let t3 = 4.0 * normalised.powi(3) - 3.0 * normalised;
            generated[channel] = (SECOND_HARMONIC * t2 + THIRD_HARMONIC * t3) * *envelope;
        }
        let low_edge = source_hz * HARMONIC_LOW_RATIO;
        let mut shaped = generated;
        for high_pass in &mut self.harmonic_high_pass {
            high_pass.set(BandShape::LowCut, low_edge, 0.0, 0.0);
            shaped = high_pass.process(shaped);
        }
        self.harmonic_low_pass.set(BandShape::HighCut, HARMONIC_HIGH_HZ, 0.0, 0.0);
        self.harmonic_low_pass.process(shaped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::character::test_signals::{sine, tone_amplitude};

    const RATE: f32 = 48_000.0;

    #[test]
    fn harmonics_appear_above_the_source_and_nothing_below() {
        let settings = BassControlSettings { harmonics: 1.0, harmonics_source_hz: 60.0, ..Default::default() };
        let mut bass = BassControl::new(RATE);
        let out: Vec<_> = sine(60.0, 0.3, 1.0, RATE).iter().map(|f| bass.process(*f, &settings)).collect();
        let tail = &out[24_000..];
        let fundamental = tone_amplitude(tail, 60.0, RATE);
        assert!(tone_amplitude(tail, 120.0, RATE) > 0.02 * fundamental, "2nd harmonic missing");
        assert!(tone_amplitude(tail, 180.0, RATE) > 0.01 * fundamental, "3rd harmonic missing");
        assert!(tone_amplitude(tail, 30.0, RATE) < 0.001 * fundamental, "energy below the source");
    }

    #[test]
    fn default_settings_are_transparent() {
        let mut bass = BassControl::new(RATE);
        for frame in sine(60.0, 0.3, 0.2, RATE) {
            assert_eq!(bass.process(frame, &BassControlSettings::default()), frame);
        }
    }

    #[test]
    fn tighten_reduces_loud_bass_only() {
        let settings = BassControlSettings { tighten: 1.0, ..Default::default() };
        let mut bass = BassControl::new(RATE);
        let loud: Vec<_> = sine(50.0, 0.5, 1.0, RATE).iter().map(|f| bass.process(*f, &settings)).collect();
        assert!(tone_amplitude(&loud[24_000..], 50.0, RATE) < 0.4);
        let mut bass = BassControl::new(RATE);
        let mids: Vec<_> = sine(2_000.0, 0.5, 1.0, RATE).iter().map(|f| bass.process(*f, &settings)).collect();
        assert!((tone_amplitude(&mids[24_000..], 2_000.0, RATE) - 0.5).abs() < 0.01);
    }
}
