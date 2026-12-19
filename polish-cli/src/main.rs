//! `polish-match TARGET.wav REFERENCE.wav OUTPUT.wav`
//!
//! Runs the Matchering port exactly as Matchering does (44.1 kHz WAV in, 32-bit float WAV out) and
//! writes the Mid/Side FIRs next to the output as `OUTPUT.mid_fir.txt` / `OUTPUT.side_fir.txt`.
//! Used as the golden test against Python Matchering.

use polish_dsp::matchering::{self, INTERNAL_SAMPLE_RATE, Stereo};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [target, reference, output] = arguments.as_slice() else {
        eprintln!("usage: polish-match TARGET.wav REFERENCE.wav OUTPUT.wav");
        return ExitCode::FAILURE;
    };
    match run(Path::new(target), Path::new(reference), Path::new(output)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("polish-match: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(target: &Path, reference: &Path, output: &Path) -> Result<(), String> {
    let result = matchering::master(&read_wav(target)?, &read_wav(reference)?);
    write_wav(output, &result.audio)?;
    write_fir(&sibling(output, "mid_fir.txt"), &result.mid_fir)?;
    write_fir(&sibling(output, "side_fir.txt"), &result.side_fir)?;
    Ok(())
}

fn read_wav(path: &Path) -> Result<Stereo, String> {
    let mut reader = hound::WavReader::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let spec = reader.spec();
    if spec.sample_rate as f64 != INTERNAL_SAMPLE_RATE {
        return Err(format!(
            "{}: {} Hz; resample to 44100 Hz first (resampling is not part of the golden test)",
            path.display(),
            spec.sample_rate
        ));
    }
    let samples: Vec<f64> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().map(|s| s.map(f64::from)).collect::<Result<_, _>>(),
        hound::SampleFormat::Int => {
            let full_scale = (1u64 << (spec.bits_per_sample - 1)) as f64;
            reader.samples::<i32>().map(|s| s.map(|v| v as f64 / full_scale)).collect::<Result<_, _>>()
        }
    }
    .map_err(|e| format!("{}: {e}", path.display()))?;

    match spec.channels {
        1 => Ok(Stereo {
            left: samples.clone(),
            right: samples,
        }),
        2 => Ok(Stereo {
            left: samples.iter().step_by(2).copied().collect(),
            right: samples.iter().skip(1).step_by(2).copied().collect(),
        }),
        channels => Err(format!("{}: {channels} channels; only mono and stereo are supported", path.display())),
    }
}

fn write_wav(path: &Path, audio: &Stereo) -> Result<(), String> {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: INTERNAL_SAMPLE_RATE as u32,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let error = |e: hound::Error| format!("{}: {e}", path.display());
    let mut writer = hound::WavWriter::create(path, spec).map_err(error)?;
    for (left, right) in audio.left.iter().zip(&audio.right) {
        writer.write_sample(*left as f32).map_err(error)?;
        writer.write_sample(*right as f32).map_err(error)?;
    }
    writer.finalize().map_err(error)
}

fn write_fir(path: &Path, fir: &[f64]) -> Result<(), String> {
    let text: String = fir.iter().map(|tap| format!("{tap:.17e}\n")).collect();
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

fn sibling(output: &Path, suffix: &str) -> PathBuf {
    let mut name = output.file_stem().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(suffix);
    output.with_file_name(name)
}
