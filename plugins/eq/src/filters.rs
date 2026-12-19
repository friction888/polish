//! Band designs: RBJ Audio EQ Cookbook biquads plus Butterworth cascades for the cut slopes.
//! The sections are the family's `polish_dsp::biquad`.

use nice_plug::prelude::Enum;
pub use polish_dsp::biquad::{BiquadState, Coefficients};
use num_complex::Complex64;
use std::f64::consts::PI;

/// 96 dB/oct is a 16th-order Butterworth: eight second-order sections.
pub const MAX_SECTIONS: usize = 8;
/// A tilt is a gentle high shelf; Q 0.5 gives a slope with no overshoot.
const TILT_Q: f64 = 0.5;
const DECIBELS_PER_ORDER: u32 = 6;

#[derive(Enum, PartialEq, Eq, Clone, Copy, Debug)]
pub enum BandType {
    Bell,
    #[name = "Low Shelf"]
    LowShelf,
    #[name = "High Shelf"]
    HighShelf,
    #[name = "Low Cut"]
    LowCut,
    #[name = "High Cut"]
    HighCut,
    Notch,
    #[name = "Band Pass"]
    BandPass,
    Tilt,
}

impl BandType {
    pub fn has_gain(self) -> bool {
        matches!(self, Self::Bell | Self::LowShelf | Self::HighShelf | Self::Tilt)
    }

    pub fn has_slope(self) -> bool {
        matches!(self, Self::LowCut | Self::HighCut)
    }
}

#[derive(Enum, PartialEq, Eq, Clone, Copy, Debug)]
pub enum Slope {
    #[name = "6 dB/oct"]
    Six,
    #[name = "12 dB/oct"]
    Twelve,
    #[name = "18 dB/oct"]
    Eighteen,
    #[name = "24 dB/oct"]
    TwentyFour,
    #[name = "36 dB/oct"]
    ThirtySix,
    #[name = "48 dB/oct"]
    FortyEight,
    #[name = "72 dB/oct"]
    SeventyTwo,
    #[name = "96 dB/oct"]
    NinetySix,
}

impl Slope {
    pub fn decibels_per_octave(self) -> u32 {
        match self {
            Self::Six => 6,
            Self::Twelve => 12,
            Self::Eighteen => 18,
            Self::TwentyFour => 24,
            Self::ThirtySix => 36,
            Self::FortyEight => 48,
            Self::SeventyTwo => 72,
            Self::NinetySix => 96,
        }
    }

    fn butterworth_order(self) -> u32 {
        self.decibels_per_octave() / DECIBELS_PER_ORDER
    }
}

/// Which part of the stereo signal a band changes.
#[derive(Enum, PartialEq, Eq, Clone, Copy, Debug)]
pub enum Placement {
    Stereo,
    Left,
    Right,
    Mid,
    Side,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandDesign {
    pub enabled: bool,
    pub band_type: BandType,
    pub frequency_hz: f32,
    pub gain_db: f32,
    pub q: f32,
    pub slope: Slope,
    pub placement: Placement,
}

impl BandDesign {
    pub fn is_neutral(&self) -> bool {
        !self.enabled || (self.band_type.has_gain() && self.gain_db == 0.0)
    }
}

/// A band as a cascade of up to `MAX_SECTIONS` sections.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandFilter {
    sections: [Coefficients; MAX_SECTIONS],
    count: usize,
}

impl BandFilter {
    pub const IDENTITY: Self = Self { sections: [Coefficients::IDENTITY; MAX_SECTIONS], count: 0 };

    pub fn design(band: &BandDesign, sample_rate: f32) -> Self {
        if band.is_neutral() {
            return Self::IDENTITY;
        }
        match band.band_type {
            BandType::LowCut => butterworth(band, sample_rate, false),
            BandType::HighCut => butterworth(band, sample_rate, true),
            _ => Self::single(single_section(band, sample_rate)),
        }
    }

    fn single(section: Coefficients) -> Self {
        let mut sections = [Coefficients::IDENTITY; MAX_SECTIONS];
        sections[0] = section;
        Self { sections, count: 1 }
    }

    pub fn sections(&self) -> &[Coefficients] {
        &self.sections[..self.count]
    }

    /// Exact linear magnitude of the digital filter at `frequency_hz`.
    pub fn magnitude(&self, frequency_hz: f32, sample_rate: f32) -> f64 {
        let w = 2.0 * PI * frequency_hz as f64 / sample_rate as f64;
        let z1 = Complex64::from_polar(1.0, -w);
        self.sections().iter().map(|section| section.response(z1)).product::<Complex64>().norm()
    }

    pub fn magnitude_db(&self, frequency_hz: f32, sample_rate: f32) -> f32 {
        (20.0 * self.magnitude(frequency_hz, sample_rate).max(1e-12).log10()) as f32
    }
}

fn single_section(band: &BandDesign, sample_rate: f32) -> Coefficients {
    let (frequency, gain, rate) = (band.frequency_hz as f64, band.gain_db as f64, sample_rate as f64);
    let q = band.q as f64;
    match band.band_type {
        BandType::Bell => Coefficients::bell(frequency, q, gain, rate),
        BandType::LowShelf => Coefficients::low_shelf(frequency, q, gain, rate),
        BandType::HighShelf => Coefficients::high_shelf(frequency, q, gain, rate),
        BandType::Tilt => Coefficients::tilt(frequency, TILT_Q, gain, rate),
        BandType::Notch => Coefficients::notch(frequency, q, rate),
        BandType::BandPass => Coefficients::band_pass(frequency, q, rate),
        BandType::LowCut | BandType::HighCut => unreachable!("cuts are Butterworth cascades"),
    }
}

