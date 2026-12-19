//! Loading a sung take from a WAV file instead of capturing it. Two ways in: LOAD WAV… in the editor (the take
//! starts at REAPER's play cursor), and the REAPER script `reaper/Polish Pitch - edit clip.lua`, which writes a
//! request file naming the clicked clip and opens a Polish Pitch window; the first open window claims it.

use crate::take::{Grid, Take};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// A request older than this is left over (no window opened to claim it) and is thrown away.
const REQUEST_EXPIRES: Duration = Duration::from_secs(30);
const REQUEST_FILE: &str = "pitch-load.json";

/// Which part of which file to load, and where it sits on the song timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub path: PathBuf,
    /// Song time of the clip's start in seconds; `None` puts it at the host's play cursor.
    #[serde(default)]
    pub position: Option<f64>,
    /// Where in the file the clip starts, in seconds.
    #[serde(default)]
    pub offset: f64,
    /// How much of the file the clip plays, in seconds; `None` reads to the end.
    #[serde(default)]
    pub length: Option<f64>,
    /// Quarter notes per minute and quarter-note position at the clip's start, for QUANTIZE TIME.
    #[serde(default)]
    pub tempo: Option<f64>,
    #[serde(default)]
    pub beats: Option<f64>,
}

/// `~/.local/share/polish/pitch-load.json` on Linux; the REAPER script writes the same path.
pub fn request_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "polish").map(|dirs| dirs.data_dir().join(REQUEST_FILE))
}

/// Takes the waiting request, if there is a fresh one. Renaming first means two open windows can't both load it.
pub fn claim_request(path: &Path, now: SystemTime) -> Option<Result<Request, String>> {
    let claimed = path.with_extension(format!("claimed-{}", std::process::id()));
    std::fs::rename(path, &claimed).ok()?;
    let fresh = std::fs::metadata(&claimed)
        .and_then(|metadata| metadata.modified())
        .is_ok_and(|modified| now.duration_since(modified).unwrap_or_default() < REQUEST_EXPIRES);
    let text = std::fs::read_to_string(&claimed);
    let _ = std::fs::remove_file(&claimed);
    if !fresh {
        return None;
    }
    Some(text.map_err(|error| error.to_string()).and_then(|text| serde_json::from_str(&text).map_err(|error| error.to_string())))
}

/// The clip as a mono take at the file's rate, placed at `position` seconds, and its tempo grid if known.
pub fn read_take(request: &Request, position: f64) -> Result<(Take, Option<Grid>), String> {
    let mut reader = hound::WavReader::open(&request.path).map_err(|error| format!("{} ({error}); Polish Pitch reads WAV files", request.path.display()))?;
    let spec = reader.spec();
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>(),
        hound::SampleFormat::Int => {
            let full_scale = (1_i64 << (spec.bits_per_sample - 1)) as f32;
            reader.samples::<i32>().map(|sample| sample.map(|value| value as f32 / full_scale)).collect()
        }
    }
    .map_err(|error| error.to_string())?;
    let channels = usize::from(spec.channels.max(1));
    let mono = interleaved.chunks(channels).map(|frame| frame.iter().sum::<f32>() / channels as f32);
    let rate = spec.sample_rate;
    let skip = (request.offset.max(0.0) * rate as f64).round() as usize;
    let take = request.length.map_or(usize::MAX, |seconds| (seconds.max(0.0) * rate as f64).round() as usize);
    let samples: Vec<f32> = mono.skip(skip).take(take).collect();
    if samples.is_empty() {
        return Err(format!("{} has no audio in the clip's range", request.path.display()));
    }
    let start = (position * rate as f64).round() as i64;
    let grid = request.tempo.zip(request.beats).filter(|(tempo, _)| *tempo > 0.0).map(|(tempo, beats)| Grid::constant(tempo, beats));
    Ok((Take { start, rate, samples }, grid))
}

/// The loudest sample in each of `count` equal stretches, for drawing a waveform.
pub fn peaks(samples: &[f32], count: usize) -> Vec<f32> {
    let stretch = samples.len().div_ceil(count.max(1)).max(1);
    samples.chunks(stretch).map(|chunk| chunk.iter().fold(0.0_f32, |peak, sample| peak.max(sample.abs()))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_wav(path: &Path, rate: u32, frames: &[[i16; 2]]) {
        let spec = hound::WavSpec { channels: 2, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for frame in frames {
            writer.write_sample(frame[0]).unwrap();
            writer.write_sample(frame[1]).unwrap();
        }
        writer.finalize().unwrap();
    }

    #[test]
    fn a_clip_becomes_a_mono_take_at_its_song_position() {
        let folder = std::env::temp_dir().join(format!("polish-pitch-import-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("voice.wav");
        // 10 frames at 10 Hz: left counts up, right is silent, so mono is half the left.
        let frames: Vec<[i16; 2]> = (0..10).map(|index| [index * 1000, 0]).collect();
        write_wav(&path, 10, &frames);
        let request = Request { path, position: Some(2.0), offset: 0.3, length: Some(0.4), tempo: Some(120.0), beats: Some(4.0) };
        let (take, grid) = read_take(&request, 2.0).unwrap();
        assert_eq!((take.start, take.rate, take.samples.len()), (20, 10, 4));
        assert!((take.samples[0] - 1500.0 / 32768.0).abs() < 1e-6, "{}", take.samples[0]);
        assert_eq!(grid, Some(Grid::constant(120.0, 4.0)));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn peaks_keep_the_loudest_sample_of_each_stretch() {
        assert_eq!(peaks(&[0.1, -0.5, 0.2, 0.3, -0.1], 2), vec![0.5, 0.3]);
    }

    #[test]
    fn a_request_is_claimed_once_and_only_while_fresh() {
        let folder = std::env::temp_dir().join(format!("polish-pitch-claim-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(REQUEST_FILE);
        let request = Request { path: "/x.wav".into(), position: Some(1.5), offset: 0.0, length: None, tempo: None, beats: None };
        std::fs::write(&path, serde_json::to_string(&request).unwrap()).unwrap();
        assert_eq!(claim_request(&path, SystemTime::now()), Some(Ok(request.clone())));
        assert_eq!(claim_request(&path, SystemTime::now()), None, "claimed twice");
        std::fs::write(&path, serde_json::to_string(&request).unwrap()).unwrap();
        assert_eq!(claim_request(&path, SystemTime::now() + REQUEST_EXPIRES * 2), None, "a stale request loaded");
        assert!(!path.exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
