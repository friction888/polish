//! The captured take: mono audio placed on the host timeline, and its sidecar file.
//! The audio lives in a WAV in Polish's data folder; the plugin state keeps only a [`TakeRef`]
//! (a 3-minute take is ~35 MB, too big for the project file).

use serde::{Deserialize, Serialize};
use crate::render::Mix;
use std::path::{Path, PathBuf};

/// One captured take on the host timeline.
pub struct Take {
    /// Timeline position of the first sample, in samples at `rate`.
    pub start: i64,
    pub rate: u32,
    pub samples: Vec<f32>,
}

impl Take {
    /// The sample at timeline position `position`, if the take covers it.
    pub fn at(&self, position: i64) -> Option<f32> {
        let index = usize::try_from(position - self.start).ok()?;
        self.samples.get(index).copied()
    }
}

/// The host's tempo map over the take: the tempo and beat position at its start, and every tempo change the
/// host reported while capturing (block by block, so changes land within one block).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    pub tempo: f64,
    pub start_beats: f64,
    #[serde(default)]
    pub changes: Vec<TempoChange>,
}

/// From `seconds` after the take's start the tempo is `tempo`, and that moment is at `beats`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TempoChange {
    pub seconds: f64,
    pub beats: f64,
    pub tempo: f64,
}

/// Tempo differences smaller than this are the host's rounding, not a change.
const TEMPO_CHANGE_BPM: f64 = 1e-3;

impl Grid {
    pub fn constant(tempo: f64, start_beats: f64) -> Grid {
        Grid { tempo, start_beats, changes: Vec::new() }
    }

    /// From what the host said once per captured block: (song position, beats, tempo). `start` is the take's
    /// first sample; blocks before it (a loop that jumped back) count too.
    pub fn from_blocks(blocks: &[(i64, f64, f64)], start: i64, rate: u32) -> Option<Grid> {
        let mut blocks: Vec<(i64, f64, f64)> = blocks.iter().copied().filter(|(_, beats, tempo)| beats.is_finite() && tempo.is_finite() && *tempo > 0.0).collect();
        blocks.sort_by_key(|block| block.0);
        let &(first_position, first_beats, first_tempo) = blocks.first()?;
        let seconds = |position: i64| (position - start) as f64 / rate as f64;
        let mut grid = Grid::constant(first_tempo, first_beats - seconds(first_position) * first_tempo / 60.0);
        let mut tempo = first_tempo;
        for &(position, beats, block_tempo) in &blocks[1..] {
            if (block_tempo - tempo).abs() > TEMPO_CHANGE_BPM {
                grid.changes.push(TempoChange { seconds: seconds(position), beats, tempo: block_tempo });
                tempo = block_tempo;
            }
        }
        Some(grid)
    }

    /// The segment in force at `seconds`: (seconds, beats, tempo) where it starts.
    fn segment_at_seconds(&self, seconds: f64) -> (f64, f64, f64) {
        let mut segment = (0.0, self.start_beats, self.tempo);
        for change in &self.changes {
            if change.seconds <= seconds {
                segment = (change.seconds, change.beats, change.tempo);
            }
        }
        segment
    }

    pub fn tempo_at(&self, seconds: f64) -> f64 {
        self.segment_at_seconds(seconds).2
    }

    pub fn beats_at(&self, seconds: f64) -> f64 {
        let (from, beats, tempo) = self.segment_at_seconds(seconds);
        beats + (seconds - from) * tempo / 60.0
    }

    pub fn seconds_at(&self, beats: f64) -> f64 {
        let mut segment = (0.0, self.start_beats, self.tempo);
        for change in &self.changes {
            if change.beats <= beats {
                segment = (change.seconds, change.beats, change.tempo);
            }
        }
        segment.0 + (beats - segment.1) * 60.0 / segment.2
    }

    /// The same map for a take that now starts `seconds` earlier.
    pub fn starting_earlier(&self, seconds: f64) -> Grid {
        Grid {
            tempo: self.tempo,
            start_beats: self.start_beats - seconds * self.tempo / 60.0,
            changes: self.changes.iter().map(|change| TempoChange { seconds: change.seconds + seconds, ..*change }).collect(),
        }
    }
}

