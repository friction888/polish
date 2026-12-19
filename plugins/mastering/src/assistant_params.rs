use nice_plug::prelude::*;
use polish_dsp::assistant::features::Features;
use polish_dsp::assistant::targets::{Genre, LoudnessTarget};
use polish_dsp::assistant::{LoudnessChoice, ModuleMask, Proposal};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, RwLock};

pub const MACRO_MAX_PERCENT: f32 = 150.0;
pub const LOUDNESS_MACRO_RANGE_LU: f32 = 6.0;

#[derive(Enum, PartialEq, Clone, Copy, Debug)]
pub enum AssistantMode {
    #[name = "Apply"]
    SetThenTweak,
    #[name = "Suggest"]
    SuggestOnly,
}

#[derive(Enum, PartialEq, Clone, Copy, Debug)]
pub enum AssistantTarget {
    Genre,
    #[name = "Reference (Match EQ)"]
    Reference,
}

#[derive(Enum, PartialEq, Clone, Copy, Debug)]
pub enum LoudnessParam {
    #[name = "Streaming -14 LUFS"]
    Streaming,
    #[name = "Loud / Club -8 LUFS"]
    Loud,
    #[name = "Match reference"]
    MatchReference,
}

impl From<LoudnessParam> for LoudnessChoice {
    fn from(loudness: LoudnessParam) -> Self {
        match loudness {
            LoudnessParam::Streaming => LoudnessChoice::Fixed(LoudnessTarget::Streaming),
            LoudnessParam::Loud => LoudnessChoice::Fixed(LoudnessTarget::Loud),
            LoudnessParam::MatchReference => LoudnessChoice::MatchReference,
        }
    }
}

#[derive(Enum, PartialEq, Clone, Copy, Debug)]
pub enum GenreParam {
    #[name = "Auto (suggested)"]
    Auto,
    Pop,
    #[name = "Electronic / EDM"]
    Electronic,
    #[name = "Hip-hop / Trap"]
    HipHop,
    Rock,
    Metal,
    Grunge,
    #[name = "Alternative rock / pop"]
    AlternativeRock,
    #[name = "Indie rock"]
    IndieRock,
    #[name = "Indie pop"]
    IndiePop,
    #[name = "Folk rock"]
    FolkRock,
    Country,
    Acoustic,
    Jazz,
    #[name = "Singer-songwriter"]
    SingerSongwriter,
}

impl GenreParam {
    /// Variants after `Auto` follow `ALL_GENRES` order.
    pub fn from_genre(genre: Genre) -> Self {
        let position = polish_dsp::assistant::targets::ALL_GENRES.iter().position(|g| *g == genre).unwrap_or(0);
        Self::from_index(position + 1)
    }

    pub fn genre(self) -> Option<Genre> {
        Some(match self {
            Self::Auto => return None,
            Self::Pop => Genre::Pop,
            Self::Electronic => Genre::Electronic,
            Self::HipHop => Genre::HipHop,
            Self::Rock => Genre::Rock,
            Self::Metal => Genre::Metal,
            Self::Grunge => Genre::Grunge,
            Self::AlternativeRock => Genre::AlternativeRock,
            Self::IndieRock => Genre::IndieRock,
            Self::IndiePop => Genre::IndiePop,
            Self::FolkRock => Genre::FolkRock,
            Self::Country => Genre::Country,
            Self::Acoustic => Genre::Acoustic,
            Self::Jazz => Genre::Jazz,
            Self::SingerSongwriter => Genre::SingerSongwriter,
        })
    }
}

/// Which modules the assistant may change; saved with the project.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoredMask {
    pub eq: bool,
    pub dynamics: bool,
    pub exciter: bool,
    pub imager: bool,
    pub maximizer: bool,
}

impl Default for StoredMask {
    fn default() -> Self {
        let mask = ModuleMask::default();
        Self {
            eq: mask.eq,
            dynamics: mask.dynamics,
            exciter: mask.exciter,
            imager: mask.imager,
            maximizer: mask.maximizer,
        }
    }
}

