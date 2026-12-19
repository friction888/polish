//! Built-in presets: 2–3 per genre, generated from the genre targets.
//!
//! A preset is a complete chain setting. Because a preset can't see the mix, its EQ makes only half
//! of the genre's tonal moves and its maximizer gain is a typical starting point; the assistant is the
//! tool that fits a specific song.

use crate::assistant::targets::{ALL_GENRES, Genre, GenreTarget};
use crate::chain::ChainSettings;
use crate::character::{
    BassControlSettings, CharacterSettings, ImpactSettings, LowEndFocusSettings, TapeSettings, TapeSpeed, VintageCompSettings,
};
use crate::compressor::CompressorSettings;
use crate::crossover::BAND_COUNT;
use crate::equalizer::{BandSettings, BandShape};
use crate::exciter::{Curve, ExciterSettings};
use crate::maximizer::Character;

/// A preset applies this share of its genre's band offsets: half the move, since the mix is unknown.
const EQ_SHARE: f32 = 0.5;
/// Presets nudge tone; small samples per genre make bigger moves untrustworthy.
const EQ_LIMIT_DB: f32 = 3.0;
const SHELF_Q: f32 = 0.7;
const BELL_Q: f32 = 0.9;
const LOW_SHELF_HZ: f32 = 100.0;
const LOW_MID_HZ: f32 = 300.0;
const PRESENCE_HZ: f32 = 3_000.0;
const HIGH_SHELF_HZ: f32 = 10_000.0;
/// Typical mixes arrive around -18 LUFS; these thresholds catch their louder moments.
const CLEAN_THRESHOLDS_DB: [f32; BAND_COUNT] = [-24.0, -22.0, -22.0, -26.0];
const LOUD_THRESHOLD_OFFSET_DB: f32 = -4.0;
const DYNAMICS_LOW_TIMES_MS: (f32, f32) = (15.0, 150.0);
const DYNAMICS_HIGH_TIMES_MS: (f32, f32) = (3.0, 30.0);
const TAPE_DRIVE_DB: f32 = 3.0;
/// About 1–2 dB of opto gain reduction on a typical mix.
const OPTO_PEAK_REDUCTION: f32 = 20.0;
const BASS_HARMONICS: f32 = 0.12;
const LOW_END_CONTRAST: f32 = 0.3;
const LOUD_IMPACT: f32 = 0.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavor {
    /// Streaming loudness, gentle dynamics.
    Clean,
    /// Club/competitive loudness, punchy limiter, a touch of air.
    Loud,
    /// Tape machine plus a light opto compressor, warm limiter.
    RawTape,
    /// Tight, even mono low end, presence held in check, dense limiting.
    Wall,
    /// Sub kept steady by a dynamic EQ, mono below 150 Hz, harmonics so the bass carries on phones.
    EightOhEightFocus,
    /// Loud for club systems with a punchier low end, -2 dBTP ceiling.
    Club,
    /// Maximizer only, minimal processing.
    Natural,
}

