//! Renders a take with harmony voices the way the plugin does and writes WAVs to listen to.
//!
//! cargo run --release -p polish-pitch --example harmony_demo -- <out_dir> take.wav start_s end_s

use polish_pitch::notes;
use polish_pitch::render::{Renderer, Source};
use polish_pitch::session::Session;
use std::path::Path;
use std::time::Instant;

fn read(path: &str, start_s: f64, end_s: f64) -> (Vec<f32>, u32) {
    let mut reader = hound::WavReader::open(path).expect("readable WAV");
    let spec = reader.spec();
    let scale = 2f32.powi(spec.bits_per_sample as i32 - 1);
    let all: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Int => reader.samples::<i32>().map(|s| s.unwrap() as f32 / scale).collect(),
        hound::SampleFormat::Float => reader.samples::<f32>().map(|s| s.unwrap()).collect(),
    };
    let mono: Vec<f32> = all.iter().step_by(spec.channels as usize).copied().collect();
    let rate = spec.sample_rate;
    let range = (start_s * rate as f64) as usize..((end_s * rate as f64) as usize).min(mono.len());
    (mono[range].to_vec(), rate)
}

fn write(path: &Path, left: &[f32], right: &[f32], rate: u32) {
    let spec = hound::WavSpec { channels: 2, sample_rate: rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    for (l, r) in left.iter().zip(right) {
        writer.write_sample(*l).unwrap();
        writer.write_sample(*r).unwrap();
    }
    writer.finalize().unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = Path::new(&args[1]);
    std::fs::create_dir_all(out).unwrap();
    let (take, rate) = read(&args[2], args[3].parse().unwrap(), args[4].parse().unwrap());
    let seconds = take.len() as f64 / rate as f64;

    let started = Instant::now();
    let input: Vec<f64> = take.iter().map(|&x| x as f64).collect();
    let f0 = notes::pitch_curve(&input, rate);
    let found = notes::find_notes(&f0, &notes::frame_levels(&take, rate, f0.len()));
    println!("analysis: {:.2} s per second, {} notes", started.elapsed().as_secs_f64() / seconds, found.len());
    let source = Source { samples: std::sync::Arc::new(take.clone()), rate, f0 };

    let mut session = Session::from_notes(&found);
    println!("key {}", session.key.name());
    let mut renderer = Renderer::default();
    let mut render = |name: &str, session: &Session| {
        let started = Instant::now();
        let mix = renderer.mix(&source, &take, 0, session);
        println!("{name}: {:.2} s per second of audio", started.elapsed().as_secs_f64() / seconds);
        write(&out.join(format!("{name}.wav")), &mix.left, &mix.right, rate);
    };

    render("1_lead_unedited", &session);
    let above = session.add_harmony("3rd above", 2, 0, &[]);
    session.voices[above].pan = -0.3;
    let below = session.add_harmony("3rd below", -2, 0, &[]);
    session.voices[below].pan = 0.3;
    session.voices[0].muted = true;
    session.voices[below].muted = true;
    render("2_third_above_alone", &session);
    session.voices[0].muted = false;
    session.voices[below].muted = false;
    render("3_lead_and_thirds_above_below", &session);
    session.voices[above].loosen = 0.0;
    session.voices[below].loosen = 0.0;
    render("4_same_without_loosen", &session);

    // FIX TUNING on the lead alone, as the editor does it with snap KEY.
    let mut fixed = Session::from_notes(&found);
    let key = fixed.key;
    fixed.fix_tuning(0, &[], 0.10, |pitch| key.nearest(pitch) as f64);
    let moved = fixed.voices[0].notes.iter().filter(|note| note.edit.shift != 0.0).count();
    println!("fix tuning moved {moved} of {} notes", fixed.voices[0].notes.len());
    render("5_lead_fix_tuning", &fixed);
}
