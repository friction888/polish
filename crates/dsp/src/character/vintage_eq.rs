//! Passive program EQ in the style of the classic tube "boost and cut at once" designs.
//!
//! Low section: a resonant boost shelf and a gentler cut shelf share one frequency setting, so using
//! both gives the famous bump-plus-dip (at 30 Hz: about +4 dB near 70 Hz, −1.5 dB near 200 Hz).
//! High section: a boost bell with bandwidth, and an attenuation shelf at its own frequency.
//! The shelf ratios were fitted numerically to that published behaviour, not taken from a circuit.

use super::{STEREO, StereoBiquad};
use crate::equalizer::BandShape;

pub const LOW_FREQUENCIES_HZ: [f32; 4] = [20.0, 30.0, 60.0, 100.0];
pub const HIGH_BOOST_FREQUENCIES_HZ: [f32; 7] = [3_000.0, 4_000.0, 5_000.0, 8_000.0, 10_000.0, 12_000.0, 16_000.0];
pub const HIGH_ATTEN_FREQUENCIES_HZ: [f32; 3] = [5_000.0, 10_000.0, 20_000.0];
pub const MAX_LOW_BOOST_DB: f32 = 13.5;
pub const MAX_LOW_ATTEN_DB: f32 = 17.5;
pub const MAX_HIGH_BOOST_DB: f32 = 18.0;
pub const MAX_HIGH_ATTEN_DB: f32 = 16.0;

/// Boost shelf corner and Q relative to the frequency setting (gives the overshoot bump and dip).
const LOW_BOOST_CORNER_RATIO: f32 = 3.5;
const LOW_BOOST_Q: f32 = 1.0;
/// Cut shelf corner, Q and depth relative to the attenuation setting.
const LOW_ATTEN_CORNER_RATIO: f32 = 3.0;
const LOW_ATTEN_Q: f32 = 0.7;
const LOW_ATTEN_DEPTH: f32 = 0.7;
const HIGH_ATTEN_Q: f32 = 0.7;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VintageEqSettings {
    pub low_frequency_hz: f32,
    pub low_boost_db: f32,
    pub low_atten_db: f32,
    pub high_boost_frequency_hz: f32,
    pub high_boost_db: f32,
    /// Bell Q of the high boost: low = broad, high = sharp.
    pub high_bandwidth_q: f32,
    pub high_atten_frequency_hz: f32,
    pub high_atten_db: f32,
}

impl Default for VintageEqSettings {
    fn default() -> Self {
        Self {
            low_frequency_hz: 30.0,
            low_boost_db: 0.0,
            low_atten_db: 0.0,
            high_boost_frequency_hz: 10_000.0,
            high_boost_db: 0.0,
            high_bandwidth_q: 0.7,
            high_atten_frequency_hz: 20_000.0,
            high_atten_db: 0.0,
        }
    }
}

pub struct VintageEq {
    filters: [StereoBiquad; 4],
}

impl VintageEq {
    pub fn new(sample_rate: f32) -> Self {
        Self { filters: std::array::from_fn(|_| StereoBiquad::new(sample_rate)) }
    }

    pub fn process(&mut self, frame: [f32; STEREO], settings: &VintageEqSettings) -> [f32; STEREO] {
        let s = settings;
        let [low_boost, low_atten, high_boost, high_atten] = &mut self.filters;
        low_boost.set(BandShape::LowShelf, s.low_frequency_hz * LOW_BOOST_CORNER_RATIO, s.low_boost_db, LOW_BOOST_Q);
        low_atten.set(
            BandShape::LowShelf,
            s.low_frequency_hz * LOW_ATTEN_CORNER_RATIO,
            -s.low_atten_db * LOW_ATTEN_DEPTH,
            LOW_ATTEN_Q,
        );
        high_boost.set(BandShape::Bell, s.high_boost_frequency_hz, s.high_boost_db, s.high_bandwidth_q);
        high_atten.set(BandShape::HighShelf, s.high_atten_frequency_hz, -s.high_atten_db, HIGH_ATTEN_Q);
        let mut samples = frame.map(f64::from);
        for filter in &mut self.filters {
            samples = filter.process(samples);
        }
        samples.map(|sample| sample as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::character::test_signals::{rms_db, sine};

    const RATE: f32 = 48_000.0;

    fn gain_at(frequency_hz: f64, settings: &VintageEqSettings) -> f64 {
        let mut eq = VintageEq::new(RATE);
        let input = sine(frequency_hz, 0.1, 1.0, RATE);
        let output: Vec<_> = input.iter().map(|f| eq.process(*f, settings)).collect();
        let settle = RATE as usize / 2;
        rms_db(&output[settle..]) - rms_db(&input[settle..])
    }

    #[test]
    fn boost_and_cut_together_give_bump_then_dip() {
        let trick = VintageEqSettings { low_boost_db: MAX_LOW_BOOST_DB, low_atten_db: MAX_LOW_ATTEN_DB, ..Default::default() };
        let bump = gain_at(70.0, &trick);
        let dip = gain_at(200.0, &trick);
        assert!(bump > 3.0, "bump {bump:.2} dB");
        assert!(dip < -0.8, "dip {dip:.2} dB");
        assert!(gain_at(1_000.0, &trick).abs() < 0.3);
    }

    #[test]
    fn neutral_settings_change_nothing() {
        assert!(gain_at(100.0, &VintageEqSettings::default()).abs() < 0.01);
        assert!(gain_at(10_000.0, &VintageEqSettings::default()).abs() < 0.01);
    }
}
