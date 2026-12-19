//! Note finding: a take's F0 curve (WORLD Harvest, 5 ms frames) cut into notes, and each note's curve split
//! into centre, drift and vibrato (PITCH_PLAN "DSP", `dsp.md` §2).

use atomic_float::AtomicF32;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Frames are WORLD's 5 ms hop.
pub const FRAME_SECONDS: f64 = crate::world::FRAME_PERIOD_MS / 1000.0;
/// A note ends where the pitch moves more than 100 cents away and stays there for 50 ms (Tony/pYIN practice,
/// `dsp.md` §2).
const SPLIT_CENTS: f64 = 100.0;
const SPLIT_HOLD_FRAMES: usize = 10;
/// One vibrato cycle (≈ 6 Hz) of moving median separates the slow centre from the vibrato.
const CENTRE_WINDOW_FRAMES: usize = 35;
/// Notes shorter than 100 ms are dropped, as Tony does (pYIN Vamp `m_pruneThresh` = 0.1 s).
const SHORTEST_NOTE_FRAMES: usize = 20;
/// pYIN's pitch HMM lets the pitch move at most 1 semitone per frame (±5 bins at 5 bins per semitone, 5.8 ms
/// hop). A jump of about an octave in one 5 ms frame is therefore an octave error, not singing.
const OCTAVE_JUMP_TOLERANCE: f64 = 1.0;
/// An octave error ends where the pitch jumps back; if it doesn't within Tony's shortest note (100 ms) it
/// was a real leap and stays.
const LONGEST_OCTAVE_ERROR_FRAMES: usize = SHORTEST_NOTE_FRAMES;
/// A long take is analysed in parts this long, on all cores, so it loads in seconds and can show progress.
const PART_FRAMES: usize = 1_000;
/// Each part is analysed with 100 ms more on each side, as capture-again does, so Harvest settles before the frames
/// that are kept.
const PART_MARGIN_FRAMES: usize = 20;

/// Frames quieter than this are not sung (This Is The Voice's level floor, Polish Vocal's Auto Level).
pub const SILENCE_DB: f64 = -50.0;

/// A sung note: frames `start..end` of the take, and its centre pitch as a MIDI number with cents.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub start: usize,
    pub end: usize,
    pub pitch: f64,
}

impl Note {
    pub fn frames(&self) -> std::ops::Range<usize> {
        self.start..self.end
    }

    pub fn seconds(&self) -> f64 {
        (self.end - self.start) as f64 * FRAME_SECONDS
    }
}

/// The take's pitch curve: WORLD Harvest with octave errors folded back ([`fix_octave_errors`]).
pub fn pitch_curve(samples: &[f64], rate: u32) -> Vec<f64> {
    let (mut f0, _) = crate::world::pitch(samples, rate);
    fix_octave_errors(&mut f0);
    f0
}

/// As [`pitch_curve`], in parts on all cores. `progress` goes from 0 to 1; `None` when `cancel` was set.
pub fn pitch_curve_in_parts(samples: &[f64], rate: u32, progress: &AtomicF32, cancel: &AtomicBool) -> Option<Vec<f64>> {
    let frames = crate::world::frame_count(samples.len(), rate);
    let parts = frames.div_ceil(PART_FRAMES).max(1);
    let sample_at = |frame: usize| ((frame as f64 * FRAME_SECONDS * rate as f64).round() as usize).min(samples.len());
    let found: Mutex<Vec<Option<Vec<f64>>>> = Mutex::new(vec![None; parts]);
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    progress.store(0.0, Ordering::Relaxed);
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(parts);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let part = next.fetch_add(1, Ordering::Relaxed);
                    if part >= parts || cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    // Start on an even frame (10 ms), a whole number of samples at every common rate.
                    let first = part * PART_FRAMES;
                    let from = first.saturating_sub(PART_MARGIN_FRAMES) / 2 * 2;
                    let to = (first + PART_FRAMES + PART_MARGIN_FRAMES).min(frames);
                    let (f0, _) = crate::world::pitch(&samples[sample_at(from)..sample_at(to)], rate);
                    let kept = (first..(first + PART_FRAMES).min(frames)).map(|frame| f0.get(frame - from).copied().unwrap_or(0.0)).collect();
                    found.lock().unwrap()[part] = Some(kept);
                    let finished = done.fetch_add(1, Ordering::Relaxed) + 1;
                    progress.store(finished as f32 / parts as f32, Ordering::Relaxed);
                }
            });
        }
    });
    let found = found.into_inner().unwrap();
    if cancel.load(Ordering::Relaxed) || found.iter().any(Option::is_none) {
        return None;
    }
    let mut f0: Vec<f64> = found.into_iter().flatten().flatten().collect();
    fix_octave_errors(&mut f0);
    Some(f0)
}

