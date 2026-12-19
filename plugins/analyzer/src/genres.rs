//! The genre to compare with (Auto or one of Polish's 14 targets) and what each genre usually measures.

use crate::tone::{band_differences_db, genre_curve, nearest_genre};
use crate::verdict::Comparison;
use nice_plug::prelude::Enum;
use polish_dsp::assistant::targets::Genre;

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenreChoice {
    /// The target nearest to the measured tone.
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

impl GenreChoice {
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

/// Median integrated loudness of 50 releases per genre, from Polish's calibration
/// (`tools/calibration_2026-11-04_previews.jsonl`). The clips are 30 s previews, usually the chorus, so
/// these lean 1–2 LU louder than whole songs: context, never a target.
pub fn median_lufs(genre: Genre) -> f64 {
    match genre {
        Genre::Pop => -8.0,
        Genre::Electronic => -7.4,
        Genre::HipHop => -8.3,
        Genre::Rock => -7.9,
        Genre::Metal => -7.2,
        Genre::Grunge => -7.8,
        Genre::AlternativeRock => -9.5,
        Genre::IndieRock => -9.0,
        Genre::IndiePop => -9.3,
        Genre::FolkRock => -10.2,
        Genre::Country => -9.0,
        Genre::Acoustic => -11.0,
        Genre::Jazz => -12.6,
        Genre::SingerSongwriter => -11.6,
    }
}

/// Width is "like" the genre within this much of its median side/mid (no measured spread; RESEARCH.md).
const WIDTH_LIKE_DB: f64 = 3.0;

/// "narrower than", "like", "wider than" most releases of the genre.
pub fn width_words(side_to_mid_db: f64, genre: Genre) -> &'static str {
    let difference = side_to_mid_db - genre.target().side_to_mid_db;
    if difference < -WIDTH_LIKE_DB {
        "narrower than"
    } else if difference > WIDTH_LIKE_DB {
        "wider than"
    } else {
        "like"
    }
}

/// The genre in use and the tone comparison: against the reference's tone when one is loaded (with the
/// genre's tunnel, since one song has no spread), else against the genre's target curve.
pub fn compare(tone_db: &[f64], choice: GenreChoice, reference_tone_db: Option<&[f64]>) -> (Genre, Comparison) {
    let genre = choice.genre().unwrap_or_else(|| nearest_genre(tone_db));
    let tunnel_db = genre.target().tunnel_db;
    let comparison = match reference_tone_db {
        Some(reference_tone) => Comparison { differences_db: band_differences_db(tone_db, reference_tone), tunnel_db, against: "the reference".to_owned() },
        None => Comparison { differences_db: band_differences_db(tone_db, &genre_curve(genre)), tunnel_db, against: format!("most {} releases", genre.target().name) },
    };
    (genre, comparison)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_choice_but_auto_names_its_genre() {
        for index in 1..GenreChoice::variants().len() {
            let choice = GenreChoice::from_index(index);
            assert_eq!(GenreChoice::variants()[index], choice.genre().unwrap().target().name, "{choice:?}");
        }
    }

    #[test]
    fn auto_picks_the_nearest_target_and_a_reference_replaces_it() {
        let jazz = genre_curve(Genre::Jazz);
        let (genre, comparison) = compare(&jazz, GenreChoice::Auto, None);
        assert_eq!(genre, Genre::Jazz);
        assert_eq!(comparison.against, "most Jazz releases");
        assert!(comparison.differences_db.iter().all(|d| d.abs() < 1e-9));
        let (_, against_reference) = compare(&jazz, GenreChoice::Pop, Some(&jazz));
        assert_eq!(against_reference.against, "the reference");
        assert_eq!(against_reference.tunnel_db, Genre::Pop.target().tunnel_db);
    }
}
