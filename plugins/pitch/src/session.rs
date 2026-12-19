//! What the user made from the take, saved in the project: the key, the voices and every note's edits.
//! Notes refer to frames of the take, so a harmony voice is the lead's notes with other edits.

use crate::key::Key;
use crate::notes::Note;
use serde::{Deserialize, Serialize};

/// Loosen at 100 %: 40 ms timing and 10.7 cents pitch scatter (standard deviations), so the default 75 % is
/// the research default of 30 ms and 8 cents (`harmony.md` §5: 30 ms in 20–40, 8 cents in 5–14).
pub const LOOSEN_FULL_TIMING_MS: f64 = 40.0;
pub const LOOSEN_FULL_PITCH_CENTS: f64 = 8.0 / DEFAULT_HARMONY_LOOSEN;
pub const DEFAULT_HARMONY_LOOSEN: f64 = 0.75;
/// Harmonies start under the lead: doubles sit 3–10 dB below (practice, `harmony.md` §2b); the middle.
pub const DEFAULT_HARMONY_LEVEL_DB: f64 = -6.0;
/// Formant shifts never go beyond ±600 cents (Harmonizer+ range, `harmony.md` §2c).
pub const FORMANT_LIMIT_CENTS: f64 = 600.0;
/// Loosen also varies a voice's vibrato depth by up to ±30 % at the default 75 % (`harmony.md` §5).
const LOOSEN_VIBRATO_SPREAD: f64 = 0.30 / DEFAULT_HARMONY_LOOSEN;
/// QUANTIZE TIME's grid: 1/16 notes.
const QUANTIZE_GRID_BEATS: f64 = 0.25;
/// Onsets closer to the grid than the timing JND stay: 6 ms for gaps under 240 ms, 2.5 % of the gap above
/// (Friberg & Sundberg 1995, JASA 98(5), one displaced tone in an isochronous sequence).
const TIMING_JND_SECONDS: f64 = 0.006;
const TIMING_JND_FRACTION: f64 = 0.025;
const TIMING_JND_ABOVE_SECONDS: f64 = 0.240;
/// Neither timing nor pitch scatter goes past twice its standard deviation.
const SCATTER_CLAMP: f64 = 2.0;
/// Hard cap for pitch scatter: the measured choir mean (`harmony.md` §5).
const PITCH_SCATTER_CAP_CENTS: f64 = 20.0;

/// One note's changes. The default changes nothing. Missing fields load as their default, so projects saved
/// before a field existed still open.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoteEdit {
    /// Semitones added to the note's centre.
    pub shift: f64,
    /// How much of the note's slow pitch drift and of its vibrato stays (1 = as sung).
    pub drift: f64,
    pub vibrato: f64,
    pub formant_cents: f64,
    pub gain_db: f64,
    pub time_ms: f64,
}

impl Default for NoteEdit {
    fn default() -> Self {
        NoteEdit { shift: 0.0, drift: 1.0, vibrato: 1.0, formant_cents: 0.0, gain_db: 0.0, time_ms: 0.0 }
    }
}

