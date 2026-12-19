//! Prints the notes and key Polish Pitch finds in a WAV (mono or first channel).
//!
//! cargo run --release -p polish-pitch --example notes_report -- take.wav [start_s end_s]

use polish_pitch::notes::{self, FRAME_SECONDS};
use polish_pitch::key;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut reader = hound::WavReader::open(&args[1]).expect("readable WAV");
    let spec = reader.spec();
    let scale = 2f32.powi(spec.bits_per_sample as i32 - 1);
    let all: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Int => reader.samples::<i32>().map(|s| s.unwrap() as f32 / scale).collect(),
        hound::SampleFormat::Float => reader.samples::<f32>().map(|s| s.unwrap()).collect(),
    };
    let mono: Vec<f32> = all.iter().step_by(spec.channels as usize).copied().collect();
    let rate = spec.sample_rate;
    let seconds = |index: usize| args.get(index).map(|s| (s.parse::<f64>().unwrap() * rate as f64) as usize);
    let samples = &mono[seconds(2).unwrap_or(0)..seconds(3).unwrap_or(mono.len()).min(mono.len())];

    let started = std::time::Instant::now();
    let input: Vec<f64> = samples.iter().map(|&x| x as f64).collect();
    let (mut f0, _) = polish_pitch::world::pitch(&input, rate);
    let folded = notes::fix_octave_errors(&mut f0);
    println!("octave errors folded: {folded} frames ({:.0} ms)", folded as f64 * FRAME_SECONDS * 1000.0);
    let found = notes::find_notes(&f0, &notes::frame_levels(samples, rate, f0.len()));
    let key = key::find_key(&found);
    println!("{} notes, key {}, {:.2} s per second of audio", found.len(), key.name(), started.elapsed().as_secs_f64() / (samples.len() as f64 / rate as f64));
    for note in &found {
        let nearest = note.pitch.round() as i64;
        println!(
            "{:7.3}–{:7.3} s  {:4}  {:+4.0} c",
            note.start as f64 * FRAME_SECONDS,
            note.end as f64 * FRAME_SECONDS,
            key::note_name(nearest),
            (note.pitch - nearest as f64) * 100.0
        );
    }
}