/// What the plugin state saves about the take.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TakeRef {
    /// Sidecar file name without extension.
    pub id: String,
    pub start: i64,
    pub rate: u32,
    #[serde(default)]
    pub grid: Option<Grid>,
}

impl TakeRef {
    /// The take's timeline position in samples at `rate`.
    pub fn start_at(&self, rate: u32) -> i64 {
        (self.start as f64 * rate as f64 / self.rate as f64).round() as i64
    }
}

/// Collects samples by timeline position while the host plays. A loop or a jump back overwrites what
/// is there (the last pass wins); a jump forward leaves silence in the gap.
#[derive(Default)]
pub struct TakeBuilder {
    start: Option<i64>,
    samples: Vec<f32>,
}

impl TakeBuilder {
    pub fn write(&mut self, position: i64, sample: f32) {
        let start = *self.start.get_or_insert(position);
        if position < start {
            let missing = (start - position) as usize;
            self.samples.splice(0..0, std::iter::repeat_n(0.0, missing));
            self.start = Some(position);
        }
        let index = (position - self.start.unwrap()) as usize;
        if index >= self.samples.len() {
            self.samples.resize(index + 1, 0.0);
        }
        self.samples[index] = sample;
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    /// The finished take; the builder is empty again.
    pub fn finish(&mut self, rate: u32) -> Option<Take> {
        let start = self.start.take()?;
        Some(Take { start, rate, samples: std::mem::take(&mut self.samples) })
    }
}

/// The take resampled to `rate` (offline, high quality), its start moved to the same time.
pub fn at_rate(take: Take, rate: u32) -> Take {
    if take.rate == rate {
        return take;
    }
    let mono: Vec<f64> = take.samples.iter().map(|&sample| sample as f64).collect();
    let stereo = polish_dsp::matchering::Stereo { left: mono.clone(), right: mono };
    let resampled = polish_dsp::match_eq::resample(&stereo, take.rate as f64, rate as f64);
    let start = (take.start as f64 * rate as f64 / take.rate as f64).round() as i64;
    Take { start, rate, samples: resampled.left.into_iter().map(|sample| sample as f32).collect() }
}

/// Merged takes keep their old samples on a 10 ms grid (two 5 ms frames), which is a whole number of samples
/// at every common rate (441 at 44.1 kHz), so old notes keep their frames.
const MERGE_STEP_SECONDS: f64 = 0.010;
const FRAMES_PER_MERGE_STEP: usize = 2;

/// A take with `new` sung over it: `new` replaces what was there and may extend it either way. Returns the
/// merged take and how many frames the old take moved right (when `new` starts earlier).
pub fn merge(old: &Take, new: &Take) -> (Take, usize) {
    assert_eq!(old.rate, new.rate, "merge takes at one rate");
    let step = (MERGE_STEP_SECONDS * old.rate as f64).round() as i64;
    let steps_before = if new.start < old.start { (old.start - new.start + step - 1) / step } else { 0 };
    let start = old.start - steps_before * step;
    let mut builder = TakeBuilder::default();
    builder.write(start, 0.0);
    for (offset, &sample) in old.samples.iter().enumerate() {
        builder.write(old.start + offset as i64, sample);
    }
    for (offset, &sample) in new.samples.iter().enumerate() {
        builder.write(new.start + offset as i64, sample);
    }
    let merged = builder.finish(old.rate).expect("at least one sample");
    (merged, steps_before as usize * FRAMES_PER_MERGE_STEP)
}

/// Folder for sidecar files: `~/.local/share/polish/pitch-takes` on Linux.
// ponytail: CLAP doesn't tell a plugin where the project is, so takes can't sit next to it; a take
// orphaned by a deleted project stays here until a "clean up" button exists.
pub fn takes_folder() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "polish").map(|dirs| dirs.data_dir().join("pitch-takes"))
}

/// A new unique sidecar name: the time in nanoseconds plus the process id.
pub fn new_id() -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_nanos());
    format!("take-{nanos:x}-{:x}", std::process::id())
}

fn sidecar_path(folder: &Path, id: &str) -> PathBuf {
    folder.join(format!("{id}.wav"))
}