impl NoteEdit {
    pub fn is_unchanged(&self) -> bool {
        *self == NoteEdit::default()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoiceNote {
    pub note: Note,
    pub edit: NoteEdit,
}

impl VoiceNote {
    /// The pitch the note now sings (MIDI).
    pub fn pitch(&self) -> f64 {
        self.note.pitch + self.edit.shift
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Voice {
    pub name: String,
    /// Index into the editor's voice colours.
    pub color: usize,
    pub muted: bool,
    pub solo: bool,
    pub level_db: f64,
    /// −1 left … +1 right.
    pub pan: f64,
    /// 0…1, see LOOSEN_FULL_*.
    pub loosen: f64,
    /// Seeds this voice's Loosen scatter, so it stays the same between renders and sessions.
    pub seed: u64,
    pub notes: Vec<VoiceNote>,
}

impl Voice {
    pub fn lead(notes: &[Note]) -> Voice {
        Voice {
            name: "Lead".into(),
            color: 0,
            muted: false,
            solo: false,
            level_db: 0.0,
            pan: 0.0,
            loosen: 0.0,
            seed: 1,
            notes: notes.iter().map(|note| VoiceNote { note: note.clone(), edit: NoteEdit::default() }).collect(),
        }
    }

    /// How deep this voice's vibrato is next to the take's: one draw per voice, within ±30 % × loosen / 75 %.
    pub fn vibrato_depth(&self) -> f64 {
        if self.loosen <= 0.0 {
            return 1.0;
        }
        let mut random = Random(self.seed.wrapping_mul(0xD1B5_4A32_D192_ED03));
        1.0 + (2.0 * random.next() - 1.0) * LOOSEN_VIBRATO_SPREAD * self.loosen
    }

    /// Note `index`'s edit as the voice sings it: its vibrato scaled by [`Voice::vibrato_depth`].
    pub fn sung_edit(&self, index: usize) -> NoteEdit {
        let edit = self.notes[index].edit;
        NoteEdit { vibrato: edit.vibrato * self.vibrato_depth(), ..edit }
    }

    /// Loosen's timing (ms) and pitch (cents) offsets for note `index`: Gaussian, fixed by the seed.
    pub fn scatter(&self, index: usize) -> (f64, f64) {
        if self.loosen <= 0.0 {
            return (0.0, 0.0);
        }
        let mut random = Random(self.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (index as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9));
        let timing_sd = self.loosen * LOOSEN_FULL_TIMING_MS;
        let pitch_sd = self.loosen * LOOSEN_FULL_PITCH_CENTS;
        let timing = (random.gaussian() * timing_sd).clamp(-SCATTER_CLAMP * timing_sd, SCATTER_CLAMP * timing_sd);
        let pitch = (random.gaussian() * pitch_sd).clamp(-SCATTER_CLAMP * pitch_sd, SCATTER_CLAMP * pitch_sd);
        (timing, pitch.clamp(-PITCH_SCATTER_CAP_CENTS, PITCH_SCATTER_CAP_CENTS))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    /// The key harmonies and snapping follow; found from the notes, changeable.
    pub key: Key,
    /// `voices[0]` is the lead: the take itself, with its edited notes replaced.
    pub voices: Vec<Voice>,
}

impl Session {
    pub fn from_notes(notes: &[Note]) -> Session {
        Session { key: crate::key::find_key(notes), voices: vec![Voice::lead(notes)] }
    }

    /// Which voices sound: all unmuted ones, or only the soloed ones if any is soloed.
    pub fn audible(&self, index: usize) -> bool {
        let any_solo = self.voices.iter().any(|voice| voice.solo);
        let voice = &self.voices[index];
        if any_solo { voice.solo } else { !voice.muted }
    }

    /// A new voice a diatonic interval (`steps` scale steps) from the notes `selected` of voice `from`
    /// (all its notes if empty). Its edits keep the source's other changes.
    pub fn add_harmony(&mut self, name: &str, steps: i64, from: usize, selected: &[usize]) -> usize {
        let source = &self.voices[from];
        let key = self.key;
        let notes = source
            .notes
            .iter()
            .enumerate()
            .filter(|(index, _)| selected.is_empty() || selected.contains(index))
            .map(|(_, voice_note)| {
                let sung = voice_note.pitch();
                let target = key.step(sung, steps) as f64;
                // Keep how far off the sung note was from its scale note, so the harmony moves with it.
                let off = sung - key.nearest(sung) as f64;
                VoiceNote { note: voice_note.note.clone(), edit: NoteEdit { shift: voice_note.edit.shift + target + off - sung, ..voice_note.edit } }
            })
            .collect();
        let seed = self.voices.iter().map(|voice| voice.seed).max().unwrap_or(0) + 1;
        self.voices.push(Voice {
            name: name.into(),
            color: self.voices.len(),
            muted: false,
            solo: false,
            level_db: DEFAULT_HARMONY_LEVEL_DB,
            pan: 0.0,
            loosen: DEFAULT_HARMONY_LOOSEN,
            seed,
            notes,
        });
        self.voices.len() - 1
    }

    /// Moves notes `selected` of voice `index` (all if empty) to the pitch `target` gives for their sung
    /// pitch, when they are further off than `tolerance` semitones. Drift and vibrato stay (FIX TUNING).
    pub fn fix_tuning(&mut self, index: usize, selected: &[usize], tolerance: f64, target: impl Fn(f64) -> f64) {
        for (note_index, voice_note) in self.voices[index].notes.iter_mut().enumerate() {
            if !selected.is_empty() && !selected.contains(&note_index) {
                continue;
            }
            let sung = voice_note.pitch();
            let goal = target(sung);
            if (goal - sung).abs() > tolerance {
                voice_note.edit.shift += goal - sung;
            }
        }
    }

    /// Moves the onsets of notes `selected` of voice `index` (all if empty) onto the nearest 1/16 note at
    /// `grid`'s tempo map, when they are further off than the timing JND (QUANTIZE TIME). Returns how many moved.
    pub fn quantize_time(&mut self, index: usize, selected: &[usize], grid: &crate::take::Grid) -> usize {
        let mut moved = 0;
        for (note_index, voice_note) in self.voices[index].notes.iter_mut().enumerate() {
            if !selected.is_empty() && !selected.contains(&note_index) {
                continue;
            }
            let onset = voice_note.note.start as f64 * crate::notes::FRAME_SECONDS + voice_note.edit.time_ms / 1000.0;
            let step = QUANTIZE_GRID_BEATS * 60.0 / grid.tempo_at(onset);
            let tolerance = if step < TIMING_JND_ABOVE_SECONDS { TIMING_JND_SECONDS } else { TIMING_JND_FRACTION * step };
            let target = (grid.beats_at(onset) / QUANTIZE_GRID_BEATS).round() * QUANTIZE_GRID_BEATS;
            let shift = grid.seconds_at(target) - onset;
            if shift.abs() > tolerance {
                voice_note.edit.time_ms += shift * 1000.0;
                moved += 1;
            }
        }
        moved
    }

    /// The take grew at the start by `frames`: every note moves with its audio.
    pub fn shift_frames(&mut self, frames: usize) {
        for voice_note in self.voices.iter_mut().flat_map(|voice| voice.notes.iter_mut()) {
            voice_note.note.start += frames;
            voice_note.note.end += frames;
        }
    }

    /// Frames `range` were sung again: the lead's notes there become `found` (unedited), harmony notes there
    /// go (their audio changed), and every note outside keeps its edits.
    pub fn replace_range(&mut self, range: std::ops::Range<usize>, found: &[Note]) {
        let overlaps = |note: &Note| note.start < range.end && note.end > range.start;
        for voice in &mut self.voices {
            voice.notes.retain(|voice_note| !overlaps(&voice_note.note));
        }
        let Some(lead) = self.voices.first_mut() else {
            return;
        };
        lead.notes.extend(found.iter().filter(|note| overlaps(note)).map(|note| VoiceNote { note: note.clone(), edit: NoteEdit::default() }));
        lead.notes.sort_by_key(|voice_note| voice_note.note.start);
    }

    /// A copy of the lead as a free voice to write a new melody on (+ VOICE).
    /// Pastes copied notes so the earliest starts at `at` (seconds from the take's start), into voice `voice`, or
    /// into a new voice when that is the lead (the lead is the take itself). Returns the voice and the pasted notes'
    /// indices there.
    pub fn paste(&mut self, voice: usize, copied: &[VoiceNote], at: f64) -> (usize, std::collections::BTreeSet<usize>) {
        let onset = |voice_note: &VoiceNote| voice_note.note.start as f64 * crate::notes::FRAME_SECONDS + voice_note.edit.time_ms / 1000.0;
        let earliest = copied.iter().map(onset).fold(f64::INFINITY, f64::min);
        let voice = if voice == 0 || voice >= self.voices.len() {
            let index = self.add_copy();
            self.voices[index].notes.clear();
            index
        } else {
            voice
        };
        let mut pasted: Vec<usize> = Vec::new();
        for copy in copied {
            let mut voice_note = copy.clone();
            voice_note.edit.time_ms += (at - earliest) * 1000.0;
            let notes = &mut self.voices[voice].notes;
            let index = notes.partition_point(|existing| existing.note.start <= voice_note.note.start);
            pasted.iter_mut().filter(|earlier| **earlier >= index).for_each(|earlier| *earlier += 1);
            notes.insert(index, voice_note);
            pasted.push(index);
        }
        (voice, pasted.into_iter().collect())
    }

    /// Duplicates notes `selected` of voice `voice` right after the last of them ends (into a new voice when that is
    /// the lead), as Ctrl+D does in a DAW. Returns where the copies went, as [`Session::paste`].
    pub fn duplicate(&mut self, voice: usize, selected: &std::collections::BTreeSet<usize>) -> Option<(usize, std::collections::BTreeSet<usize>)> {
        let notes: Vec<VoiceNote> = selected.iter().filter_map(|&index| self.voices.get(voice)?.notes.get(index).cloned()).collect();
        let end = notes.iter().map(|n| n.note.end as f64 * crate::notes::FRAME_SECONDS + n.edit.time_ms / 1000.0).reduce(f64::max)?;
        Some(self.paste(voice, &notes, end))
    }

    pub fn add_copy(&mut self) -> usize {
        let index = self.add_harmony("Voice", 0, 0, &[]);
        self.voices[index].name = format!("Voice {index}");
        index
    }
}

/// SplitMix64, enough for scatter.
struct Random(u64);

impl Random {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Box–Muller.
    fn gaussian(&mut self) -> f64 {
        let (u, v) = (self.next().max(1e-12), self.next());
        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key::{Key, Scale};

    #[test]
    fn pasted_notes_start_at_the_line_and_never_land_in_the_lead() {
        let mut session = session();
        let copied: Vec<VoiceNote> = session.voices[0].notes[1..].to_vec();
        // Notes at 0.5 s and 1.0 s pasted from the lead at 3 s: a new voice holds them at 3 s and 3.5 s.
        let (voice, pasted) = session.paste(0, &copied, 3.0);
        assert_eq!((voice, session.voices.len(), session.voices[0].notes.len()), (1, 2, 3));
        assert_eq!(pasted, std::collections::BTreeSet::from([0, 1]));
        let onsets: Vec<f64> = session.voices[1].notes.iter().map(|n| n.note.start as f64 * crate::notes::FRAME_SECONDS + n.edit.time_ms / 1000.0).collect();
        assert!((onsets[0] - 3.0).abs() < 1e-9 && (onsets[1] - 3.5).abs() < 1e-9, "{onsets:?}");
        // Pasting again into that voice adds to it and keeps both copies.
        let (again, pasted) = session.paste(1, &copied, 5.0);
        assert_eq!((again, session.voices[1].notes.len(), pasted.len()), (1, 4, 2));
    }

    #[test]
    fn duplicates_land_right_after_the_selection() {
        let mut session = session();
        session.add_copy();
        // Harmony notes at 0.5–0.9 s and 1.0–1.4 s duplicated: the copies start where the second one ends.
        let (voice, copies) = session.duplicate(1, &std::collections::BTreeSet::from([1, 2])).unwrap();
        assert_eq!((voice, session.voices[1].notes.len()), (1, 5));
        let first = copies.iter().map(|&i| &session.voices[1].notes[i]).map(|n| n.note.start as f64 * crate::notes::FRAME_SECONDS + n.edit.time_ms / 1000.0).fold(f64::INFINITY, f64::min);
        assert!((first - 1.4).abs() < 1e-9, "{first}");
        assert_eq!(session.duplicate(1, &std::collections::BTreeSet::new()), None);
    }

    fn session() -> Session {
        let notes: Vec<Note> = [64.1, 67.0, 69.0].iter().enumerate().map(|(i, &pitch)| Note { start: i * 100, end: i * 100 + 80, pitch }).collect();
        let mut session = Session::from_notes(&notes);
        session.key = Key { tonic: 4, scale: Scale::Minor };
        session
    }

    #[test]
    fn harmony_moves_each_note_along_the_scale_and_keeps_its_tuning() {
        let mut session = session();
        let index = session.add_harmony("3rd above", 2, 0, &[]);
        let pitches: Vec<f64> = session.voices[index].notes.iter().map(VoiceNote::pitch).collect();
        // E4 +10 c → G4 +10 c; G4 → B4; A4 → C5.
        let expected = [67.1, 71.0, 72.0];
        for (pitch, expected) in pitches.iter().zip(expected) {
            assert!((pitch - expected).abs() < 1e-9, "{pitches:?}");
        }
        assert_eq!(session.voices[index].level_db, DEFAULT_HARMONY_LEVEL_DB);
        // Only the selected notes.
        let one = session.add_harmony("5th", 4, 0, &[1]);
        assert_eq!(session.voices[one].notes.len(), 1);
        assert_eq!(session.voices[one].notes[0].pitch(), 74.0);
    }

    #[test]
    fn loosen_scatter_matches_the_research_defaults() {
        let mut session = session();
        let index = session.add_harmony("3rd above", 2, 0, &[]);
        let voice = &mut session.voices[index];
        voice.notes = (0..4000).map(|i| VoiceNote { note: Note { start: i, end: i + 1, pitch: 60.0 }, edit: NoteEdit::default() }).collect();
        let scatter: Vec<(f64, f64)> = (0..voice.notes.len()).map(|i| voice.scatter(i)).collect();
        let sd = |values: Vec<f64>| (values.iter().map(|v| v * v).sum::<f64>() / values.len() as f64).sqrt();
        let timing = sd(scatter.iter().map(|s| s.0).collect());
        let pitch = sd(scatter.iter().map(|s| s.1).collect());
        // Clamping at 2 SD trims about 5 % of the spread.
        assert!((timing - 30.0).abs() < 2.5, "timing SD {timing:.1} ms");
        assert!((pitch - 8.0).abs() < 0.7, "pitch SD {pitch:.2} cents");
        assert_eq!(voice.scatter(7), voice.scatter(7), "fixed by the seed");
        assert_eq!(session.voices[0].scatter(0), (0.0, 0.0), "the lead is not loosened");
        // Vibrato depth: one value per voice, within ±30 % at 75 %.
        let harmony = session.voices[index].clone();
        let depths: Vec<f64> = (1..200).map(|seed| Voice { seed, ..harmony.clone() }.vibrato_depth()).collect();
        assert!(depths.iter().all(|depth| (0.7..=1.3).contains(depth)));
        assert!(depths.iter().any(|depth| *depth < 0.8) && depths.iter().any(|depth| *depth > 1.2), "uses the range");
        assert_eq!(session.voices[0].vibrato_depth(), 1.0);
    }

    #[test]
    fn fix_tuning_moves_only_notes_outside_the_tolerance() {
        let mut session = session();
        session.voices[0].notes[1].note.pitch = 67.3;
        let key = session.key;
        session.fix_tuning(0, &[], 0.10, |pitch| key.nearest(pitch) as f64);
        let pitches: Vec<f64> = session.voices[0].notes.iter().map(VoiceNote::pitch).collect();
        // 64.1 is 10 cents off: left alone. 67.3 → 67.
        assert!((pitches[0] - 64.1).abs() < 1e-9 && (pitches[1] - 67.0).abs() < 1e-9 && pitches[2] == 69.0, "{pitches:?}");
    }

    #[test]
    fn quantize_time_moves_onsets_beyond_the_timing_jnd_onto_sixteenths() {
        // 120 bpm: 1/16 = 125 ms, so the JND is 6 ms. Onsets at 130 ms (5 ms late), 150 ms (25 ms late)
        // and 360 ms (15 ms early); the take starts on beat 0.
        let notes: Vec<Note> = [26, 30, 72].iter().map(|&start| Note { start, end: start + 20, pitch: 60.0 }).collect();
        let mut session = Session::from_notes(&notes);
        let moved = session.quantize_time(0, &[], &crate::take::Grid::constant(120.0, 0.0));
        let times: Vec<f64> = session.voices[0].notes.iter().map(|note| note.edit.time_ms).collect();
        assert_eq!(moved, 2);
        assert!(times[0] == 0.0 && (times[1] + 25.0).abs() < 1e-9 && (times[2] - 15.0).abs() < 1e-9, "{times:?}");
        // Slow songs: at 50 bpm a 1/16 is 300 ms, so the JND is 2.5 % = 7.5 ms.
        let mut slow = Session::from_notes(&[Note { start: 1, end: 30, pitch: 60.0 }]);
        assert_eq!(slow.quantize_time(0, &[], &crate::take::Grid::constant(50.0, 0.0)), 0, "5 ms off stays");
        // After a change from 120 to 60 bpm at 1 s (beat 2), 1/16 notes are 250 ms apart: 1.3 s → 1.25 s.
        let mut changing = Session::from_notes(&[Note { start: 260, end: 280, pitch: 60.0 }]);
        let grid = crate::take::Grid { changes: vec![crate::take::TempoChange { seconds: 1.0, beats: 2.0, tempo: 60.0 }], ..crate::take::Grid::constant(120.0, 0.0) };
        assert_eq!(changing.quantize_time(0, &[], &grid), 1);
        assert!((changing.voices[0].notes[0].edit.time_ms + 50.0).abs() < 1e-9, "{}", changing.voices[0].notes[0].edit.time_ms);
    }

    #[test]
    fn singing_a_stretch_again_keeps_edits_elsewhere() {
        let mut session = session();
        session.voices[0].notes[0].edit.shift = 1.0;
        session.voices[0].notes[2].edit.shift = -1.0;
        session.add_harmony("3rd", 2, 0, &[]);
        // Notes sit at frames 0–80, 100–180, 200–280. Frames 90–190 were sung again as one new note.
        session.replace_range(90..190, &[Note { start: 95, end: 185, pitch: 62.0 }, Note { start: 0, end: 80, pitch: 64.1 }]);
        let lead: Vec<(usize, f64)> = session.voices[0].notes.iter().map(|n| (n.note.start, n.edit.shift)).collect();
        assert_eq!(lead, [(0, 1.0), (95, 0.0), (200, -1.0)]);
        assert_eq!(session.voices[1].notes.len(), 2, "the harmony lost only its note in the new stretch");
        session.shift_frames(4);
        assert_eq!(session.voices[0].notes[1].note.start, 99);
    }

    #[test]
    fn sessions_round_trip_and_old_projects_still_load() {
        let mut session = session();
        session.add_harmony("3rd", 2, 0, &[]);
        session.voices[1].notes[0].edit.formant_cents = 150.0;
        let json = serde_json::to_string(&session).unwrap();
        assert_eq!(serde_json::from_str::<Session>(&json).unwrap(), session);
        // A note edit saved before `time_ms` and `drift` existed.
        let old: NoteEdit = serde_json::from_str(r#"{"shift":2.0,"vibrato":0.5,"formant_cents":0.0,"gain_db":-3.0}"#).unwrap();
        assert_eq!(old, NoteEdit { shift: 2.0, vibrato: 0.5, gain_db: -3.0, ..NoteEdit::default() });
        assert_eq!(serde_json::from_str::<Session>("{}").unwrap(), Session::default());
    }

    #[test]
    fn solo_overrides_mute() {
        let mut session = session();
        session.add_harmony("3rd", 2, 0, &[]);
        session.voices[1].muted = true;
        assert!(session.audible(0) && !session.audible(1));
        session.voices[1].solo = true;
        assert!(!session.audible(0) && session.audible(1));
    }
}
