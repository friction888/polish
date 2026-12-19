//! Renders a session: each changed note is analysed and resynthesised with WORLD on its own, then the
//! voices are mixed. The lead keeps the original audio wherever a note is unchanged, because WORLD's
//! resynthesis raises peaks by about 2.7 dB (PITCH_PLAN step 1); edited notes are crossfaded in.

use crate::notes::{FRAME_SECONDS, Note, hz_to_midi, midi_to_hz, smooth};
use crate::session::{NoteEdit, Session, Voice};
use crate::world;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

/// Pitch moves into and out of an edited lead note over 20 ms, and the resynthesised note is crossfaded
/// with the original over the same 20 ms (the engine test's ramp, no click measured at the edges).
const EDGE_FRAMES: usize = 4;
const FADE_SECONDS: f64 = EDGE_FRAMES as f64 * FRAME_SECONDS;
const ANALYSIS_MARGIN_SECONDS: f64 = 0.15;

/// The take at the running sample rate and its pitch per frame.
pub struct Source {
    /// Shared with the mix's original, so a long take is held once.
    pub samples: Arc<Vec<f32>>,
    pub rate: u32,
    pub f0: Vec<f64>,
}

/// What the audio thread plays: stereo, from timeline position `start`, with the original take beside it
/// for BYPASS.
pub struct Mix {
    pub start: i64,
    pub rate: u32,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    pub original: Arc<Vec<f32>>,
}

impl Mix {
    pub fn at(&self, position: i64, bypass: bool) -> Option<(f32, f32)> {
        let index = usize::try_from(position - self.start).ok()?;
        if bypass {
            return self.original.get(index).map(|&sample| (sample, sample));
        }
        Some((*self.left.get(index)?, *self.right.get(index)?))
    }

    pub fn len(&self) -> usize {
        self.left.len()
    }

    pub fn is_empty(&self) -> bool {
        self.left.is_empty()
    }
}

/// A rendered note: faded in and out, placed `offset` samples after the take's start.
struct Segment {
    offset: i64,
    samples: Vec<f32>,
}

/// A note to render: cache key, note, the edit as sung, Loosen scatter, whether it is the lead.
type Job<'a> = (u64, &'a Note, NoteEdit, (f64, f64), bool);

/// Keeps rendered notes between renders, so an edit re-renders only the notes it changed.
#[derive(Default)]
pub struct Renderer {
    cache: HashMap<u64, Arc<Segment>>,
}

fn sample_at(frame: usize, rate: u32) -> i64 {
    (frame as f64 * FRAME_SECONDS * rate as f64).round() as i64
}

/// Raised-cosine fade: 0 → 1 over `length` samples.
fn fade(position: usize, length: usize) -> f32 {
    if position >= length {
        return 1.0;
    }
    (0.5 - 0.5 * (std::f64::consts::PI * position as f64 / length as f64).cos()) as f32
}

/// How much of the rendered note sounds at each sample of `length`; 1 − this is what is left of the original.
fn envelope(length: usize, fade_length: usize) -> impl Fn(usize) -> f32 {
    move |index| fade(index, fade_length).min(fade(length - 1 - index.min(length - 1), fade_length))
}

/// The edited pitch curve (Hz per frame) of `note`. `ramp` blends from the sung pitch at the note's edges.
pub(crate) fn edited_f0(f0: &[f64], note: &Note, edit: &NoteEdit, scatter_cents: f64, ramp: bool) -> Vec<f64> {
    let sung = &f0[note.frames()];
    let voiced: Vec<f64> = sung.iter().map(|&hz| if hz > 0.0 { hz_to_midi(hz) } else { note.pitch }).collect();
    let slow = smooth(&voiced);
    let length = sung.len();
    sung.iter()
        .enumerate()
        .map(|(index, &hz)| {
            if hz <= 0.0 {
                return 0.0;
            }
            let drift = slow[index] - note.pitch;
            let vibrato = voiced[index] - slow[index];
            let target = note.pitch + edit.shift + scatter_cents / 100.0 + drift * edit.drift + vibrato * edit.vibrato;
            let amount = if ramp { ((index.min(length - 1 - index) + 1) as f64 / (EDGE_FRAMES + 1) as f64).min(1.0) } else { 1.0 };
            midi_to_hz(voiced[index] + (target - voiced[index]) * amount)
        })
        .collect()
}

