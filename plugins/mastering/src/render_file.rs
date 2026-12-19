//! "Render file…": master an audio file offline with the current settings (works in the plugin and
//! the standalone app). The file is processed at its own sample rate, latency-compensated, and written
//! as 24-bit WAV or FLAC.

use crate::reference_library;
use polish_dsp::chain::{self, ChainSettings, Frame};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const OUTPUT_BITS: u16 = 24;
const AUDIO_EXTENSIONS: [&str; 8] = ["wav", "flac", "mp3", "ogg", "m4a", "aif", "aiff", "caf"];

/// Progress of a render, shared with the GUI.
#[derive(Default)]
pub struct RenderJob {
    running: AtomicBool,
    status: Mutex<String>,
}

impl RenderJob {
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    pub fn status(&self) -> String {
        self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    fn set_status(&self, status: impl Into<String>) {
        *self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = status.into();
    }

    /// Asks for an input and an output file, then renders on its own thread.
    pub fn start(self: &Arc<Self>, settings: ChainSettings) {
        if self.running.swap(true, Ordering::Relaxed) {
            return;
        }
        let job = self.clone();
        std::thread::spawn(move || {
            let result = pick_files().and_then(|(input, output)| {
                job.set_status(format!("Rendering {}…", file_name(&input)));
                let started = Instant::now();
                render(&input, &output, &settings)?;
                let rendered = format!("Rendered {} in {:.1} s", file_name(&output), started.elapsed().as_secs_f32());
                job.set_status(format!("{rendered} · checking streaming encoders…"));
                Ok(match streaming_check(&output, settings.maximizer.ceiling_db as f64) {
                    Some(check) => format!("{rendered} · {check}"),
                    None => rendered,
                })
            });
            job.set_status(result.unwrap_or_else(|error| error));
            job.running.store(false, Ordering::Relaxed);
        });
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

fn pick_files() -> Result<(PathBuf, PathBuf), String> {
    let input = rfd::FileDialog::new()
        .set_title("Choose the song to master")
        .add_filter("Audio", &AUDIO_EXTENSIONS)
        .pick_file()
        .ok_or("Render cancelled")?;
    let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "master".into());
    let output = rfd::FileDialog::new()
        .set_title("Save the master (.wav or .flac)")
        .add_filter("WAV", &["wav"])
        .add_filter("FLAC", &["flac"])
        .set_file_name(format!("{stem} (Polish).wav"))
        .save_file()
        .ok_or("Render cancelled")?;
    Ok((input, output))
}

pub fn render(input: &Path, output: &Path, settings: &ChainSettings) -> Result<(), String> {
    let (audio, sample_rate) = reference_library::decode(input)?;
    let frames: Vec<Frame> = audio.left.iter().zip(&audio.right).map(|(l, r)| [*l as f32, *r as f32]).collect();
    let mastered = chain::render_aligned(&frames, sample_rate as f32, settings);
    let is_flac = output.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("flac"));
    if is_flac {
        write_flac(output, &mastered, sample_rate as u32)
    } else {
        write_wav(output, &mastered, sample_rate as u32)
    }
}

/// Streaming services re-encode; lossy codecs can push true peaks above the master's (AES TD1008).
const CODECS: [(&str, &[&str], &str); 3] = [
    ("AAC 256k", &["-c:a", "aac", "-b:a", "256k"], "m4a"),
    ("Opus 160k", &["-c:a", "libopus", "-b:a", "160k"], "opus"),
    ("MP3 320k", &["-c:a", "libmp3lame", "-b:a", "320k"], "mp3"),
];

/// Encodes the master like a streaming service would and reports the worst true peak afterwards.
/// `None` when ffmpeg isn't installed (the check is optional).
fn streaming_check(master: &Path, ceiling_dbtp: f64) -> Option<String> {
    let peaks = codec_true_peaks(master).ok()?;
    let (worst_codec, worst) = peaks.iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    Some(if *worst > ceiling_dbtp {
        format!("after {worst_codec} encoding peaks reach {worst:.1} dBTP, over the {ceiling_dbtp:.1} ceiling: lower the ceiling by {:.1} dB", worst - ceiling_dbtp)
    } else {
        format!("streaming encoders stay under the ceiling (worst {worst:.1} dBTP, {worst_codec})")
    })
}

/// True peak (dBTP) of `master` after each codec round trip, measured with Polish's meter.
fn codec_true_peaks(master: &Path) -> Result<Vec<(&'static str, f64)>, String> {
    let directory = std::env::temp_dir().join(format!("polish-codec-{}", std::process::id()));
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let result = CODECS
        .iter()
        .map(|(name, arguments, extension)| {
            let encoded = directory.join(format!("encoded.{extension}"));
            let decoded = directory.join("decoded.wav");
            ffmpeg(&[&["-i"], &[path_str(master)?], *arguments, &[path_str(&encoded)?]].concat())?;
            ffmpeg(&["-i", path_str(&encoded)?, "-c:a", "pcm_f32le", path_str(&decoded)?])?;
            Ok((*name, wav_true_peak(&decoded)?))
        })
        .collect();
    let _ = std::fs::remove_dir_all(&directory);
    result
}

fn path_str(path: &Path) -> Result<&str, String> {
    path.to_str().ok_or_else(|| format!("{}: not a UTF-8 path", path.display()))
}

fn ffmpeg(arguments: &[&str]) -> Result<(), String> {
    let status = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y"])
        .args(arguments)
        .stdin(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("ffmpeg: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("ffmpeg failed: {status}")) }
}

fn wav_true_peak(path: &Path) -> Result<f64, String> {
    let mut reader = hound::WavReader::open(path).map_err(|e| e.to_string())?;
    let rate = reader.spec().sample_rate;
    let samples: Vec<f32> = reader.samples::<f32>().map(|s| s.unwrap_or(0.0)).collect();
    let mut meter = polish_dsp::loudness::LoudnessMeter::new(rate);
    meter.add_interleaved(&samples);
    Ok(meter.reading().true_peak_dbtp)
}

/// ponytail: plain rounding to 24 bit, no dither (noise floor at -144 dBFS is far below audibility).
fn to_int(sample: f32) -> i32 {
    let full_scale = (1i32 << (OUTPUT_BITS - 1)) as f32;
    (sample.clamp(-1.0, 1.0) * (full_scale - 1.0)).round() as i32
}

fn write_wav(path: &Path, frames: &[Frame], sample_rate: u32) -> Result<(), String> {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate,
        bits_per_sample: OUTPUT_BITS,
        sample_format: hound::SampleFormat::Int,
    };
    let error = |e: hound::Error| format!("{}: {e}", path.display());
    let mut writer = hound::WavWriter::create(path, spec).map_err(error)?;
    for sample in frames.iter().flatten() {
        writer.write_sample(to_int(*sample)).map_err(error)?;
    }
    writer.finalize().map_err(error)
}

fn write_flac(path: &Path, frames: &[Frame], sample_rate: u32) -> Result<(), String> {
    use flacenc::component::BitRepr;
    use flacenc::error::Verify;

    let mut config = flacenc::config::Encoder::default();
    // The multithreaded encoder writes out-of-order frame numbers at the end of a stream (the
    // reference `flac` tool warns, symphonia refuses the file); the single-threaded one is correct.
    config.multithread = false;
    let config = config
        .into_verified()
        .map_err(|(_, e)| format!("FLAC encoder setup: {e:?}"))?;
    // ponytail: flacenc 0.5.1 mis-numbers a final partial frame (the reference decoder warns, symphonia
    // refuses), so the end is padded with silence to a whole block (< 100 ms). Upgrade path: drop the
    // padding once flacenc handles short last frames.
    let mut samples: Vec<i32> = frames.iter().flatten().map(|sample| to_int(*sample)).collect();
    let block_samples = config.block_size * 2;
    samples.resize(samples.len().div_ceil(block_samples) * block_samples, 0);
    let source = flacenc::source::MemSource::from_samples(&samples, 2, OUTPUT_BITS as usize, sample_rate as usize);
    let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size)
        .map_err(|e| format!("FLAC encoding failed: {e:?}"))?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|e| format!("FLAC encoding failed: {e:?}"))?;
    std::fs::write(path, sink.as_slice()).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MasteringParams;

