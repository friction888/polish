//! Which Phase 2 modules a song actually needs, and how much.
//!
//! Every module gets an importance and a plain-language reason. Only `Needed` and `Helpful` are applied;
//! `Optional` modules are colour choices the assistant never switches on by itself. Thresholds follow
//! TUNING_RESEARCH.md (caps, JNDs) where the research has numbers; the rest are marked as guesses.

use super::features::Features;
use super::targets::GenreTarget;
use crate::character::{BassControlSettings, CharacterSettings, ImpactSettings, LowEndFocusSettings};
use crate::spectral::{ResonanceTamerSettings, SpectralSettings};

/// Ordinary songs read 1.6–5.9 dB here (41 corpus songs, median 3.5, ~P90 4.9), because notes leave
/// peaks too; only clearly unusual peaks are flagged. ponytail: recheck on commercial references.
const RESONANCE_HELPFUL_DB: f64 = 5.0;
const RESONANCE_NEEDED_DB: f64 = 7.0;
const TAMER_DEPTH: f32 = 0.5;
/// Low-band crest outside the genre's range by more than this is worth correcting.
const LOW_CREST_HELPFUL_DB: f64 = 1.0;
const LOW_CREST_NEEDED_DB: f64 = 3.0;
const LOW_END_MAX_CONTRAST: f64 = 0.6;
/// Sub (30–60 Hz) louder than the genre expects, relative to the low band (60–150 Hz).
const SUB_HEAVY_DB: f64 = 3.0;
/// About −18 dB under the sub band (TUNING_RESEARCH.md); measures ~2 % on the multitone.
const BASS_HARMONICS_AMOUNT: f32 = 0.12;
/// A mix this compressed has lost punch the Impact module can partly restore (corpus median 11–14 dB).
const SQUASHED_CREST_DB: f64 = 9.0;
const IMPACT_AMOUNT: f32 = 0.3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum Importance {
    Needed,
    Helpful,
    Optional,
    NotNeeded,
}