fn render_note(source: &Source, note: &Note, edit: &NoteEdit, scatter: (f64, f64), lead: bool) -> Segment {
    let frames = note.frames();
    let times: Vec<f64> = frames.clone().map(|frame| frame as f64 * FRAME_SECONDS).collect();
    // WORLD reads only the audio around each frame (CheapTrick 3 periods, D4C 4 of the 71 Hz floor, ≈ 56 ms),
    // so it gets this note plus 150 ms each side, converted to f64 here instead of holding the take twice.
    let margin = (ANALYSIS_MARGIN_SECONDS * source.rate as f64) as usize;
    let from = (sample_at(note.start, source.rate) as usize).saturating_sub(margin).min(source.samples.len());
    let to = (sample_at(note.end, source.rate) as usize + margin).min(source.samples.len());
    let window: Vec<f64> = source.samples[from..to].iter().map(|&x| x as f64).collect();
    let offset = from as f64 / source.rate as f64;
    let times: Vec<f64> = times.iter().map(|time| time - offset).collect();
    let mut analysis = world::envelopes(&window, source.rate, &times, source.f0[frames.clone()].to_vec());
    let formant = edit.formant_cents.clamp(-crate::session::FORMANT_LIMIT_CENTS, crate::session::FORMANT_LIMIT_CENTS);
    world::shift_formants(&mut analysis.spectrogram, formant);
    world::shift_formants(&mut analysis.aperiodicity, formant);
    let f0 = edited_f0(&source.f0, note, edit, scatter.1, lead);
    let length = (sample_at(note.end, source.rate) - sample_at(note.start, source.rate)) as usize;
    let output = world::synthesise(&analysis, &f0, length);
    let gain = 10f64.powf(edit.gain_db / 20.0);
    let shape = envelope(length, (FADE_SECONDS * source.rate as f64) as usize);
    let samples = output.iter().enumerate().map(|(index, &x)| (x * gain) as f32 * shape(index)).collect();
    let shift = ((edit.time_ms + scatter.0) / 1000.0 * source.rate as f64).round() as i64;
    Segment { offset: sample_at(note.start, source.rate) + shift, samples }
}

/// Whether `note` lies inside the take (a session from another take, or a damaged one, may not).
fn fits(source: &Source, note: &Note) -> bool {
    note.start < note.end && note.end <= source.f0.len()
}

pub(crate) fn cache_key(note: &Note, edit: &NoteEdit, scatter: (f64, f64), lead: bool) -> u64 {
    let mut hasher = DefaultHasher::new();
    (note.start, note.end, note.pitch.to_bits(), lead).hash(&mut hasher);
    for value in [edit.shift, edit.drift, edit.vibrato, edit.formant_cents, edit.gain_db, edit.time_ms, scatter.0, scatter.1] {
        value.to_bits().hash(&mut hasher);
    }
    hasher.finish()
}

/// Left and right gains: centre is unity on both sides, so the lead plays at the take's own level.
fn balance(pan: f64) -> (f32, f32) {
    ((1.0 - pan).min(1.0) as f32, (1.0 + pan).min(1.0) as f32)
}