impl From<StoredMask> for ModuleMask {
    fn from(mask: StoredMask) -> Self {
        Self {
            eq: mask.eq,
            dynamics: mask.dynamics,
            exciter: mask.exciter,
            imager: mask.imager,
            maximizer: mask.maximizer,
        }
    }
}

/// The last analysis: what was measured and what the assistant proposed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssistantResult {
    pub features: Features,
    pub proposal: Proposal,
    /// Mask in force when the analysis ran; applying never touches masked-out modules.
    pub mask: StoredMask,
    pub used_reference: bool,
}

fn percent_param(name: &str, default: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: 0.0, max })
        .with_step_size(1.0)
        .with_unit(" %")
}

#[derive(Params)]
pub struct AssistantParams {
    #[id = "ast_mode"]
    pub mode: EnumParam<AssistantMode>,
    #[id = "ast_target"]
    pub target: EnumParam<AssistantTarget>,
    #[id = "ast_genre"]
    pub genre: EnumParam<GenreParam>,
    #[id = "ast_loudness"]
    pub loudness: EnumParam<LoudnessParam>,

    /// Macros scale the assistant's own changes, so 100% (0 LU) always restores what it proposed.
    #[id = "ast_m_loud"]
    pub loudness_macro: FloatParam,
    #[id = "ast_m_tone"]
    pub tone_macro: FloatParam,
    #[id = "ast_m_width"]
    pub width_macro: FloatParam,
    #[id = "ast_m_punch"]
    pub punch_macro: FloatParam,

    #[persist = "assistant-mask"]
    pub mask: Arc<RwLock<StoredMask>>,
    #[persist = "assistant-result"]
    pub result: Arc<RwLock<Option<AssistantResult>>>,
}

impl Default for AssistantParams {
    fn default() -> Self {
        Self {
            mode: EnumParam::new("Assistant Mode", AssistantMode::SetThenTweak),
            target: EnumParam::new("Assistant Target", AssistantTarget::Genre),
            genre: EnumParam::new("Assistant Genre", GenreParam::Auto),
            loudness: EnumParam::new("Assistant Loudness", LoudnessParam::Streaming),
            loudness_macro: FloatParam::new(
                "Macro Loudness",
                0.0,
                FloatRange::Linear {
                    min: -LOUDNESS_MACRO_RANGE_LU,
                    max: LOUDNESS_MACRO_RANGE_LU,
                },
            )
            .with_step_size(0.1)
            .with_unit(" LU"),
            tone_macro: percent_param("Macro Tone", 100.0, MACRO_MAX_PERCENT),
            width_macro: percent_param("Macro Width", 100.0, MACRO_MAX_PERCENT),
            punch_macro: percent_param("Macro Punch", 100.0, MACRO_MAX_PERCENT),
            mask: Arc::new(RwLock::new(StoredMask::default())),
            result: Arc::new(RwLock::new(None)),
        }
    }
}

/// Macro positions as fractions (1.0 = as proposed) plus the loudness offset in LU.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Macros {
    pub loudness_lu: f32,
    pub tone: f32,
    pub width: f32,
    pub punch: f32,
}

impl Macros {
    /// Applies settings exactly as stored.
    pub const NEUTRAL: Self = Self {
        loudness_lu: 0.0,
        tone: 1.0,
        width: 1.0,
        punch: 1.0,
    };
}

impl StoredMask {
    pub const ALL: Self = Self {
        eq: true,
        dynamics: true,
        exciter: true,
        imager: true,
        maximizer: true,
    };
}

impl AssistantParams {
    pub fn macros(&self) -> Macros {
        Macros {
            loudness_lu: self.loudness_macro.value(),
            tone: self.tone_macro.value() / 100.0,
            width: self.width_macro.value() / 100.0,
            punch: self.punch_macro.value() / 100.0,
        }
    }
}
