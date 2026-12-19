use crate::dynamics_params::DYNAMICS_BAND_NAMES;
use nice_plug::prelude::*;
use polish_dsp::crossover::BAND_COUNT;
use polish_dsp::exciter::{Curve, ExciterSettings};
use polish_dsp::imager::ImagerSettings;

const MAX_DRIVE_DB: f32 = 24.0;
const MAX_WIDTH_PERCENT: f32 = 200.0;
pub const MAX_MONO_BASS_HZ: f32 = 300.0;

#[derive(Enum, PartialEq, Clone, Copy, Debug)]
pub enum ExciterCurve {
    Tube,
    Tape,
    Soft,
}

impl From<ExciterCurve> for Curve {
    fn from(curve: ExciterCurve) -> Self {
        match curve {
            ExciterCurve::Tube => Curve::Tube,
            ExciterCurve::Tape => Curve::Tape,
            ExciterCurve::Soft => Curve::Soft,
        }
    }
}

fn percent_param(name: String, default: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: 0.0, max })
        .with_step_size(1.0)
        .with_unit(" %")
}

#[derive(Params)]
pub struct ExciterBandParams {
    #[id = "exc_drive"]
    pub drive: FloatParam,
    #[id = "exc_mix"]
    pub mix: FloatParam,
}

#[derive(Params)]
pub struct ExciterParams {
    #[id = "exc_on"]
    pub enabled: BoolParam,
    #[id = "exc_curve"]
    pub curve: EnumParam<ExciterCurve>,
    #[nested(array, group = "Exciter Band")]
    pub bands: [ExciterBandParams; BAND_COUNT],
}

impl Default for ExciterParams {
    fn default() -> Self {
        Self {
            enabled: BoolParam::new("Exciter On", false),
            curve: EnumParam::new("Exciter Curve", ExciterCurve::Tape),
            bands: std::array::from_fn(|index| {
                let name = DYNAMICS_BAND_NAMES[index];
                ExciterBandParams {
                    drive: FloatParam::new(
                        format!("Exciter {name} Drive"),
                        0.0,
                        FloatRange::Linear { min: 0.0, max: MAX_DRIVE_DB },
                    )
                    .with_step_size(0.1)
                    .with_unit(" dB"),
                    mix: percent_param(format!("Exciter {name} Mix"), 0.0, 100.0),
                }
            }),
        }
    }
}

impl ExciterParams {
    pub fn settings(&self) -> ExciterSettings {
        ExciterSettings {
            curve: self.curve.value().into(),
            drives_db: self.bands.each_ref().map(|band| band.drive.value()),
            mixes: self.bands.each_ref().map(|band| band.mix.value() / 100.0),
        }
    }
}

#[derive(Params)]
pub struct ImagerBandParams {
    #[id = "img_width"]
    pub width: FloatParam,
}

#[derive(Params)]
pub struct ImagerParams {
    #[nested(array, group = "Imager Band")]
    pub bands: [ImagerBandParams; BAND_COUNT],
    /// 0 Hz (anything under 20 Hz) means off.
    #[id = "img_mono"]
    pub mono_bass: FloatParam,
}

impl Default for ImagerParams {
    fn default() -> Self {
        Self {
            bands: std::array::from_fn(|index| ImagerBandParams {
                width: percent_param(
                    format!("Imager {} Width", DYNAMICS_BAND_NAMES[index]),
                    100.0,
                    MAX_WIDTH_PERCENT,
                ),
            }),
            mono_bass: FloatParam::new(
                "Imager Mono Bass",
                0.0,
                FloatRange::Linear { min: 0.0, max: MAX_MONO_BASS_HZ },
            )
            .with_step_size(1.0)
            .with_unit(" Hz"),
        }
    }
}

impl ImagerParams {
    pub fn settings(&self) -> ImagerSettings {
        ImagerSettings {
            widths: self.bands.each_ref().map(|band| band.width.value() / 100.0),
            mono_bass_hz: self.mono_bass.value(),
        }
    }
}