pub fn save(folder: &Path, id: &str, take: &Take) -> Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    let spec = hound::WavSpec { channels: 1, sample_rate: take.rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut writer = hound::WavWriter::create(sidecar_path(folder, id), spec).map_err(|error| error.to_string())?;
    for &sample in &take.samples {
        writer.write_sample(sample).map_err(|error| error.to_string())?;
    }
    writer.finalize().map_err(|error| error.to_string())
}

pub fn load(folder: &Path, reference: &TakeRef) -> Result<Take, String> {
    let mut reader = hound::WavReader::open(sidecar_path(folder, &reference.id)).map_err(|error| error.to_string())?;
    let samples = reader.samples::<f32>().collect::<Result<Vec<_>, _>>().map_err(|error| error.to_string())?;
    Ok(Take { start: reference.start, rate: reference.rate, samples })
}

/// Takes unused this long are offered for cleanup (CLEAN UP in the editor). No source; a cautious choice: a
/// project left alone for three months loses only the take file, and capturing again restores it.
pub const UNUSED_FOR: std::time::Duration = std::time::Duration::from_secs(90 * 24 * 60 * 60);
const TAKE_PREFIX: &str = "take-";

/// Marks a take as used now (its WAV's modification time), so cleanup leaves it alone.
pub fn touch(folder: &Path, id: &str) {
    if let Ok(file) = std::fs::File::options().append(true).open(sidecar_path(folder, id)) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
}

/// The take id a file of ours belongs to (`take-….wav`, `….f0`, `…-mix-….wav`); `None` for anything else.
fn owner(name: &str) -> Option<&str> {
    if !name.starts_with(TAKE_PREFIX) {
        return None;
    }
    let stem = name.strip_suffix(".wav").or_else(|| name.strip_suffix(".f0"))?;
    Some(stem.split("-mix-").next().unwrap_or(stem))
}

/// Files Polish Pitch wrote for takes other than `keep` whose take was last used before `now - unused_for`.
pub fn stale_files(folder: &Path, keep: &[&str], unused_for: std::time::Duration, now: std::time::SystemTime) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let last_used = |id: &str, fallback: &Path| {
        std::fs::metadata(sidecar_path(folder, id)).or_else(|_| std::fs::metadata(fallback)).and_then(|meta| meta.modified()).ok()
    };
    let mut stale: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let Some(id) = path.file_name().and_then(|name| name.to_str()).and_then(owner) else {
                return false;
            };
            !keep.contains(&id) && last_used(id, path).is_some_and(|used| now.duration_since(used).is_ok_and(|age| age > unused_for))
        })
        .collect();
    stale.sort();
    stale
}

/// The take's pitch per frame, as raw little-endian f64 (`<id>.f0`): Harvest takes ~0.15 s per second of
/// audio, too slow to redo every time a project opens.
pub fn save_f0(folder: &Path, id: &str, f0: &[f64]) -> Result<(), String> {
    let bytes: Vec<u8> = f0.iter().flat_map(|value| value.to_le_bytes()).collect();
    std::fs::write(folder.join(format!("{id}.f0")), bytes).map_err(|error| error.to_string())
}

pub fn load_f0(folder: &Path, id: &str) -> Result<Vec<f64>, String> {
    let bytes = std::fs::read(folder.join(format!("{id}.f0"))).map_err(|error| error.to_string())?;
    Ok(bytes.as_chunks::<8>().0.iter().map(|chunk| f64::from_le_bytes(*chunk)).collect())
}

fn mix_path(folder: &Path, id: &str, hash: u64) -> PathBuf {
    folder.join(format!("{id}-mix-{hash:016x}.wav"))
}

