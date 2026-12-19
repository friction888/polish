//! A synthetic sung phrase for tests and the editor's debug start state (`POLISH_PITCH_DEMO=editor`).

use crate::notes::midi_to_hz;
use std::f64::consts::TAU;

/// A sung-like phrase: harmonics under a vowel formant, 5.5 Hz vibrato of ±40 cents, one entry per
/// (MIDI note, seconds); MIDI 0 is a pause. Notes glide into each other over 60 ms.
pub fn sung_at(rate: u32, phrase: &[(f64, f64)]) -> Vec<f32> {
    let total: f64 = phrase.iter().map(|(_, seconds)| seconds).sum();
    let mut phase = 0.0;
    let mut previous = phrase[0].0;
    let mut boundaries = Vec::new();
    let mut time = 0.0;
    for &(note, seconds) in phrase {
        boundaries.push((time, note));
        time += seconds;
    }
    (0..(total * rate as f64) as usize)
        .map(|n| {
            let t = n as f64 / rate as f64;
            let (start, note) = *boundaries.iter().rev().find(|(start, _)| *start <= t).unwrap();
            let index = boundaries.iter().position(|b| b.0 == start).unwrap();
            if note == 0.0 {
                previous = 0.0;
                return 0.0;
            }
            let from = if index > 0 && boundaries[index - 1].1 > 0.0 { boundaries[index - 1].1 } else { note };
            let glide = ((t - start) / 0.06).min(1.0);
            previous = from + (note - from) * glide;
            let hz = midi_to_hz(previous + 0.4 * (TAU * 5.5 * t).sin());
            phase = (phase + TAU * hz / rate as f64) % (TAU * 1_000.0);
            let harmonics = (5_000.0 / hz) as usize;
            0.1 * (1..=harmonics)
                .map(|h| (0.1 + 1.0 / (1.0 + ((h as f64 * hz - 700.0) / 150.0).powi(2))) / h as f64 * (h as f64 * phase).sin())
                .sum::<f64>() as f32
        })
        .collect()
}

/// [`sung_at`] at 48 kHz.
pub fn sung(phrase: &[(f64, f64)]) -> Vec<f32> {
    sung_at(48_000, phrase)
}

/// The mock-up's example phrase in E minor, an octave down: (MIDI with cents, seconds), 0 = pause.
pub const MOCK_UP_PHRASE: [(f64, f64); 17] = [
    (0.0, 0.1), (51.92, 0.55), (0.0, 0.1), (54.69, 0.45), (0.0, 0.1), (57.12, 0.4), (0.0, 0.1), (58.78, 1.1),
    (0.0, 0.15), (57.06, 0.35), (55.38, 0.45), (0.0, 0.1), (51.86, 1.3), (0.0, 0.2), (49.58, 0.4), (52.04, 0.5), (54.73, 0.9),
];
