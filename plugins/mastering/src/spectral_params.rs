//! Parameters for the spectral stage: Resonance tamer, Spectral shaper, Adaptive tonal balance.

use crate::assistant_params::GenreParam;
use nice_plug::prelude::*;
use polish_dsp::assistant::targets::Genre;
use polish_dsp::spectral::{POP_ROCK_TILT_DB_PER_OCTAVE, AdaptiveBalanceSettings, ResonanceTamerSettings, SpectralSettings, SpectralShaperSettings};

/// Adaptive balance has no "Auto" analysis of its own; it falls back to Pop.
const FALLBACK_GENRE: Genre = Genre::Pop;

fn percent(name: &str, default: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: 0.0, max: 100.0 }).with_step_size(1.0).with_unit(" %")
}

fn hertz(name: &str, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Skewed { min, max, factor: FloatRange::skew_factor(-2.0) })
        .with_step_size(1.0)
        .with_unit(" Hz")
}

#[derive(Params)]
pub struct ResonanceTamerParams {
    #[id = "res_on"]
    pub enabled: BoolParam,
    #[id = "res_depth"]
    pub depth: FloatParam,
    #[id = "res_select"]
    pub selectivity: FloatParam,
    #[id = "res_low"]
    pub low: FloatParam,
    #[id = "res_high"]
    pub high: FloatParam,
    #[id = "res_speed"]
    pub speed: FloatParam,
    #[id = "res_delta"]
    pub delta: BoolParam,
}

impl Default for ResonanceTamerParams {
    fn default() -> Self {
        Self {
            enabled: BoolParam::new("Resonance Tamer On", false),
            depth: percent("Resonance Tamer Depth", 50.0),
            selectivity: FloatParam::new("Resonance Tamer Selectivity", 6.0, FloatRange::Linear { min: 2.0, max: 15.0 })
                .with_step_size(0.1)
                .with_unit(" dB"),
            low: hertz("Resonance Tamer Low", 200.0, 20.0, 2_000.0),
            high: hertz("Resonance Tamer High", 12_000.0, 1_000.0, 20_000.0),
            speed: FloatParam::new("Resonance Tamer Speed", 1.0, FloatRange::Skewed { min: 0.25, max: 4.0, factor: FloatRange::skew_factor(-1.0) })
                .with_step_size(0.01)
                .with_unit(" x"),
            delta: BoolParam::new("Resonance Tamer Delta", false),
        }
    }
}

#[derive(Params)]
pub struct SpectralShaperParams {
    #[id = "shp_on"]
    pub enabled: BoolParam,
    #[id = "shp_amount"]
    pub amount: FloatParam,
    #[id = "shp_tilt"]
    pub tilt: FloatParam,
    #[id = "shp_low"]
    pub low: FloatParam,
}

impl Default for SpectralShaperParams {
    fn default() -> Self {
        Self {
            enabled: BoolParam::new("Spectral Shaper On", false),
            amount: percent("Spectral Shaper Amount", 50.0),
            tilt: FloatParam::new(
                "Spectral Shaper Tilt",
                POP_ROCK_TILT_DB_PER_OCTAVE,
                FloatRange::Linear { min: -5.0, max: 1.0 },
            )
                .with_step_size(0.1)
                .with_unit(" dB/oct"),
            low: hertz("Spectral Shaper Low", 300.0, 100.0, 2_000.0),
        }
    }
}

#[derive(Params)]
pub struct AdaptiveBalanceParams {
    #[id = "adp_on"]
    pub enabled: BoolParam,
    #[id = "adp_genre"]
    pub genre: EnumParam<GenreParam>,
    #[id = "adp_amount"]
    pub amount: FloatParam,
}

impl Default for AdaptiveBalanceParams {
    fn default() -> Self {
        Self {
            enabled: BoolParam::new("Tonal Balance On", false),
            genre: EnumParam::new("Tonal Balance Genre", GenreParam::Pop),
            amount: percent("Tonal Balance Amount", 50.0),
        }
    }
}

#[derive(Params, Default)]
pub struct SpectralParams {
    #[nested(group = "Resonance Tamer")]
    pub resonance_tamer: ResonanceTamerParams,
    #[nested(group = "Spectral Shaper")]
    pub shaper: SpectralShaperParams,
    #[nested(group = "Tonal Balance")]
    pub adaptive: AdaptiveBalanceParams,
}

impl SpectralParams {
    pub fn settings(&self) -> SpectralSettings {
        let tamer = &self.resonance_tamer;
        let shaper = &self.shaper;
        let adaptive = &self.adaptive;
        SpectralSettings {
            resonance_tamer: tamer.enabled.value().then(|| ResonanceTamerSettings {
                depth: tamer.depth.value() / 100.0,
                selectivity_db: tamer.selectivity.value(),
                low_hz: tamer.low.value(),
                high_hz: tamer.high.value(),
                speed: tamer.speed.value(),
                delta: tamer.delta.value(),
            }),
            shaper: shaper.enabled.value().then(|| SpectralShaperSettings {
                amount: shaper.amount.value() / 100.0,
                tilt_db_per_octave: shaper.tilt.value(),
                low_hz: shaper.low.value(),
            }),
            adaptive: adaptive.enabled.value().then(|| AdaptiveBalanceSettings {
                genre: adaptive.genre.value().genre().unwrap_or(FALLBACK_GENRE),
                amount: adaptive.amount.value() / 100.0,
            }),
        }
    }
}
