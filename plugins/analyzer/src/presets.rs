//! Built-in presets: what to judge (master or mix) and which genre to compare with. Every threshold
//! comes from RESEARCH.md, so presets only choose the question, never the numbers.

use crate::genres::GenreChoice;
use crate::verdict::Mode;
use nice_plug::prelude::Enum;

#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub group: &'static str,
    pub name: String,
    pub mode: Mode,
    pub genre: GenreChoice,
}

pub fn built_in() -> Vec<Preset> {
    let start = [("Streaming master", Mode::Master), ("Mix for mastering", Mode::Mix)]
        .map(|(name, mode)| Preset { group: "Start here", name: name.to_owned(), mode, genre: GenreChoice::Auto });
    let genres = (1..GenreChoice::variants().len()).map(|index| Preset {
        group: "Master for a genre",
        name: format!("{} master", GenreChoice::variants()[index]),
        mode: Mode::Master,
        genre: GenreChoice::from_index(index),
    });
    start.into_iter().chain(genres).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_genre_has_a_preset_and_names_are_unique() {
        let presets = built_in();
        assert_eq!(presets.len(), 2 + GenreChoice::variants().len() - 1);
        let mut names: Vec<&str> = presets.iter().map(|p| p.name.as_str()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), presets.len());
    }
}