impl Renderer {
    /// The mixed session. `take` is the original audio, `start` its timeline position.
    pub fn mix(&mut self, source: &Source, take: &[f32], start: i64, session: &Session) -> Mix {
        self.render_missing(source, session);
        let mut used = HashMap::new();
        let mut left = vec![0.0f32; take.len()];
        let mut right = vec![0.0f32; take.len()];
        for (index, voice) in session.voices.iter().enumerate() {
            if !session.audible(index) {
                continue;
            }
            let lead = index == 0;
            let mono = self.voice(source, take, voice, lead, &mut used);
            let (gain_left, gain_right) = balance(voice.pan);
            let level = 10f64.powf(voice.level_db / 20.0) as f32;
            if mono.len() > left.len() {
                left.resize(mono.len(), 0.0);
                right.resize(mono.len(), 0.0);
            }
            for (index, sample) in mono.iter().enumerate() {
                left[index] += sample * level * gain_left;
                right[index] += sample * level * gain_right;
            }
        }
        self.cache = used;
        // WORLD on odd input must never send NaN or infinity to the host.
        for sample in left.iter_mut().chain(right.iter_mut()) {
            if !sample.is_finite() {
                *sample = 0.0;
            }
        }
        Mix { start, rate: source.rate, left, right, original: Arc::default() }
    }

    /// Every note the session needs that isn't cached, rendered on all cores (each note is independent).
    fn render_missing(&mut self, source: &Source, session: &Session) {
        let mut jobs: Vec<Job> = Vec::new();
        for (index, voice) in session.voices.iter().enumerate() {
            if !session.audible(index) {
                continue;
            }
            let lead = index == 0;
            for (note_index, voice_note) in voice.notes.iter().enumerate() {
                let (edit, scatter) = (voice.sung_edit(note_index), voice.scatter(note_index));
                if (lead && edit.is_unchanged() && scatter == (0.0, 0.0)) || !fits(source, &voice_note.note) {
                    continue;
                }
                let key = cache_key(&voice_note.note, &edit, scatter, lead);
                if !self.cache.contains_key(&key) && !jobs.iter().any(|(k, ..)| *k == key) {
                    jobs.push((key, &voice_note.note, edit, scatter, lead));
                }
            }
        }
        if jobs.is_empty() {
            return;
        }
        let threads = std::thread::available_parallelism().map_or(1, |count| count.get()).min(jobs.len());
        let chunk = jobs.len().div_ceil(threads);
        let rendered: Vec<(u64, Segment)> = std::thread::scope(|scope| {
            let workers: Vec<_> = jobs
                .chunks(chunk)
                .map(|part| {
                    scope.spawn(move || {
                        part.iter().map(|&(key, note, edit, scatter, lead)| (key, render_note(source, note, &edit, scatter, lead))).collect::<Vec<_>>()
                    })
                })
                .collect();
            workers.into_iter().flat_map(|worker| worker.join().expect("note render")).collect()
        });
        for (key, segment) in rendered {
            self.cache.insert(key, Arc::new(segment));
        }
    }