    fn write_test_wav(path: &Path) -> Vec<f32> {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        let samples: Vec<f32> = (0..48_000).flat_map(|n| {
            let value = 0.2 * (n as f32 * 0.05).sin();
            [value, -value]
        }).collect();
        for sample in &samples {
            writer.write_sample(*sample).unwrap();
        }
        writer.finalize().unwrap();
        samples
    }

    #[test]
    fn default_settings_render_a_file_unchanged_apart_from_rounding() {
        let directory = std::env::temp_dir().join(format!("polish-render-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let input = directory.join("in.wav");
        let output = directory.join("out.wav");
        let original = write_test_wav(&input);

        render(&input, &output, &MasteringParams::default().settings()).unwrap();
        let mut reader = hound::WavReader::open(&output).unwrap();
        assert_eq!(reader.spec().bits_per_sample, OUTPUT_BITS);
        let full_scale = (1i32 << (OUTPUT_BITS - 1)) as f32;
        let rendered: Vec<f32> = reader.samples::<i32>().map(|s| s.unwrap() as f32 / full_scale).collect();
        std::fs::remove_dir_all(&directory).unwrap();

        assert_eq!(rendered.len(), original.len());
        for (index, (out, inp)) in rendered.iter().zip(&original).enumerate().skip(400) {
            assert!((out - inp).abs() < 1e-4, "sample {index}: {out} vs {inp}");
        }
    }

    #[test]
    fn flac_output_decodes_back() {
        let directory = std::env::temp_dir().join(format!("polish-flac-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let input = directory.join("in.wav");
        let output = directory.join("out.flac");
        write_test_wav(&input);
        render(&input, &output, &MasteringParams::default().settings()).unwrap();
        let (decoded, rate) = reference_library::decode(&output).unwrap();
        std::fs::remove_dir_all(&directory).unwrap();
        assert_eq!(rate, 48_000.0);
        // Padded up to a whole 4096-sample block.
        assert!((48_000..48_000 + 4_096).contains(&decoded.left.len()), "{} frames", decoded.left.len());
    }

    #[test]
    fn codec_round_trip_measures_every_codec() {
        let has_ffmpeg = std::process::Command::new("ffmpeg").arg("-version").output().is_ok();
        if !has_ffmpeg {
            return;
        }
        let directory = std::env::temp_dir().join(format!("polish-codec-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let input = directory.join("in.wav");
        write_test_wav(&input);
        let peaks = codec_true_peaks(&input).unwrap();
        std::fs::remove_dir_all(&directory).unwrap();
        assert_eq!(peaks.len(), CODECS.len());
        // The test tone peaks at 0.2 (-14 dBFS); encoders move it a little, not wildly.
        for (name, peak) in peaks {
            assert!((-16.0..-12.0).contains(&peak), "{name}: {peak:.2} dBTP");
        }
    }
}
