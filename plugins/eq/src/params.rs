use crate::filters::{BandDesign, BandType, Placement, Slope};
use crate::graphic::{self, GraphicDesigner};
use crate::presets::{BandSpec, clear_band, write_band};
use crate::zero_latency::{BAND_COUNT, BandSettings, Dynamics};
use atomic_float::AtomicF32;
use nice_plug::prelude::*;
use polish_ui::history::Snapshots;
use std::sync::Arc;

/// Coefficients are redesigned at most this often while a parameter glides.
pub const COEFFICIENT_UPDATE_INTERVAL: u32 = 32;
pub const GAIN_RANGE_DB: f32 = 24.0;
pub const DEFAULT_Q: f32 = 1.0;
const SMOOTHING_MS: f32 = 30.0;
const MIN_HZ: f32 = 20.0;
const MAX_HZ: f32 = 20_000.0;
/// Where the bands sit before anyone moves them: log-spaced, all off.
const FIRST_DEFAULT_HZ: f32 = 50.0;
const LAST_DEFAULT_HZ: f32 = 12_000.0;
pub const DEFAULT_THRESHOLD_DB: f32 = -30.0;
pub const DEFAULT_RANGE_DB: f32 = -6.0;
pub const DEFAULT_UI_SCALE: f32 = 1.0;

#[derive(Enum, PartialEq, Eq, Clone, Copy, Debug)]
pub enum ProcessingMode {
    #[name = "Zero latency"]
    ZeroLatency,
    #[name = "Linear phase"]
    LinearPhase,
}

/// Which EQ plays (and is shown): the parametric bands or the 31 graphic sliders.
#[derive(Enum, PartialEq, Eq, Clone, Copy, Debug)]
pub enum EqType {
    Parametric,
    Graphic,
}

#[derive(Params)]
pub struct GraphicBandParams {
    // Not "gain": the nested arrays number both, so it would clash with BandParams' gain_1…gain_8.
    #[id = "ggain"]
    pub gain: FloatParam,
}

impl GraphicBandParams {
    fn new(band: usize) -> Self {
        Self {
            gain: FloatParam::new(
                format!("Graphic {} Hz", graphic::LABELS[band]),
                0.0,
                FloatRange::Linear { min: -graphic::GAIN_RANGE_DB, max: graphic::GAIN_RANGE_DB },
            )
            .with_step_size(0.1)
            .with_unit(" dB"),
        }
    }
}

/// What the assistant does with its cuts once it has listened.
#[derive(Enum, PartialEq, Eq, Clone, Copy, Debug)]
pub enum AssistantMode {
    /// Show the cuts and wait for a click.
    Suggest,
    /// Add the cuts as bands as soon as the analysis finishes (one undo step).
    Apply,
}

#[derive(Params)]
pub struct BandParams {
    #[id = "on"]
    pub enabled: BoolParam,
    #[id = "type"]
    pub band_type: EnumParam<BandType>,
    #[id = "freq"]
    pub frequency: FloatParam,
    #[id = "gain"]
    pub gain: FloatParam,
    #[id = "q"]
    pub q: FloatParam,
    #[id = "slope"]
    pub slope: EnumParam<Slope>,
    #[id = "place"]
    pub placement: EnumParam<Placement>,
    #[id = "dyn"]
    pub dynamic: BoolParam,
    #[id = "thresh"]
    pub threshold: FloatParam,
    #[id = "range"]
    pub range: FloatParam,
}

pub fn default_frequency(index: usize) -> f32 {
    let position = index as f32 / (BAND_COUNT - 1) as f32;
    FIRST_DEFAULT_HZ * (LAST_DEFAULT_HZ / FIRST_DEFAULT_HZ).powf(position)
}

impl BandParams {
    pub fn new(index: usize) -> Self {
        let number = index + 1;
        Self {
            enabled: BoolParam::new(format!("Band {number} On"), false),
            band_type: EnumParam::new(format!("Band {number} Type"), BandType::Bell),
            frequency: FloatParam::new(
                format!("Band {number} Frequency"),
                default_frequency(index),
                FloatRange::Skewed { min: MIN_HZ, max: MAX_HZ, factor: FloatRange::skew_factor(-2.0) },
            )
            .with_smoother(SmoothingStyle::Logarithmic(SMOOTHING_MS))
            .with_value_to_string(formatters::v2s_f32_hz_then_khz(1))
            .with_string_to_value(formatters::s2v_f32_hz_then_khz()),
            gain: FloatParam::new(
                format!("Band {number} Gain"),
                0.0,
                FloatRange::Linear { min: -GAIN_RANGE_DB, max: GAIN_RANGE_DB },
            )
            .with_smoother(SmoothingStyle::Linear(SMOOTHING_MS))
            .with_step_size(0.1)
            .with_unit(" dB"),
            q: FloatParam::new(
                format!("Band {number} Q"),
                DEFAULT_Q,
                FloatRange::Skewed { min: 0.1, max: 30.0, factor: FloatRange::skew_factor(-2.0) },
            )
            .with_smoother(SmoothingStyle::Logarithmic(SMOOTHING_MS))
            .with_step_size(0.01),
            slope: EnumParam::new(format!("Band {number} Slope"), Slope::Twelve),
            placement: EnumParam::new(format!("Band {number} Placement"), Placement::Stereo),
            dynamic: BoolParam::new(format!("Band {number} Dynamic"), false),
            threshold: FloatParam::new(
                format!("Band {number} Threshold"),
                DEFAULT_THRESHOLD_DB,
                FloatRange::Linear { min: -60.0, max: 0.0 },
            )
            .with_step_size(0.1)
            .with_unit(" dB"),
            range: FloatParam::new(
                format!("Band {number} Range"),
                DEFAULT_RANGE_DB,
                FloatRange::Linear { min: -GAIN_RANGE_DB, max: GAIN_RANGE_DB },
            )
            .with_step_size(0.1)
            .with_unit(" dB"),
        }
    }

