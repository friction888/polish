use nice_plug::prelude::*;
use polish_dsp::equalizer::{BAND_COUNT, BandSettings, BandShape};

/// Coefficients are redesigned at most this often while a parameter glides.
pub const COEFFICIENT_UPDATE_INTERVAL: u32 = 32;
pub const GAIN_RANGE_DB: f32 = 18.0;
const SMOOTHING_MS: f32 = 30.0;

/// Starting layout: shelves at the ends, bells spread across the spectrum, all at 0 dB.
const DEFAULT_BANDS: [(EqShape, f32, f32); BAND_COUNT] = [
    (EqShape::LowShelf, 80.0, 0.7),
    (EqShape::Bell, 200.0, 1.0),
    (EqShape::Bell, 500.0, 1.0),
    (EqShape::Bell, 1_000.0, 1.0),
    (EqShape::Bell, 2_500.0, 1.0),
    (EqShape::Bell, 5_000.0, 1.0),
    (EqShape::Bell, 8_000.0, 1.0),
    (EqShape::HighShelf, 12_000.0, 0.7),
];

#[derive(Enum, PartialEq, Clone, Copy, Debug)]
pub enum EqShape {
    #[name = "Low Cut"]
    LowCut,
    #[name = "Low Shelf"]
    LowShelf,
    Bell,
    #[name = "High Shelf"]
    HighShelf,
    #[name = "High Cut"]
    HighCut,
}

impl From<EqShape> for BandShape {
    fn from(shape: EqShape) -> Self {
        match shape {
            EqShape::LowCut => BandShape::LowCut,
            EqShape::LowShelf => BandShape::LowShelf,
            EqShape::Bell => BandShape::Bell,
            EqShape::HighShelf => BandShape::HighShelf,
            EqShape::HighCut => BandShape::HighCut,
        }
    }
}

#[derive(Params)]
pub struct BandParams {
    #[id = "on"]
    pub enabled: BoolParam,
    #[id = "shape"]
    pub shape: EnumParam<EqShape>,
    #[id = "freq"]
    pub frequency: FloatParam,
    #[id = "gain"]
    pub gain: FloatParam,
    #[id = "q"]
    pub q: FloatParam,
}

impl BandParams {
    pub fn new(index: usize) -> Self {
        let (shape, frequency, q) = DEFAULT_BANDS[index];
        let number = index + 1;
        Self {
            enabled: BoolParam::new(format!("EQ {number} On"), true),
            shape: EnumParam::new(format!("EQ {number} Shape"), shape),
            frequency: FloatParam::new(
                format!("EQ {number} Frequency"),
                frequency,
                FloatRange::Skewed {
                    min: 20.0,
                    max: 20_000.0,
                    factor: FloatRange::skew_factor(-2.0),
                },
            )
            .with_smoother(SmoothingStyle::Logarithmic(SMOOTHING_MS))
            .with_value_to_string(formatters::v2s_f32_hz_then_khz(1))
            .with_string_to_value(formatters::s2v_f32_hz_then_khz()),
            gain: FloatParam::new(
                format!("EQ {number} Gain"),
                0.0,
                FloatRange::Linear {
                    min: -GAIN_RANGE_DB,
                    max: GAIN_RANGE_DB,
                },
            )
            .with_smoother(SmoothingStyle::Linear(SMOOTHING_MS))
            .with_step_size(0.1)
            .with_unit(" dB"),
            q: FloatParam::new(
                format!("EQ {number} Q"),
                q,
                FloatRange::Skewed {
                    min: 0.1,
                    max: 10.0,
                    factor: FloatRange::skew_factor(-1.0),
                },
            )
            .with_smoother(SmoothingStyle::Logarithmic(SMOOTHING_MS))
            .with_step_size(0.01),
        }
    }

    /// Current target values, for drawing the curve.
    pub fn settings(&self) -> BandSettings {
        BandSettings {
            enabled: self.enabled.value(),
            shape: self.shape.value().into(),
            frequency_hz: self.frequency.value(),
            gain_db: self.gain.value(),
            q: self.q.value(),
        }
    }

    /// Advances the smoothers by one coefficient-update interval, for the audio thread.
    pub fn next_settings(&self) -> BandSettings {
        BandSettings {
            enabled: self.enabled.value(),
            shape: self.shape.value().into(),
            frequency_hz: self.frequency.smoothed.next_step(COEFFICIENT_UPDATE_INTERVAL),
            gain_db: self.gain.smoothed.next_step(COEFFICIENT_UPDATE_INTERVAL),
            q: self.q.smoothed.next_step(COEFFICIENT_UPDATE_INTERVAL),
        }
    }
}