/// Folds back stretches of at most 100 ms that jump an octave (±1 semitone) away in one frame and jump back,
/// and returns how many frames it moved. Harvest drops an octave at some consonants and creaky onsets.
pub fn fix_octave_errors(f0: &mut [f64]) -> usize {
    let is_octave = |from: f64, to: f64| ((hz_to_midi(to) - hz_to_midi(from)).abs() - 12.0).abs() <= OCTAVE_JUMP_TOLERANCE;
    let mut moved = 0;
    let mut frame = 1;
    while frame < f0.len() {
        let (before, here) = (f0[frame - 1], f0[frame]);
        if before <= 0.0 || here <= 0.0 || !is_octave(before, here) {
            frame += 1;
            continue;
        }
        let factor = if here < before { 2.0 } else { 0.5 };
        // Where it comes back: the first frame within reach that is an octave from the error, or unvoiced.
        let back = (frame + 1..(frame + LONGEST_OCTAVE_ERROR_FRAMES + 1).min(f0.len() + 1)).find(|&end| {
            end == f0.len() || f0[end] <= 0.0 || is_octave(f0[end - 1], f0[end])
        });
        match back {
            Some(end) => {
                f0[frame..end].iter_mut().for_each(|hz| *hz *= factor);
                moved += end - frame;
                frame = end;
            }
            None => frame += 1,
        }
    }
    moved
}

pub fn hz_to_midi(hz: f64) -> f64 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

pub fn midi_to_hz(midi: f64) -> f64 {
    440.0 * 2f64.powf((midi - 69.0) / 12.0)
}