    /// One voice in mono: the lead starts from the take, a harmony from silence.
    fn voice(&mut self, source: &Source, take: &[f32], voice: &Voice, lead: bool, used: &mut HashMap<u64, Arc<Segment>>) -> Vec<f32> {
        let mut output = if lead { take.to_vec() } else { vec![0.0; take.len()] };
        for (index, voice_note) in voice.notes.iter().enumerate() {
            let (edit, scatter) = (voice.sung_edit(index), voice.scatter(index));
            if (lead && edit.is_unchanged() && scatter == (0.0, 0.0)) || !fits(source, &voice_note.note) {
                continue;
            }
            let key = cache_key(&voice_note.note, &edit, scatter, lead);
            let segment = self
                .cache
                .get(&key)
                .cloned()
                .unwrap_or_else(|| Arc::new(render_note(source, &voice_note.note, &edit, scatter, lead)));
            if lead {
                // Fade the original out where the rendered note fades in.
                let from = sample_at(voice_note.note.start, source.rate) as usize;
                let length = (sample_at(voice_note.note.end, source.rate) as usize).min(output.len()) - from;
                let shape = envelope(length, (FADE_SECONDS * source.rate as f64) as usize);
                for (index, sample) in output[from..from + length].iter_mut().enumerate() {
                    *sample *= 1.0 - shape(index);
                }
            }
            let end = segment.offset + segment.samples.len() as i64;
            if end > output.len() as i64 {
                output.resize(end as usize, 0.0);
            }
            for (index, &sample) in segment.samples.iter().enumerate() {
                if let Ok(position) = usize::try_from(segment.offset + index as i64) {
                    output[position] += sample;
                }
            }
            used.insert(key, segment);
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::tests::{RATE, analyse, sung};
    use crate::session::Session;

    fn source(samples: &[f32]) -> Source {
        let input: Vec<f64> = samples.iter().map(|&x| x as f64).collect();
        let f0 = crate::notes::pitch_curve(&input, RATE);
        Source { samples: Arc::new(samples.to_vec()), rate: RATE, f0 }
    }

    fn median_midi(samples: &[f32], note: &Note) -> f64 {
        let input: Vec<f64> = samples.iter().map(|&x| x as f64).collect();
        let (f0, _) = world::pitch(&input, RATE);
        let mut pitches: Vec<f64> = f0[note.start + 10..note.end - 10].iter().filter(|&&hz| hz > 0.0).map(|&hz| hz_to_midi(hz)).collect();
        pitches.sort_by(f64::total_cmp);
        pitches[pitches.len() / 2]
    }

    #[test]
    fn unedited_session_plays_the_take_exactly() {
        let take = sung(&[(57.0, 0.6), (60.0, 0.6)]);
        let notes = analyse(&take);
        let mix = Renderer::default().mix(&source(&take), &take, 1000, &Session::from_notes(&notes));
        assert_eq!(mix.left, take);
        assert_eq!(mix.right, take);
        assert_eq!(mix.at(1000, false), Some((take[0], take[0])));
    }

    #[test]
    fn a_shifted_note_lands_on_its_new_pitch_and_leaves_the_next_note_alone() {
        let take = sung(&[(57.0, 0.6), (60.0, 0.6)]);
        let notes = analyse(&take);
        let mut session = Session::from_notes(&notes);
        session.voices[0].notes[0].edit.shift = 3.0;
        let mut renderer = Renderer::default();
        let mix = renderer.mix(&source(&take), &take, 0, &session);
        assert!((median_midi(&mix.left, &notes[0]) - 60.0).abs() < 0.1, "{}", median_midi(&mix.left, &notes[0]));
        // The second note is untouched audio, except the 20 ms crossfade at the first note's end.
        let second = sample_at(notes[1].start, RATE) as usize + 2_000;
        assert_eq!(&mix.left[second..second + 4_000], &take[second..second + 4_000]);
        assert_eq!(renderer.cache.len(), 1, "one rendered note cached");
    }

    #[test]
    fn harmony_voice_sings_a_third_above_quieter_and_panned() {
        let take = sung(&[(57.0, 0.8)]);
        let notes = analyse(&take);
        let mut session = Session::from_notes(&notes);
        session.key = crate::key::Key { tonic: 9, scale: crate::key::Scale::Minor };
        let harmony = session.add_harmony("3rd above", 2, 0, &[]);
        session.voices[0].muted = true;
        session.voices[harmony].pan = 1.0;
        session.voices[harmony].loosen = 0.0;
        let mix = Renderer::default().mix(&source(&take), &take, 0, &session);
        assert!((median_midi(&mix.right, &notes[0]) - 60.0).abs() < 0.1);
        assert!(mix.left.iter().all(|&x| x == 0.0), "panned hard right");
        let level = |x: &[f32]| 10.0 * (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).log10();
        let drop = level(&mix.right) - level(&take);
        assert!((drop - crate::session::DEFAULT_HARMONY_LEVEL_DB).abs() < 1.0, "{drop:.2} dB");
    }

    #[test]
    fn formant_shift_moves_the_envelope_not_the_pitch() {
        let mut rows = vec![vec![0.0, 1.0, 2.0, 3.0, 4.0]];
        world::shift_formants(&mut rows, 1200.0);
        // An octave up: bin 2 reads what bin 1 had.
        assert_eq!(rows[0], [0.0, 0.5, 1.0, 1.5, 2.0]);
    }
}
