//! Reference library: analysed reference tracks saved as small JSON files (no audio), shared by
//! Polish Mastering and Polish Analyzer, so a reference imported in either shows up in both.
//!
//! Lives in `~/.local/share/polish/references/` on Linux. Importing decodes the file (any format
//! symphonia supports), resamples to 44.1 kHz and stores Matchering's analysis of it.

use crate::match_eq::{ReferenceAnalysis, resample_to_internal};
use crate::matchering::Stereo;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::path::{Path, PathBuf};

const FILE_EXTENSION: &str = "json";

#[derive(Serialize, Deserialize)]
pub struct LibraryEntry {
    pub name: String,
    /// Where the audio came from, for reference playback later; the analysis never needs it.
    pub source_path: Option<PathBuf>,
    pub analysis: ReferenceAnalysis,
}

pub fn directory() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "polish").map(|dirs| dirs.data_dir().join("references"))
}

/// Entry names, sorted.
pub fn list() -> Vec<String> {
    let Some(directory) = directory() else {
        return Vec::new();
    };
    let Ok(files) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut names: Vec<String> = files
        .filter_map(|file| file.ok().map(|file| file.path()))
        .filter(|path| path.extension().is_some_and(|extension| extension == FILE_EXTENSION))
        .filter_map(|path| path.file_stem().map(|stem| stem.to_string_lossy().into_owned()))
        .collect();
    names.sort();
    names
}

fn entry_path(name: &str) -> Result<PathBuf, String> {
    // Names come from saved projects; one with a path in it could reach files outside the library.
    if name.is_empty() || name.contains(['/', '\\']) || name.contains("..") {
        return Err(format!("{name}: not a reference library name"));
    }
    directory()
        .map(|directory| directory.join(format!("{name}.{FILE_EXTENSION}")))
        .ok_or_else(|| "no home directory for the reference library".to_owned())
}

pub fn load(name: &str) -> Result<LibraryEntry, String> {
    let path = entry_path(name)?;
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn remove(name: &str) -> Result<(), String> {
    let path = entry_path(name)?;
    std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))
}

fn save(entry: &LibraryEntry) -> Result<(), String> {
    let path = entry_path(&entry.name)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let text = serde_json::to_string(entry).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Decoded audio of a library entry (from the file it was imported from), with its sample rate
/// and loudness. Slow: call off the GUI and audio threads.
pub fn load_audio(name: &str) -> Result<(Stereo, f64, Option<f64>), String> {
    let entry = load(name)?;
    let path = entry.source_path.ok_or_else(|| format!("{name}: the original file is unknown"))?;
    let (audio, sample_rate) = decode(&path)?;
    Ok((audio, sample_rate, entry.analysis.integrated_lufs))
}

/// Decodes, analyses and saves `path`; returns the new entry's name. Slow: call off the GUI thread.
pub fn import(path: &Path) -> Result<String, String> {
    let (audio, sample_rate) = decode(path)?;
    let analysis = ReferenceAnalysis::analyze(&resample_to_internal(&audio, sample_rate));
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "reference".into());
    let existing = list();
    let name = (1..)
        .map(|n| if n == 1 { stem.clone() } else { format!("{stem} ({n})") })
        .find(|candidate| !existing.contains(candidate))
        .expect("an unused name always exists");
    save(&LibraryEntry {
        name: name.clone(),
        source_path: Some(path.to_path_buf()),
        analysis,
    })?;
    Ok(name)
}

/// Decodes any supported audio file to stereo f64 (mono is duplicated, extra channels dropped).
pub fn decode(path: &Path) -> Result<(Stereo, f64), String> {
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::errors::Error;
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let fail = |message: String| format!("{}: {message}", path.display());
    let file = File::open(path).map_err(|e| fail(e.to_string()))?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, stream, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| fail(e.to_string()))?;
    let track = format.default_track(TrackType::Audio).ok_or_else(|| fail("no audio track".into()))?;
    let track_id = track.id;
    let parameters = track
        .codec_params
        .as_ref()
        .and_then(|parameters| parameters.audio())
        .ok_or_else(|| fail("unsupported codec".into()))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(parameters, &AudioDecoderOptions::default())
        .map_err(|e| fail(e.to_string()))?;

    let mut audio = Stereo {
        left: Vec::new(),
        right: Vec::new(),
    };
    let mut sample_rate = 0;
    let mut interleaved: Vec<f32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            // Some streams (FLAC without a sample count, truncated files) end with an EOF error.
            Err(Error::IoError(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(error) => return Err(fail(error.to_string())),
        };
        if packet.track_id != track_id {
            continue;
        }
        let buffer = match decoder.decode(&packet) {
            Ok(buffer) => buffer,
            Err(Error::DecodeError(_)) => continue,
            Err(error) => return Err(fail(error.to_string())),
        };
        sample_rate = buffer.spec().rate();
        let channels = buffer.spec().channels().count().max(1);
        interleaved.resize(buffer.samples_interleaved(), 0.0);
        buffer.copy_to_slice_interleaved(&mut interleaved);
        for frame in interleaved.chunks_exact(channels) {
            let left = frame[0] as f64;
            let right = frame.get(1).map_or(left, |&right| right as f64);
            audio.left.push(left);
            audio.right.push(right);
        }
    }
    if audio.left.is_empty() || sample_rate == 0 {
        return Err(fail("no audio decoded".into()));
    }
    Ok((audio, sample_rate as f64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_with_a_path_in_it_is_rejected() {
        for name in ["../x", "a/b", "a\\b", "..", ""] {
            assert!(entry_path(name).is_err(), "{name:?} was accepted");
            assert!(remove(name).is_err());
        }
    }

    #[test]
    fn decodes_a_48k_mono_wav_to_stereo() {
        let path = std::env::temp_dir().join(format!("polish-decode-test-{}.wav", std::process::id()));
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        for n in 0..4_800 {
            writer.write_sample(((n as f32 * 0.1).sin() * 16_000.0) as i16).unwrap();
        }
        writer.finalize().unwrap();

        let (audio, sample_rate) = decode(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(sample_rate, 48_000.0);
        assert_eq!(audio.left.len(), 4_800);
        assert_eq!(audio.left, audio.right);
        assert!((audio.left[10] - (1.0f64).sin() * 16_000.0 / 32_768.0).abs() < 1e-3);
    }
}
