use nice_plug::prelude::*;
use polish_dsp::match_eq::{MatchAmounts, MatchCurves};
use std::sync::{Arc, RwLock};

/// Amounts are rounded to this step before kernels are rebuilt, so slider drags don't rebuild
/// on every pixel.
const AMOUNT_STEP: f64 = 0.005;

fn amount_param(name: &str, default_percent: f32) -> FloatParam {
    FloatParam::new(name, default_percent, FloatRange::Linear { min: 0.0, max: 100.0 })
        .with_step_size(1.0)
        .with_unit(" %")
}

#[derive(Params)]
pub struct MatchEqParams {
    #[id = "mat_on"]
    pub enabled: BoolParam,
    /// How much of the Mid (tonal balance) correction to apply.
    #[id = "mat_tone"]
    pub tone: FloatParam,
    /// How much of the Side (stereo spectrum) correction to apply.
    #[id = "mat_width"]
    pub width: FloatParam,
    /// How much of the level difference to apply. Off by default: the maximizer sets loudness.
    #[id = "mat_level"]
    pub level: FloatParam,

    /// Names of the reference-library entries this project matches against.
    #[persist = "match-references"]
    pub references: Arc<RwLock<Vec<String>>>,
    /// The last learned match, saved with the project so it works without re-learning.
    #[persist = "match-curves"]
    pub curves: Arc<RwLock<Option<MatchCurves>>>,
}

impl Default for MatchEqParams {
    fn default() -> Self {
        Self {
            enabled: BoolParam::new("Match EQ On", true),
            tone: amount_param("Match EQ Tone", 100.0),
            width: amount_param("Match EQ Width", 100.0),
            level: amount_param("Match EQ Level", 0.0),
            references: Arc::new(RwLock::new(Vec::new())),
            curves: Arc::new(RwLock::new(None)),
        }
    }
}

impl MatchEqParams {
    pub fn amounts(&self) -> MatchAmounts {
        let amount = |param: &FloatParam| ((param.value() as f64 / 100.0) / AMOUNT_STEP).round() * AMOUNT_STEP;
        MatchAmounts {
            tone: amount(&self.tone),
            width: amount(&self.width),
            level: amount(&self.level),
        }
    }
}