/// Butterworth low-pass (`high_cut`) or high-pass of the slope's order: −3 dB at the corner.
fn butterworth(band: &BandDesign, sample_rate: f32, high_cut: bool) -> BandFilter {
    let (frequency, rate) = (band.frequency_hz as f64, sample_rate as f64);
    let order = band.slope.butterworth_order();
    let mut filter = BandFilter::IDENTITY;
    if order % 2 == 1 {
        filter.sections[filter.count] = Coefficients::first_order(frequency, rate, high_cut);
        filter.count += 1;
    }
    // Pole pair k sits at angle θ from the negative real axis; Q = 1 / (2 cos θ).
    for pair in 0..order / 2 {
        let theta = if order.is_multiple_of(2) {
            (2 * pair + 1) as f64 * PI / (2 * order) as f64
        } else {
            (pair + 1) as f64 * PI / order as f64
        };
        let q = 1.0 / (2.0 * theta.cos());
        filter.sections[filter.count] = if high_cut { Coefficients::low_pass(frequency, q, rate) } else { Coefficients::high_pass(frequency, q, rate) };
        filter.count += 1;
    }
    filter
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const RATE: f32 = 48_000.0;
    const TOLERANCE_DB: f32 = 0.1;

    pub fn band(band_type: BandType, frequency_hz: f32, gain_db: f32, q: f32) -> BandDesign {
        BandDesign {
            enabled: true,
            band_type,
            frequency_hz,
            gain_db,
            q,
            slope: Slope::Twelve,
            placement: Placement::Stereo,
        }
    }

    /// Steady-state gain of a sine through the filter, from output RMS (f64 phase, see LESSONS.md).
    fn measured_gain_db(filter: &BandFilter, frequency_hz: f32) -> f32 {
        let mut state = [BiquadState::default(); MAX_SECTIONS];
        let (settle, measure) = (RATE as usize, RATE as usize);
        let mut power = 0.0;
        for n in 0..settle + measure {
            let mut sample = (2.0 * PI * frequency_hz as f64 * n as f64 / RATE as f64).sin();
            for (section, state) in filter.sections().iter().zip(&mut state) {
                sample = state.process(sample, section);
            }
            if n >= settle {
                power += sample * sample;
            }
        }
        (10.0 * (power / (0.5 * measure as f64)).log10()) as f32
    }

    #[test]
    fn every_type_sounds_like_its_drawn_curve() {
        let designs = [
            band(BandType::Bell, 1_000.0, 6.0, 1.0),
            band(BandType::LowShelf, 150.0, -4.0, 0.7),
            band(BandType::HighShelf, 6_000.0, 3.0, 0.7),
            band(BandType::Notch, 2_000.0, 0.0, 4.0),
            band(BandType::BandPass, 800.0, 0.0, 2.0),
            band(BandType::Tilt, 1_000.0, 6.0, 1.0),
            BandDesign { slope: Slope::FortyEight, ..band(BandType::LowCut, 100.0, 0.0, 1.0) },
            BandDesign { slope: Slope::Eighteen, ..band(BandType::HighCut, 8_000.0, 0.0, 1.0) },
        ];
        for design in &designs {
            let filter = BandFilter::design(design, RATE);
            for probe in [60.0, 300.0, 1_000.0, 2_000.0, 5_000.0, 12_000.0] {
                let drawn = filter.magnitude_db(probe, RATE);
                if drawn < -60.0 {
                    continue; // below the measurement's useful range
                }
                let heard = measured_gain_db(&filter, probe);
                assert!((drawn - heard).abs() <= TOLERANCE_DB, "{design:?} at {probe}: drawn {drawn}, heard {heard}");
            }
        }
    }

    #[test]
    fn bell_peaks_at_its_gain_and_tilt_pivots_at_zero() {
        let bell = BandFilter::design(&band(BandType::Bell, 1_000.0, -5.0, 2.0), RATE);
        assert!((bell.magnitude_db(1_000.0, RATE) + 5.0).abs() < TOLERANCE_DB);
        let tilt = BandFilter::design(&band(BandType::Tilt, 1_000.0, 6.0, 1.0), RATE);
        assert!(tilt.magnitude_db(1_000.0, RATE).abs() < TOLERANCE_DB);
        assert!((tilt.magnitude_db(20.0, RATE) + 3.0).abs() < 0.3);
        assert!((tilt.magnitude_db(20_000.0, RATE) - 3.0).abs() < 0.5);
    }

    #[test]
    fn cuts_are_minus_three_db_at_the_corner_and_fall_at_their_slope() {
        for slope in Slope::variants().iter().enumerate().map(|(index, _)| Slope::from_index(index)) {
            let design = BandDesign { slope, ..band(BandType::LowCut, 1_000.0, 0.0, 1.0) };
            let filter = BandFilter::design(&design, RATE);
            assert!((filter.magnitude_db(1_000.0, RATE) + 3.01).abs() < TOLERANCE_DB, "{slope:?}");
            // Two to three octaves below the corner the asymptotic slope holds within 0.5 dB.
            let fall = (20.0 * (filter.magnitude(250.0, RATE) / filter.magnitude(125.0, RATE)).log10()) as f32;
            let expected = slope.decibels_per_octave() as f32;
            assert!((fall - expected).abs() < 0.5, "{slope:?}: {fall} dB/oct");
        }
    }

    #[test]
    fn notch_removes_its_frequency() {
        let notch = BandFilter::design(&band(BandType::Notch, 3_000.0, 0.0, 8.0), RATE);
        assert!(notch.magnitude_db(3_000.0, RATE) < -60.0);
        assert!(notch.magnitude_db(1_000.0, RATE).abs() < 0.1);
    }
}

