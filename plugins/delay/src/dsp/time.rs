//! Echo time: a note value at the host tempo, or free milliseconds. RESEARCH.md "Modules".

use nice_plug::prelude::Enum;

/// Longest echo, seconds (a whole note at 60 BPM).
pub const MAX_SECONDS: f64 = 4.0;
pub const MIN_SECONDS: f64 = 0.001;
/// Used when the host sends no tempo.
pub const DEFAULT_TEMPO_BPM: f64 = 120.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Enum)]
pub enum Note {
    #[name = "1/32"]
    ThirtySecond,
    #[name = "1/16"]
    Sixteenth,
    #[name = "1/8"]
    Eighth,
    #[name = "1/4"]
    Quarter,
    #[name = "1/2"]
    Half,
    #[name = "1/1"]
    Whole,
}

impl Note {
    /// Length in quarter-note beats.
    pub fn beats(self) -> f64 {
        match self {
            Self::ThirtySecond => 0.125,
            Self::Sixteenth => 0.25,
            Self::Eighth => 0.5,
            Self::Quarter => 1.0,
            Self::Half => 2.0,
            Self::Whole => 4.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Enum)]
pub enum Feel {
    Straight,
    /// × 1.5
    Dotted,
    /// × 2/3
    Triplet,
}

impl Feel {
    pub fn factor(self) -> f64 {
        match self {
            Self::Straight => 1.0,
            Self::Dotted => 1.5,
            Self::Triplet => 2.0 / 3.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeSettings {
    pub sync: bool,
    pub note: Note,
    pub feel: Feel,
    pub free_ms: f64,
}

impl Default for TimeSettings {
    fn default() -> Self {
        Self { sync: true, note: Note::Quarter, feel: Feel::Straight, free_ms: 300.0 }
    }
}

impl TimeSettings {
    /// Echo time in seconds: 60 / BPM × beats × feel, or the free time; clamped to the line.
    pub fn seconds(&self, tempo_bpm: f64) -> f64 {
        let seconds = if self.sync { 60.0 / tempo_bpm.max(1.0) * self.note.beats() * self.feel.factor() } else { self.free_ms * 1e-3 };
        seconds.clamp(MIN_SECONDS, MAX_SECONDS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_values_follow_the_tempo() {
        let at = |note, feel| TimeSettings { sync: true, note, feel, free_ms: 0.0 }.seconds(120.0);
        let slow = TimeSettings { sync: true, note: Note::Whole, feel: Feel::Dotted, free_ms: 0.0 }.seconds(60.0);
        assert!((at(Note::Quarter, Feel::Straight) - 0.5).abs() < 1e-12);
        assert!((at(Note::Eighth, Feel::Dotted) - 0.375).abs() < 1e-12);
        assert!((at(Note::Eighth, Feel::Triplet) - 1.0 / 6.0).abs() < 1e-12);
        assert_eq!(slow, MAX_SECONDS);
        assert!((TimeSettings { sync: false, free_ms: 110.0, ..TimeSettings::default() }.seconds(120.0) - 0.11).abs() < 1e-12);
    }
}