impl Flavor {
    pub fn label(self) -> &'static str {
        match self {
            Self::Clean => "Clean",
            Self::Loud => "Loud",
            Self::RawTape => "Raw Tape",
            Self::Wall => "Wall",
            Self::EightOhEightFocus => "808 Focus",
            Self::Club => "Club",
            Self::Natural => "Natural",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub genre: Genre,
    pub flavor: Flavor,
    pub settings: ChainSettings,
}

impl Preset {
    pub fn name(&self) -> String {
        format!("{} · {}", self.genre.target().name, self.flavor.label())
    }
}

/// The genre-specific third presets.
fn extra_flavor(genre: Genre) -> Option<Flavor> {
    match genre {
        Genre::Grunge | Genre::IndieRock => Some(Flavor::RawTape),
        Genre::Metal => Some(Flavor::Wall),
        Genre::HipHop => Some(Flavor::EightOhEightFocus),
        Genre::Electronic => Some(Flavor::Club),
        Genre::Jazz | Genre::Acoustic | Genre::SingerSongwriter | Genre::FolkRock => Some(Flavor::Natural),
        _ => None,
    }
}

/// Every built-in preset, grouped by genre in the order of `ALL_GENRES`.
pub fn built_in() -> Vec<Preset> {
    ALL_GENRES
        .iter()
        .flat_map(|&genre| {
            [Some(Flavor::Clean), Some(Flavor::Loud), extra_flavor(genre)]
                .into_iter()
                .flatten()
                .map(move |flavor| Preset {
                    genre,
                    flavor,
                    settings: settings_for(&genre.target(), flavor),
                })
        })
        .collect()
}

fn settings_for(target: &GenreTarget, flavor: Flavor) -> ChainSettings {
    let mut settings = ChainSettings::neutral();
    let natural = flavor == Flavor::Natural;
    if !natural {
        settings.eq = genre_eq(target);
    }
    settings.imager.mono_bass_hz = target.mono_below_hz;

    settings.dynamics = match flavor {
        Flavor::Natural => None,
        Flavor::Clean | Flavor::RawTape => Some(dynamics(target.dynamics_ratio.min(2.0), 0.0)),
        _ => Some(dynamics(target.dynamics_ratio, LOUD_THRESHOLD_OFFSET_DB)),
    };

    settings.exciter = match flavor {
        Flavor::Loud | Flavor::Club => Some(ExciterSettings {
            curve: Curve::Tape,
            drives_db: [0.0, 0.0, 3.0, 4.0],
            mixes: [0.0, 0.0, 0.1, 0.15],
        }),
        _ => None,
    };
    settings.character = character_for(flavor);

    match flavor {
        Flavor::Wall => {
            settings.imager.mono_bass_hz = 150.0;
            settings.dynamic_eq[0] = dynamic_band(PRESENCE_HZ, -24.0, 3.0);
        }
        Flavor::EightOhEightFocus => {
            settings.imager.mono_bass_hz = 150.0;
            settings.dynamic_eq[0] = dynamic_band(60.0, -18.0, 4.0);
        }
        Flavor::Loud | Flavor::Club => {
            settings.imager.widths = [1.0, 1.0, 1.1, 1.1];
        }
        _ => {}
    }

    let (character, ceiling_db, drive_db) = match flavor {
        Flavor::Clean => (target.character, -1.0, 4.0),
        Flavor::Natural => (Character::Transparent, -1.0, 2.0),
        Flavor::RawTape => (Character::Warm, -1.0, 5.0),
        Flavor::Loud | Flavor::Wall | Flavor::EightOhEightFocus => (Character::Punchy, -2.0, 8.0),
        // Loud masters at -1 dBTP clip after Opus/AAC encoding (measured +1.0 to +1.5 dB): use -2.
        Flavor::Club => (Character::Punchy, -2.0, 10.0),
    };
    settings.maximizer.character = character;
    settings.maximizer.ceiling_db = ceiling_db;
    settings.maximizer.drive_db = drive_db;
    settings
}

/// Phase 2 modules per flavour, kept inside TUNING_RESEARCH.md's bounds: tape drive at most +3 dB over
/// reference (~0.4–1 % 3rd harmonic), bass harmonics well under the sub band, transient and low-end
/// moves of a dB or two. Clean and Natural stay without them: a preset can't see the mix.
fn character_for(flavor: Flavor) -> CharacterSettings {
    let mut character = CharacterSettings::default();
    match flavor {
        Flavor::RawTape => {
            character.tape = Some(TapeSettings { drive_db: TAPE_DRIVE_DB, speed: TapeSpeed::Ips15, color: 0.5, mix: 1.0 });
            character.vintage_comp = Some(VintageCompSettings { peak_reduction: OPTO_PEAK_REDUCTION, ..Default::default() });
        }
        Flavor::EightOhEightFocus => {
            character.bass_control = Some(BassControlSettings { harmonics: BASS_HARMONICS, ..Default::default() });
        }
        Flavor::Club => {
            character.low_end_focus = Some(LowEndFocusSettings { contrast: LOW_END_CONTRAST, ..Default::default() });
        }
        Flavor::Wall => {
            character.low_end_focus = Some(LowEndFocusSettings { contrast: -LOW_END_CONTRAST, ..Default::default() });
        }
        Flavor::Loud => {
            character.impact = Some(ImpactSettings { amounts: [0.0, LOUD_IMPACT, LOUD_IMPACT, LOUD_IMPACT] });
        }
        Flavor::Clean | Flavor::Natural => {}
    }
    character
}

/// Shelves and bells following the genre's band offsets (Sub+Low, Low-mid, Presence, Air).
/// What sets a genre apart: its tone curve minus the average curve of all genres. (The curves
/// themselves are measured absolute spectra, all much darker than pink noise, so applying them
/// directly would darken every preset.)
fn genre_character_db(target: &GenreTarget) -> [f64; 6] {
    let mut average = [0.0; 6];
    for genre in ALL_GENRES {
        for (sum, offset) in average.iter_mut().zip(genre.target().band_offsets_db) {
            *sum += offset / ALL_GENRES.len() as f64;
        }
    }
    std::array::from_fn(|band| target.band_offsets_db[band] - average[band])
}

fn genre_eq(target: &GenreTarget) -> [BandSettings; 8] {
    let [sub, low, low_mid, _mid, presence, air] = genre_character_db(target).map(|offset| (offset as f32 * EQ_SHARE).clamp(-EQ_LIMIT_DB, EQ_LIMIT_DB));
    let mut eq = ChainSettings::neutral().eq;
    let band = |shape, frequency_hz, gain_db, q| BandSettings {
        enabled: true,
        shape,
        frequency_hz,
        gain_db,
        q,
    };
    eq[0] = band(BandShape::LowShelf, LOW_SHELF_HZ, 0.5 * (sub + low), SHELF_Q);
    eq[2] = band(BandShape::Bell, LOW_MID_HZ, low_mid, BELL_Q);
    eq[5] = band(BandShape::Bell, PRESENCE_HZ, presence, BELL_Q);
    eq[7] = band(BandShape::HighShelf, HIGH_SHELF_HZ, air, SHELF_Q);
    eq
}

fn dynamics(ratio: f32, threshold_offset_db: f32) -> [CompressorSettings; BAND_COUNT] {
    std::array::from_fn(|band| {
        let position = band as f32 / (BAND_COUNT - 1) as f32;
        let geometric = |low: f32, high: f32| low * (high / low).powf(position);
        CompressorSettings {
            threshold_db: CLEAN_THRESHOLDS_DB[band] + threshold_offset_db,
            ratio,
            attack_ms: geometric(DYNAMICS_LOW_TIMES_MS.0, DYNAMICS_HIGH_TIMES_MS.0),
            release_ms: geometric(DYNAMICS_LOW_TIMES_MS.1, DYNAMICS_HIGH_TIMES_MS.1),
            makeup_db: 0.0,
        }
    })
}

fn dynamic_band(frequency_hz: f32, threshold_db: f32, range_db: f32) -> crate::dynamic_eq::DynamicBandSettings {
    crate::dynamic_eq::DynamicBandSettings {
        enabled: true,
        frequency_hz,
        q: 1.2,
        threshold_db,
        ratio: 2.0,
        attack_ms: 5.0,
        release_ms: 120.0,
        range_db,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chain;
    use crate::loudness::LoudnessMeter;
    use std::collections::HashMap;

    const RATE: f32 = 48_000.0;
    /// True-peak meters may read up to +0.2 dB high (EBU Tech 3341).
    const TRUE_PEAK_TOLERANCE_DB: f64 = 0.2;

    #[test]
    fn there_are_37_presets_with_two_or_three_per_genre() {
        let presets = built_in();
        assert_eq!(presets.len(), 37);
        let mut per_genre: HashMap<Genre, usize> = HashMap::new();
        for preset in &presets {
            *per_genre.entry(preset.genre).or_default() += 1;
        }
        assert_eq!(per_genre.len(), ALL_GENRES.len());
        assert!(per_genre.values().all(|&count| (2..=3).contains(&count)));
        let mut names: Vec<String> = presets.iter().map(Preset::name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), presets.len(), "preset names are unique");
    }

    /// A dense, loud test mix: every preset must keep it under its ceiling.
    fn loud_mix() -> Vec<chain::Frame> {
        let mut seed: u32 = 99;
        let mut noise = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        };
        let mut filtered = [0.0f32; 2];
        (0..(4.0 * RATE) as usize)
            .map(|n| {
                let t = n as f64 / RATE as f64;
                let bass = 0.35 * (std::f64::consts::TAU * 55.0 * t).sin() as f32;
                filtered[0] += 0.3 * (noise() - filtered[0]);
                filtered[1] += 0.3 * (noise() - filtered[1]);
                [0.5 * filtered[0] + bass, 0.5 * filtered[1] + bass]
            })
            .collect()
    }

