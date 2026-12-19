//! `polish-measure FILE.wav` — integrated loudness, range and true peak with Polish's own meter,
//! for checking hosts and renders against it.

use polish_dsp::loudness::LoudnessMeter;
use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: polish-measure FILE.wav");
        return ExitCode::FAILURE;
    };
    let mut reader = match hound::WavReader::open(&path) {
        Ok(reader) => reader,
        Err(error) => {
            eprintln!("polish-measure: {path}: {error}");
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
    let interleaved: Vec<f32> = match spec.channels {
        1 => samples.iter().flat_map(|s| [*s, *s]).collect(),
        2 => samples,
        channels => {
            eprintln!("polish-measure: {channels} channels; only mono and stereo are supported");
            return ExitCode::FAILURE;
        }
    };
    let mut meter = LoudnessMeter::new(spec.sample_rate);
    meter.add_interleaved(&interleaved);
    let reading = meter.reading();
    println!(
        "integrated_lufs {:.2}\nloudness_range_lu {:.2}\ntrue_peak_dbtp {:.2}",
        reading.integrated_lufs, reading.range_lu, reading.true_peak_dbtp
    );
    ExitCode::SUCCESS
}
