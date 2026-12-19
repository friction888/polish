//! Key and scale: finding them from the notes, and moving a note along the scale for harmonies
//! (`harmony.md` §3: diatonic steps from key and scale, notes outside the scale take the nearest step).
// ponytail: same Krumhansl–Schmuckler finder as Polish Vocal's `dsp/pitch.rs` (that one is tied to its
// EnumParams); move both into polish-dsp when a third plugin needs keys.

use crate::notes::Note;
use serde::{Deserialize, Serialize};

pub const NAMES: [&str; 12] = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scale {
    Major,
    /// Natural minor.
    Minor,
}

impl Scale {
    fn steps(self) -> [i64; 7] {
        match self {
            Scale::Major => [0, 2, 4, 5, 7, 9, 11],
            Scale::Minor => [0, 2, 3, 5, 7, 8, 10],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    /// Pitch class of the tonic, 0 = C.
    pub tonic: i64,
    pub scale: Scale,
}

impl Default for Key {
    fn default() -> Self {
        Key { tonic: 0, scale: Scale::Major }
    }
}

impl Key {
    pub fn name(self) -> String {
        format!("{} {}", NAMES[self.tonic.rem_euclid(12) as usize], if self.scale == Scale::Major { "major" } else { "minor" })
    }

    /// Every MIDI note of the scale from 0 to 127.
    fn notes(self) -> impl Iterator<Item = i64> {
        (0..128).filter(move |note| self.scale.steps().contains(&(note - self.tonic).rem_euclid(12)))
    }

    /// The scale note nearest `pitch` (ties go down).
    pub fn nearest(self, pitch: f64) -> i64 {
        self.notes().min_by(|a, b| (*a as f64 - pitch).abs().total_cmp(&(*b as f64 - pitch).abs())).unwrap()
    }

    /// The note `steps` scale steps from the scale note nearest `pitch` (2 = a third, 4 = a fifth, 5 = a
    /// sixth, 7 = an octave; negative goes down).
    pub fn step(self, pitch: f64, steps: i64) -> i64 {
        let scale: Vec<i64> = self.notes().collect();
        let from = scale.iter().position(|&note| note == self.nearest(pitch)).unwrap() as i64;
        scale[(from + steps).clamp(0, scale.len() as i64 - 1) as usize]
    }
}

pub fn note_name(note: i64) -> String {
    format!("{}{}", NAMES[note.rem_euclid(12) as usize], note.div_euclid(12) - 1)
}

/// Krumhansl–Kessler probe-tone profiles (1982), tonic first.
const MAJOR_PROFILE: [f64; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
const MINOR_PROFILE: [f64; 12] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];

/// Krumhansl–Schmuckler on a duration-weighted pitch-class histogram of the notes.
pub fn find_key(notes: &[Note]) -> Key {
    let mut histogram = [0.0; 12];
    for note in notes {
        histogram[note.pitch.round().rem_euclid(12.0) as usize] += note.seconds();
    }
    let mut best = (Key::default(), f64::MIN);
    for tonic in 0..12 {
        for (scale, profile) in [(Scale::Major, &MAJOR_PROFILE), (Scale::Minor, &MINOR_PROFILE)] {
            let rotated: [f64; 12] = std::array::from_fn(|pc| profile[(pc + 12 - tonic) % 12]);
            let r = pearson(&histogram, &rotated);
            if r > best.1 {
                best = (Key { tonic: tonic as i64, scale }, r);
            }
        }
    }
    best.0
}

fn pearson(a: &[f64; 12], b: &[f64; 12]) -> f64 {
    let mean = |v: &[f64; 12]| v.iter().sum::<f64>() / 12.0;
    let (mean_a, mean_b) = (mean(a), mean(b));
    let (mut product, mut square_a, mut square_b) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        product += (x - mean_a) * (y - mean_b);
        square_a += (x - mean_a).powi(2);
        square_b += (y - mean_b).powi(2);
    }
    product / (square_a * square_b).sqrt().max(1e-30)
}

#[cfg(test)]
mod tests {
    use super::*;

    const E_MINOR: Key = Key { tonic: 4, scale: Scale::Minor };

    #[test]
    fn diatonic_steps_stay_in_the_key() {
        // The mock-up's example: in E minor a third above E4 is G4, above G4 is B4, a third below E4 is C4.
        assert_eq!(E_MINOR.step(64.0, 2), 67);
        assert_eq!(E_MINOR.step(67.0, 2), 71);
        assert_eq!(E_MINOR.step(64.0, -2), 60);
        assert_eq!(E_MINOR.step(64.0, 4), 71); // fifth
        assert_eq!(E_MINOR.step(64.0, 5), 72); // sixth
        assert_eq!(E_MINOR.step(64.0, 7), 76); // octave
        // A sharp-sung E4 (+30 cents) is still E4; F4 (outside E minor) takes the nearest step, E4.
        assert_eq!(E_MINOR.step(64.3, 2), 67);
        assert_eq!(E_MINOR.nearest(65.0), 64);
    }

    #[test]
    fn finds_e_minor_from_its_notes() {
        let phrase = [64, 67, 69, 71, 69, 67, 64, 62, 64, 67, 71, 64];
        let notes: Vec<Note> = phrase.iter().enumerate().map(|(i, &pitch)| Note { start: i * 100, end: i * 100 + if pitch == 64 { 150 } else { 80 }, pitch: pitch as f64 }).collect();
        assert_eq!(find_key(&notes), E_MINOR);
        assert_eq!(note_name(64), "E4");
    }
}