    #[test]
    fn every_preset_renders_without_overs() {
        let input = loud_mix();
        for preset in built_in() {
            let rendered = chain::render(&input, RATE, &preset.settings);
            let mut meter = LoudnessMeter::new(RATE as u32);
            meter.add_interleaved(&rendered.iter().flatten().copied().collect::<Vec<f32>>());
            let true_peak = meter.reading().true_peak_dbtp;
            let ceiling = preset.settings.maximizer.ceiling_db as f64;
            assert!(
                true_peak <= ceiling + TRUE_PEAK_TOLERANCE_DB,
                "{}: {true_peak:.2} dBTP over its {ceiling} dBTP ceiling",
                preset.name()
            );
        }
    }

    #[test]
    fn only_flavours_that_name_a_colour_use_phase_2_modules() {
        for preset in built_in() {
            let character = &preset.settings.character;
            let uses_any = *character != CharacterSettings::default();
            match preset.flavor {
                Flavor::Clean | Flavor::Natural => assert!(!uses_any, "{}", preset.name()),
                Flavor::RawTape => assert!(character.tape.is_some(), "{}", preset.name()),
                _ => assert!(uses_any, "{}", preset.name()),
            }
        }
    }

    #[test]
    fn no_preset_distorts_heavily() {
        use crate::character::CharacterRack;
        use crate::crossover::DEFAULT_CROSSOVERS_HZ;
        use crate::distortion::{self, Verdict};
        for preset in built_in() {
            let mut rack = CharacterRack::new(DEFAULT_CROSSOVERS_HZ, distortion::SAMPLE_RATE);
            let character = preset.settings.character;
            let percent = distortion::multitone_percent(|frame| rack.process(frame, &character));
            assert_ne!(distortion::verdict(percent), Verdict::Heavy, "{}: {percent:.2} %", preset.name());
        }
    }
}