/// RMS level in dBFS of the 10 ms around each frame.
pub fn frame_levels(samples: &[f32], rate: u32, frames: usize) -> Vec<f64> {
    let half = (0.005 * rate as f64) as usize;
    (0..frames)
        .map(|frame| {
            let centre = (frame as f64 * FRAME_SECONDS * rate as f64) as usize;
            let window = &samples[centre.saturating_sub(half).min(samples.len())..(centre + half).min(samples.len())];
            let power = window.iter().map(|&x| (x as f64).powi(2)).sum::<f64>() / window.len().max(1) as f64;
            10.0 * (power + 1e-30).log10()
        })
        .collect()
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// The pitch curve with vibrato removed: a moving median one vibrato cycle long.
pub fn smooth(curve: &[f64]) -> Vec<f64> {
    let half = CENTRE_WINDOW_FRAMES / 2;
    (0..curve.len())
        .map(|index| median(&mut curve[index.saturating_sub(half)..(index + half + 1).min(curve.len())].to_vec()))
        .collect()
}

/// Notes in a take, from its F0 (Hz per frame, 0 = unvoiced) and frame levels (dBFS).
pub fn find_notes(f0: &[f64], levels: &[f64]) -> Vec<Note> {
    let sung = |frame: usize| f0[frame] > 0.0 && levels[frame] > SILENCE_DB;
    let mut notes = Vec::new();
    let mut frame = 0;
    while frame < f0.len() {
        if !sung(frame) {
            frame += 1;
            continue;
        }
        let run_start = frame;
        while frame < f0.len() && sung(frame) {
            frame += 1;
        }
        split_run(f0, run_start..frame, &mut notes);
    }
    notes
}

/// Cuts one voiced run where the smoothed pitch leaves the current note by more than SPLIT_CENTS for
/// SPLIT_HOLD_FRAMES.
fn split_run(f0: &[f64], run: std::ops::Range<usize>, notes: &mut Vec<Note>) {
    let curve: Vec<f64> = f0[run.clone()].iter().map(|&hz| hz_to_midi(hz)).collect();
    let centre = smooth(&curve);
    let mut note_start = 0;
    let mut away_since: Option<usize> = None;
    for index in 0..centre.len() {
        // The note's pitch so far: the median of its smoothed curve.
        let reference = median(&mut centre[note_start..index.max(note_start + 1)].to_vec());
        if (centre[index] - reference).abs() * 100.0 > SPLIT_CENTS {
            let since = *away_since.get_or_insert(index);
            if index + 1 - since >= SPLIT_HOLD_FRAMES {
                push_note(&curve, run.start, note_start..since, notes);
                note_start = since;
                away_since = None;
            }
        } else {
            away_since = None;
        }
    }
    push_note(&curve, run.start, note_start..centre.len(), notes);
}

/// A note over `frames` of the take, its centre the median of its voiced pitch (for SPLIT).
pub fn note_over(f0: &[f64], frames: std::ops::Range<usize>) -> Option<Note> {
    let mut curve: Vec<f64> = f0[frames.clone()].iter().filter(|&&hz| hz > 0.0).map(|&hz| hz_to_midi(hz)).collect();
    if curve.is_empty() || frames.len() < SHORTEST_NOTE_FRAMES {
        return None;
    }
    Some(Note { start: frames.start, end: frames.end, pitch: median(&mut curve) })
}

fn push_note(curve: &[f64], offset: usize, range: std::ops::Range<usize>, notes: &mut Vec<Note>) {
    if range.len() < SHORTEST_NOTE_FRAMES {
        return;
    }
    let pitch = median(&mut curve[range.clone()].to_vec());
    notes.push(Note { start: offset + range.start, end: offset + range.end, pitch });
}

#[cfg(test)]
pub mod tests {
    use super::*;
    pub use crate::demo::sung;

    pub const RATE: u32 = 48_000;

    pub fn analyse(samples: &[f32]) -> Vec<Note> {
        let input: Vec<f64> = samples.iter().map(|&x| x as f64).collect();
        let f0 = pitch_curve(&input, RATE);
        find_notes(&f0, &frame_levels(samples, RATE, f0.len()))
    }

    #[test]
    fn finds_legato_and_separated_notes_with_their_centres() {
        // E3, G3 legato, A3, pause, B3 held long, then D4.
        let phrase = [(52.0, 0.5), (55.0, 0.4), (57.0, 0.4), (0.0, 0.3), (59.0, 0.9), (62.0, 0.5)];
        let notes = analyse(&sung(&phrase));
        let expected: Vec<(f64, f64)> = {
            let mut time = 0.0;
            phrase.iter().filter_map(|&(note, seconds)| {
                let start = time;
                time += seconds;
                (note > 0.0).then_some((note, start))
            }).collect()
        };
        assert_eq!(notes.len(), expected.len(), "{notes:?}");
        for (note, (pitch, start)) in notes.iter().zip(expected) {
            // ISMIR note tolerance: pitch within a quarter tone, onset within 50 ms; vibrato-free centre
            // within 10 cents (expert tolerance).
            assert!((note.pitch - pitch).abs() < 0.10, "{note:?} vs {pitch}");
            let onset = note.start as f64 * FRAME_SECONDS;
            assert!((onset - start).abs() <= 0.05, "{note:?} starts at {onset:.3}, expected {start}");
        }
    }

    #[test]
    fn parts_find_the_same_pitch_as_one_pass() {
        // 12 s: three parts, the boundaries at 5 s and 10 s fall inside held notes.
        let phrase = [(52.0, 2.0), (55.0, 3.6), (57.0, 2.0), (0.0, 0.4), (59.0, 2.6), (62.0, 1.4)];
        let input: Vec<f64> = sung(&phrase).iter().map(|&x| x as f64).collect();
        let whole = pitch_curve(&input, RATE);
        let progress = AtomicF32::new(0.0);
        let parts = pitch_curve_in_parts(&input, RATE, &progress, &AtomicBool::new(false)).unwrap();
        assert_eq!(parts.len(), whole.len());
        assert_eq!(progress.load(Ordering::Relaxed), 1.0);
        let voiced = whole.iter().filter(|&&hz| hz > 0.0).count();
        let agree = whole.iter().zip(&parts).filter(|&(&a, &b)| a > 0.0 && b > 0.0 && (hz_to_midi(a) - hz_to_midi(b)).abs() < 0.05).count();
        assert!(agree as f64 >= 0.99 * voiced as f64, "{agree} of {voiced} voiced frames agree within 5 cents");
        assert_eq!(pitch_curve_in_parts(&input, RATE, &progress, &AtomicBool::new(true)), None);
    }

    #[test]
    fn octave_errors_fold_back_and_real_leaps_stay() {
        let hz = midi_to_hz(52.0);
        // 15 frames (75 ms) an octave low inside a note: folded back.
        let mut f0 = vec![hz; 100];
        f0[40..55].iter_mut().for_each(|x| *x = hz / 2.0);
        assert_eq!(fix_octave_errors(&mut f0), 15);
        assert!(f0.iter().all(|&x| (x - hz).abs() < 1e-9));
        // An octave error running into silence (an "s" after a creaky end): folded too.
        let mut f0 = vec![hz; 60];
        f0[50..55].iter_mut().for_each(|x| *x = hz / 2.0);
        f0[55..].iter_mut().for_each(|x| *x = 0.0);
        assert_eq!(fix_octave_errors(&mut f0), 5);
        // A real octave leap that stays for 200 ms: left alone.
        let mut f0 = vec![hz; 100];
        f0[60..].iter_mut().for_each(|x| *x = hz * 2.0);
        assert_eq!(fix_octave_errors(&mut f0), 0);
        // A 70 ms note is shorter than Tony's 100 ms and is not a note.
        let levels = vec![-20.0; 40];
        let f0 = [vec![0.0; 10], vec![hz; 14], vec![0.0; 16]].concat();
        assert!(find_notes(&f0, &levels).is_empty());
    }

    #[test]
    fn silence_and_noise_are_not_notes() {
        let quiet: Vec<f32> = sung(&[(57.0, 0.5)]).iter().map(|x| x * 1e-3).collect();
        assert!(analyse(&quiet).is_empty());
    }
}