/// The rendered mix (`<id>-mix-<session hash>.wav`); older mixes of the same take are removed.
pub fn save_mix(folder: &Path, id: &str, hash: u64, mix: &Mix) -> Result<(), String> {
    let prefix = format!("{id}-mix-");
    for entry in std::fs::read_dir(folder).map_err(|error| error.to_string())?.flatten() {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let spec = hound::WavSpec { channels: 2, sample_rate: mix.rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut writer = hound::WavWriter::create(mix_path(folder, id, hash), spec).map_err(|error| error.to_string())?;
    for (&left, &right) in mix.left.iter().zip(&mix.right) {
        writer.write_sample(left).map_err(|error| error.to_string())?;
        writer.write_sample(right).map_err(|error| error.to_string())?;
    }
    writer.finalize().map_err(|error| error.to_string())
}

/// The saved mix for this session hash, if there is one at `rate`.
pub fn load_mix(folder: &Path, id: &str, hash: u64, start: i64, rate: u32) -> Result<Mix, String> {
    let mut reader = hound::WavReader::open(mix_path(folder, id, hash)).map_err(|error| error.to_string())?;
    if reader.spec().sample_rate != rate || reader.spec().channels != 2 {
        return Err("saved mix is at another rate".into());
    }
    let samples = reader.samples::<f32>().collect::<Result<Vec<_>, _>>().map_err(|error| error.to_string())?;
    let (left, right) = samples.as_chunks::<2>().0.iter().map(|&[left, right]| (left, right)).unzip();
    Ok(Mix { start, rate, left, right, original: Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_places_samples_by_position_and_overwrites_a_loop() {
        let mut builder = TakeBuilder::default();
        (100..104).for_each(|position| builder.write(position, 1.0));
        // Loop back over 101..103, then jump forward to 106 and back before the start to 98.
        (101..103).for_each(|position| builder.write(position, 2.0));
        builder.write(106, 3.0);
        builder.write(98, 4.0);
        let take = builder.finish(48_000).unwrap();
        assert_eq!(take.start, 98);
        assert_eq!(take.samples, [4.0, 0.0, 1.0, 2.0, 2.0, 1.0, 0.0, 0.0, 3.0]);
        assert_eq!((take.at(97), take.at(100), take.at(106), take.at(107)), (None, Some(1.0), Some(3.0), None));
        assert!(builder.is_empty());
    }

    #[test]
    fn resampling_keeps_a_tone_in_time() {
        use std::f64::consts::TAU;
        // A 440 Hz tone starting 1 s into the song at 48 kHz, played back at 44.1 kHz.
        let tone = |rate: f64, n: usize| (TAU * 440.0 * n as f64 / rate).sin() as f32 * 0.5;
        let take = Take { start: 48_000, rate: 48_000, samples: (0..48_000).map(|n| tone(48_000.0, n)).collect() };
        let resampled = at_rate(take, 44_100);
        assert_eq!((resampled.start, resampled.rate), (44_100, 44_100));
        assert!((resampled.samples.len() as i64 - 44_100).abs() < 50, "{} samples", resampled.samples.len());
        // Timing: the delay (in samples) that best lines the resampled tone up with the ideal one.
        let ideal = |n: usize, delay: f64| (TAU * 440.0 * (n as f64 - delay) / 44_100.0).sin() as f32 * 0.5;
        let error = |delay: f64| (2_000..40_000).map(|n| (resampled.samples[n] - ideal(n, delay)).powi(2)).sum::<f32>();
        let delay = (-200..=200).map(|step| step as f64 / 100.0).min_by(|a, b| error(*a).total_cmp(&error(*b))).unwrap();
        // Measured +0.5 samples (11 µs at 44.1 kHz), far below anything audible.
        assert!(delay.abs() <= 1.0, "{delay} samples late");
        // A one-block take survives a rate change too.
        let tiny = at_rate(Take { start: 0, rate: 48_000, samples: vec![0.1; 10] }, 44_100);
        assert!(tiny.samples.len() <= 12 && tiny.samples.iter().all(|x| x.is_finite()));
    }

    #[test]
    fn merging_a_new_capture_keeps_the_old_take_on_its_frames() {
        let old = Take { start: 48_000, rate: 48_000, samples: vec![1.0; 4_800] };
        // Sung again from 50 ms before the old start for 100 ms.
        let new = Take { start: 45_600, rate: 48_000, samples: vec![2.0; 4_800] };
        let (merged, shifted) = merge(&old, &new);
        // 50 ms earlier = five 10 ms steps = 10 frames: the old take now starts at index 2 400.
        assert_eq!((merged.start, shifted), (45_600, 10));
        assert_eq!((merged.at(45_600), merged.at(50_399), merged.at(50_400), merged.at(52_799), merged.at(52_800)), (Some(2.0), Some(2.0), Some(1.0), Some(1.0), None));
        // A capture inside the take changes only its stretch.
        let inside = Take { start: 49_000, rate: 48_000, samples: vec![3.0; 100] };
        let (merged, shifted) = merge(&old, &inside);
        assert_eq!((merged.start, shifted, merged.samples.len()), (48_000, 0, 4_800));
        assert_eq!((merged.at(48_999), merged.at(49_000), merged.at(49_100)), (Some(1.0), Some(3.0), Some(1.0)));
    }

    #[test]
    fn tempo_map_follows_a_change_while_capturing() {
        // 120 bpm for one second (blocks of 0.25 s), then 60 bpm; the take starts at song position 0.
        let rate = 48_000;
        let blocks: Vec<(i64, f64, f64)> =
            (0..8).map(|i| if i < 4 { (i * 12_000, i as f64 * 0.5, 120.0) } else { (i * 12_000, 2.0 + (i - 4) as f64 * 0.25, 60.0) }).collect();
        let grid = Grid::from_blocks(&blocks, 0, rate).unwrap();
        assert_eq!(grid.changes, [TempoChange { seconds: 1.0, beats: 2.0, tempo: 60.0 }]);
        assert_eq!((grid.beats_at(0.5), grid.beats_at(1.5), grid.tempo_at(1.5)), (1.0, 2.5, 60.0));
        assert_eq!((grid.seconds_at(1.0), grid.seconds_at(2.5)), (0.5, 1.5));
        // A take that now starts 0.5 s earlier: same beats at the same moments.
        let earlier = grid.starting_earlier(0.5);
        assert_eq!((earlier.beats_at(1.0), earlier.beats_at(2.0)), (1.0, 2.5));
        // Saved maps from before tempo changes were recorded still load.
        let old: Grid = serde_json::from_str(r#"{"tempo":120.0,"start_beats":0.0}"#).unwrap();
        assert_eq!(old, Grid::constant(120.0, 0.0));
    }

    #[test]
    fn cleanup_finds_only_our_old_files_and_never_the_kept_take() {
        let folder = std::env::temp_dir().join(new_id());
        std::fs::create_dir_all(&folder).unwrap();
        let now = std::time::SystemTime::now();
        let long_ago = now - UNUSED_FOR - std::time::Duration::from_secs(60);
        let write = |name: &str, modified: std::time::SystemTime| {
            let path = folder.join(name);
            std::fs::write(&path, b"x").unwrap();
            std::fs::File::options().append(true).open(&path).unwrap().set_modified(modified).unwrap();
        };
        // An old take with its pitch and mix, an old take that is still in use, a recent take, someone else's file.
        for name in ["take-old.wav", "take-old.f0", "take-old-mix-00ff.wav", "take-kept.wav", "take-kept.f0"] {
            write(name, long_ago);
        }
        write("take-new.wav", now);
        write("take-new.f0", long_ago); // last use counts by the take's WAV
        write("notes.txt", long_ago);
        let stale: Vec<String> = stale_files(&folder, &["take-kept"], UNUSED_FOR, now)
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(stale, ["take-old-mix-00ff.wav", "take-old.f0", "take-old.wav"]);
        // Using a take resets its age.
        touch(&folder, "take-old");
        assert!(stale_files(&folder, &[], UNUSED_FOR, now + std::time::Duration::from_secs(1)).iter().all(|path| !path.to_string_lossy().contains("take-old")));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn sidecar_round_trips() {
        let folder = std::env::temp_dir().join(new_id());
        let take = Take { start: -480, rate: 44_100, samples: vec![0.25, -0.5, 1.0] };
        let reference = TakeRef { id: new_id(), start: take.start, rate: take.rate, grid: None };
        save(&folder, &reference.id, &take).unwrap();
        let loaded = load(&folder, &reference).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!((loaded.start, loaded.rate, loaded.samples), (take.start, take.rate, take.samples));
    }
}