    fn settings_with(&self, frequency_hz: f32, gain_db: f32, q: f32) -> BandSettings {
        let band_type = self.band_type.value();
        let design = BandDesign {
            enabled: self.enabled.value(),
            band_type,
            frequency_hz,
            gain_db,
            q,
            slope: self.slope.value(),
            placement: self.placement.value(),
        };
        let dynamics = (design.enabled && self.dynamic.value() && band_type.has_gain())
            .then(|| Dynamics { threshold_db: self.threshold.value(), range_db: self.range.value() });
        BandSettings { design, dynamics }
    }

    /// Current target values, for drawing and for building linear-phase kernels.
    pub fn settings(&self) -> BandSettings {
        self.settings_with(self.frequency.value(), self.gain.value(), self.q.value())
    }

    /// Advances the smoothers by one coefficient-update interval, for the audio thread.
    pub fn next_settings(&self) -> BandSettings {
        self.settings_with(
            self.frequency.smoothed.next_step(COEFFICIENT_UPDATE_INTERVAL),
            self.gain.smoothed.next_step(COEFFICIENT_UPDATE_INTERVAL),
            self.q.smoothed.next_step(COEFFICIENT_UPDATE_INTERVAL),
        )
    }
}

#[derive(Params)]
pub struct EqParams {
    #[nested(array, group = "Band")]
    pub bands: [BandParams; BAND_COUNT],

    #[nested(array, group = "Graphic")]
    pub graphic: [GraphicBandParams; graphic::BAND_COUNT],

    #[id = "eq_type"]
    pub eq_type: EnumParam<EqType>,

    #[id = "mode"]
    pub mode: EnumParam<ProcessingMode>,

    #[id = "output_gain"]
    pub output_gain: FloatParam,

    #[id = "assist_mode"]
    pub assistant_mode: EnumParam<AssistantMode>,

    /// A/B/C/D slots, saved with the project.
    #[persist = "snapshots"]
    pub snapshots: Arc<std::sync::RwLock<Snapshots>>,

    /// UI zoom, saved with the project because host scaling is unreliable on Linux.
    #[persist = "ui-scale"]
    pub ui_scale: Arc<AtomicF32>,
}

impl Default for EqParams {
    fn default() -> Self {
        Self {
            bands: std::array::from_fn(BandParams::new),
            graphic: std::array::from_fn(GraphicBandParams::new),
            eq_type: EnumParam::new("EQ Type", EqType::Parametric),
            mode: EnumParam::new("Processing", ProcessingMode::ZeroLatency),
            output_gain: FloatParam::new(
                "Output Gain",
                util::db_to_gain(0.0),
                FloatRange::gain_range(-GAIN_RANGE_DB, GAIN_RANGE_DB),
            )
            .with_smoother(SmoothingStyle::Logarithmic(50.0))
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_gain_to_db(2))
            .with_string_to_value(formatters::s2v_f32_gain_to_db()),
            assistant_mode: EnumParam::new("Assistant", AssistantMode::Suggest),
            snapshots: Arc::default(),
            ui_scale: Arc::new(AtomicF32::new(DEFAULT_UI_SCALE)),
        }
    }
}

impl EqParams {
    pub fn designs(&self) -> [BandDesign; BAND_COUNT] {
        self.bands.each_ref().map(|band| band.settings().design)
    }

    /// Loads a starting point: every band is cleared, then the preset's bands fill the first slots.
    pub fn apply(&self, setter: &ParamSetter, bands: &[BandSpec]) {
        for (index, band) in self.bands.iter().enumerate() {
            clear_band(setter, band, index);
        }
        for (band, spec) in self.bands.iter().zip(bands) {
            write_band(setter, band, spec);
        }
    }

    pub fn graphic_sliders(&self) -> [f32; graphic::BAND_COUNT] {
        self.graphic.each_ref().map(|band| band.gain.value())
    }

    /// The bands of whichever EQ plays, for drawing and for linear-phase kernels.
    pub fn active_designs(&self, designer: &GraphicDesigner) -> Vec<BandDesign> {
        match self.eq_type.value() {
            EqType::Parametric => self.designs().to_vec(),
            EqType::Graphic => designer.designs(&self.graphic_sliders()).to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::built_in;
    use polish_ui::history::capture;
    use polish_ui::testing::{DirectGui, assert_settings_match};

    /// A preset loaded over bands someone has used must give the same state as over fresh ones.
    #[test]
    fn presets_set_every_band_parameter() {
        let setter = ParamSetter::new(&DirectGui);
        let used = BandSpec { band_type: BandType::HighShelf, frequency_hz: 1_234.0, gain_db: 5.0, q: 3.0, slope: Slope::TwentyFour, dynamics: Some((-12.0, 6.0)) };
        for preset in built_in() {
            let fresh = EqParams::default();
            fresh.apply(&setter, &preset.bands);
            let reused = EqParams::default();
            for band in &reused.bands {
                write_band(&setter, band, &used);
                setter.set_parameter(&band.placement, Placement::Side);
            }
            reused.apply(&setter, &preset.bands);
            assert_eq!(capture(&reused), capture(&fresh), "{}", preset.name);
            for (band, spec) in fresh.bands.iter().zip(&preset.bands) {
                let expected = BandDesign {
                    enabled: true,
                    band_type: spec.band_type,
                    frequency_hz: spec.frequency_hz,
                    gain_db: spec.gain_db,
                    q: spec.q,
                    slope: spec.slope,
                    placement: Placement::Stereo,
                };
                assert_settings_match(preset.name, &band.settings().design, &expected);
            }
        }
    }
}
