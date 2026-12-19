//! `polish-features FILE.wav` — the assistant's measurements of a song as JSON (tone curve,
//! loudness, crest factors, width), for calibrating genre targets against real references.

use polish_dsp::assistant::features;
use polish_dsp::chain::Frame;
use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: polish-features FILE.wav");
        return ExitCode::FAILURE;
    };
    let mut reader = match hound::WavReader::open(&path) {
        Ok(reader) => reader,
        Err(error) => {
            eprintln!("polish-features: {path}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let spec = reader.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().map(Result::unwrap_or_default).collect(),
        hound::SampleFormat::Int => {
            let full_scale = (1i64 << (spec.bits_per_sample - 1)) as f32;
            reader.samples::<i32>().map(|s| s.unwrap_or_default() as f32 / full_scale).collect()
        }
    };
    let frames: Vec<Frame> = match spec.channels {
        1 => samples.iter().map(|s| [*s, *s]).collect(),
        2 => samples.as_chunks::<2>().0.iter().map(|pair| [pair[0], pair[1]]).collect(),
        channels => {
            eprintln!("polish-features: {channels} channels; only mono and stereo are supported");
            return ExitCode::FAILURE;
        }
    };
    let measured = features::analyze(&frames, spec.sample_rate as f32);
    println!("{}", serde_json::to_string(&measured).expect("features serialise"));
    ExitCode::SUCCESS
}