impl Importance {
    pub fn label(self) -> &'static str {
        match self {
            Self::Needed => "Needed",
            Self::Helpful => "Helpful",
            Self::Optional => "Optional",
            Self::NotNeeded => "Not needed",
        }
    }

    /// The assistant switches a module on only for these.
    pub fn applies(self) -> bool {
        matches!(self, Self::Needed | Self::Helpful)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Suggestion {
    pub module: String,
    pub importance: Importance,
    pub reason: String,
}

/// What the assistant may touch: tone modules follow the EQ switch, punch modules the Dynamics switch.
#[derive(Clone, Copy, Debug)]
pub struct SuggestionMask {
    pub tone: bool,
    pub dynamics: bool,
}

pub fn suggest(
    features: &Features,
    target: &GenreTarget,
    mask: SuggestionMask,
    spectral: &mut SpectralSettings,
    character: &mut CharacterSettings,
) -> Vec<Suggestion> {
    let mut suggestions = vec![
        resonance_tamer(features, mask, spectral),
        low_end_focus(features, target, mask, character),
        bass_harmonics(features, target, mask, character),
        impact(features, mask, character),
        Suggestion {
            module: "Spectral shaper / Tonal balance".to_owned(),
            importance: Importance::NotNeeded,
            reason: "The EQ already moves the tone toward the target".to_owned(),
        },
        Suggestion {
            module: "Tape / Vintage".to_owned(),
            importance: Importance::Optional,
            reason: "Colour, not a fix: switch them on by taste".to_owned(),
        },
    ];
    suggestions.sort_by_key(|suggestion| suggestion.importance);
    suggestions
}

fn importance(excess: f64, helpful: f64, needed: f64) -> Importance {
    if excess >= needed {
        Importance::Needed
    } else if excess >= helpful {
        Importance::Helpful
    } else {
        Importance::NotNeeded
    }
}

/// A module the user didn't allow is still listed, but only as an option.
fn gated(importance: Importance, allowed: bool) -> Importance {
    if allowed { importance } else { Importance::Optional }
}

fn resonance_tamer(features: &Features, mask: SuggestionMask, spectral: &mut SpectralSettings) -> Suggestion {
    let level = importance(features.resonance_db, RESONANCE_HELPFUL_DB, RESONANCE_NEEDED_DB);
    let level = if level == Importance::NotNeeded { level } else { gated(level, mask.tone) };
    if level.applies() {
        spectral.resonance_tamer = Some(ResonanceTamerSettings { depth: TAMER_DEPTH, ..Default::default() });
    }
    Suggestion {
        module: "Resonance tamer".to_owned(),
        importance: level,
        reason: format!("Strongest lasting peak 1–10 kHz stands {:.1} dB above its surroundings", features.resonance_db),
    }
}

fn low_end_focus(features: &Features, target: &GenreTarget, mask: SuggestionMask, character: &mut CharacterSettings) -> Suggestion {
    let (low, high) = target.low_crest_db;
    let crest = features.low_crest_db;
    // Positive: too flat, wants punch. Negative: too spiky, wants smoothing.
    let off = if crest < low { low - crest } else if crest > high { -(crest - high) } else { 0.0 };
    let level = importance(off.abs(), LOW_CREST_HELPFUL_DB, LOW_CREST_NEEDED_DB);
    let level = if level == Importance::NotNeeded { level } else { gated(level, mask.dynamics) };
    if level.applies() {
        let contrast = (off / LOW_CREST_NEEDED_DB * LOW_END_MAX_CONTRAST).clamp(-LOW_END_MAX_CONTRAST, LOW_END_MAX_CONTRAST);
        character.low_end_focus = Some(LowEndFocusSettings { contrast: contrast as f32, ..Default::default() });
    }
    let direction = if off > 0.0 { "flatter" } else { "spikier" };
    Suggestion {
        module: "Low-end focus".to_owned(),
        importance: level,
        reason: if off == 0.0 {
            format!("Bass dynamics ({crest:.1} dB crest) are within {}'s range", target.name)
        } else {
            format!("Bass is {direction} than {} usually is ({crest:.1} dB crest, range {low:.0}–{high:.0})", target.name)
        },
    }
}

fn bass_harmonics(features: &Features, target: &GenreTarget, mask: SuggestionMask, character: &mut CharacterSettings) -> Suggestion {
    let mut wanted: Vec<f64> = super::features::grid_frequencies().iter().map(|&f| target.level_db(f)).collect();
    super::features::normalize_tone(&mut wanted);
    let sub_over_low = |tone: &[f64]| band_mean(tone, 30.0, 60.0) - band_mean(tone, 60.0, 150.0);
    let excess = sub_over_low(&features.tone_db) - sub_over_low(&wanted);
    let level = if excess >= SUB_HEAVY_DB { gated(Importance::Helpful, mask.tone) } else { Importance::NotNeeded };
    if level.applies() {
        character.bass_control = Some(BassControlSettings { harmonics: BASS_HARMONICS_AMOUNT, ..Default::default() });
    }
    Suggestion {
        module: "Bass control (harmonics)".to_owned(),
        importance: level,
        reason: if level == Importance::NotNeeded {
            "Bass sits high enough to be heard on small speakers".to_owned()
        } else {
            format!("Bass energy is {excess:.1} dB deeper than usual; harmonics keep it audible on phones and laptops")
        },
    }
}

fn impact(features: &Features, mask: SuggestionMask, character: &mut CharacterSettings) -> Suggestion {
    let squashed = features.crest_db < SQUASHED_CREST_DB;
    let level = if squashed { gated(Importance::Helpful, mask.dynamics) } else { Importance::NotNeeded };
    if level.applies() {
        character.impact = Some(ImpactSettings { amounts: [0.0, IMPACT_AMOUNT, IMPACT_AMOUNT, IMPACT_AMOUNT] });
    }
    Suggestion {
        module: "Impact".to_owned(),
        importance: level,
        reason: if squashed {
            format!("The mix is already compressed ({:.1} dB crest); a little transient lift restores punch", features.crest_db)
        } else {
            format!("Hits are already punchy ({:.1} dB crest)", features.crest_db)
        },
    }
}

/// Mean of a tone curve (on the feature grid) between two frequencies, dB.
fn band_mean(tone_db: &[f64], low_hz: f64, high_hz: f64) -> f64 {
    let frequencies = super::features::grid_frequencies();
    let values: Vec<f64> = frequencies
        .iter()
        .zip(tone_db)
        .filter(|(f, _)| (low_hz..high_hz).contains(*f))
        .map(|(_, level)| *level)
        .collect();
    values.iter().sum::<f64>() / values.len().max(1) as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::targets::Genre;

    fn features(resonance_db: f64, low_crest_db: f64, crest_db: f64) -> Features {
        let target = Genre::Pop.target();
        let mut tone_db: Vec<f64> = super::super::features::grid_frequencies().iter().map(|&f| target.level_db(f)).collect();
        super::super::features::normalize_tone(&mut tone_db);
        Features {
            tone_db,
            integrated_lufs: -16.0,
            true_peak_dbtp: -3.0,
            crest_db,
            low_crest_db,
            side_to_mid_db: -10.0,
            suggested_genre: Genre::Pop,
            resonance_db,
        }
    }

    fn run(features: &Features, mask: SuggestionMask) -> (Vec<Suggestion>, SpectralSettings, CharacterSettings) {
        let (mut spectral, mut character) = (SpectralSettings::default(), CharacterSettings::default());
        let list = suggest(features, &Genre::Pop.target(), mask, &mut spectral, &mut character);
        (list, spectral, character)
    }

    const ALL: SuggestionMask = SuggestionMask { tone: true, dynamics: true };

    #[test]
    fn a_song_on_target_gets_no_new_modules() {
        let (low, _) = Genre::Pop.target().low_crest_db;
        let (list, spectral, character) = run(&features(1.0, low + 0.5, 12.0), ALL);
        assert!(!spectral.is_active());
        assert_eq!(character, CharacterSettings::default());
        assert!(list.iter().all(|s| !s.importance.applies()), "{list:?}");
    }

    #[test]
    fn a_strong_resonance_is_needed_and_applied_first() {
        let (low, _) = Genre::Pop.target().low_crest_db;
        let (list, spectral, _) = run(&features(8.0, low + 0.5, 12.0), ALL);
        assert_eq!(list[0].module, "Resonance tamer");
        assert_eq!(list[0].importance, Importance::Needed);
        assert!(spectral.resonance_tamer.is_some());
    }

    #[test]
    fn switched_off_modules_are_only_offered() {
        let (list, spectral, _) = run(&features(8.0, 12.0, 12.0), SuggestionMask { tone: false, dynamics: true });
        let tamer = list.iter().find(|s| s.module == "Resonance tamer").unwrap();
        assert_eq!(tamer.importance, Importance::Optional);
        assert!(spectral.resonance_tamer.is_none());
    }

    #[test]
    fn flat_bass_gets_punch_and_squashed_mix_gets_impact() {
        let (low, _) = Genre::Pop.target().low_crest_db;
        let (_, _, character) = run(&features(1.0, low - 4.0, 7.0), ALL);
        assert!(character.low_end_focus.unwrap().contrast > 0.0);
        assert!(character.impact.is_some());
    }
}
