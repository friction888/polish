//! Engine test (PITCH_PLAN step 1): shift one note of a sung phrase by +3 and +7 semitones with WORLD,
//! formants kept, write WAVs to listen to and print measurements.
//!
//! cargo run --release -p polish-pitch --example engine_test -- <out_dir> [take.wav start_s end_s]

use polish_pitch::world::{self, FRAME_PERIOD_MS};
use std::f64::consts::TAU;
use std::path::Path;
use std::time::Instant;

const SHIFTS: [f64; 3] = [0.0, 3.0, 7.0];
/// Pitch moves into and out of the shifted note over 20 ms, a short sung transition (Melodyne's default
/// transition is also short; tune once the editor exists).
const EDGE_RAMP_FRAMES: usize = 4;
/// A note ends where the pitch leaves the last 100 ms's mean by more than 100 cents (PITCH_PLAN: notes split
/// on jumps > 100 cents).
const NOTE_SPLIT_CENTS: f64 = 100.0;
const NOTE_MEAN_FRAMES: usize = 20;
/// Measurement windows.
const EDGE_WINDOW_S: f64 = 0.04;
const PITCH_GUARD_FRAMES: usize = 10;

fn cents(ratio: f64) -> f64 {
    1200.0 * ratio.log2()
}

fn rms_db(samples: &[f64]) -> f64 {
    10.0 * (samples.iter().map(|x| x * x).sum::<f64>() / samples.len().max(1) as f64 + 1e-30).log10()
}

/// Level of the sample-to-sample difference: weights high frequencies, so clicks and buzz show up.
fn edge_energy_db(samples: &[f64]) -> f64 {
    let difference: Vec<f64> = samples.windows(2).map(|pair| pair[1] - pair[0]).collect();
    rms_db(&difference)
}

/// One 2 s phrase of the family's synthetic test voice (plugins/vocal `test_signal::test_voice`, copied
/// because that module is test-only): 140 → 200 Hz glide, 5 Hz vibrato, vowels /a/ /i/ /u/, an "s" every
/// 0.75 s, −18 dBFS RMS. No rumble.
fn test_phrase(rate: f64) -> Vec<f64> {
    const SECONDS: f64 = 2.0;
    const VOWELS: [(f64, f64); 3] = [(730.0, 1_090.0), (270.0, 2_290.0), (300.0, 870.0)];
    let formant_gain = |hz: f64, vowel: (f64, f64)| {
        let peak = |centre: f64| 1.0 / (1.0 + ((hz - centre) / 120.0).powi(2));
        0.08 + peak(vowel.0) + 0.7 * peak(vowel.1)
    };
    let total = (SECONDS * rate) as usize;
    let mut phase = 0.0;
    let mut voiced: Vec<f64> = (0..total)
        .map(|n| {
            let t = n as f64 / rate;
            let f0 = (140.0 + 60.0 * t / SECONDS) * (1.0 + 0.015 * (TAU * 5.0 * t).sin());
            phase = (phase + TAU * f0 / rate) % (TAU * 1_000.0);
            let position = t / 0.5;
            let (index, blend) = (position as usize % 3, position.fract());
            let (from, to) = (VOWELS[index], VOWELS[(index + 1) % 3]);
            let vowel = (from.0 + (to.0 - from.0) * blend, from.1 + (to.1 - from.1) * blend);
            let sample: f64 = (1..=(5_000.0 / f0) as usize).map(|h| formant_gain(h as f64 * f0, vowel) / h as f64 * (h as f64 * phase).sin()).sum();
            sample * (t / 0.01).min((SECONDS - t) / 0.01).min(1.0)
        })
        .collect();
    let gain = 10f64.powf(-18.0 / 20.0) / 10f64.powf(rms_db(&voiced) / 20.0);
    voiced.iter_mut().for_each(|x| *x *= gain);
    // The "s": 5 kHz-ish noise (first difference of white noise), 60 ms, as loud as the phrase.
    let mut seed: u32 = 0x1234_5678;
    let s_length = (0.06 * rate) as usize;
    for start in ((0.375 * rate) as usize..total).step_by((0.75 * rate) as usize) {
        let mut previous = 0.0;
        let end = (start + s_length).min(total);
        for (offset, sample) in voiced[start..end].iter_mut().enumerate() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let white = seed as f64 / u32::MAX as f64 * 2.0 - 1.0;
            let edge = (offset.min(s_length - 1 - offset) as f64 / (0.005 * rate)).min(1.0);
            *sample = *sample * (1.0 - edge) + (white - previous) * 0.15 * edge;
            previous = white;
        }
    }
    voiced
}

fn read_wav(path: &Path, start_s: f64, end_s: f64) -> (Vec<f64>, u32) {
    let mut reader = hound::WavReader::open(path).expect("readable WAV");
    let spec = reader.spec();
    let scale = 2f64.powi(spec.bits_per_sample as i32 - 1);
    let all: Vec<f64> = match spec.sample_format {
        hound::SampleFormat::Int => reader.samples::<i32>().map(|s| s.unwrap() as f64 / scale).collect(),
        hound::SampleFormat::Float => reader.samples::<f32>().map(|s| s.unwrap() as f64).collect(),
    };
    let mono: Vec<f64> = all.chunks(spec.channels as usize).map(|frame| frame.iter().sum::<f64>() / frame.len() as f64).collect();
    let rate = spec.sample_rate as f64;
    let range = (start_s * rate) as usize..((end_s * rate) as usize).min(mono.len());
    (mono[range].to_vec(), spec.sample_rate)
}

fn write_wav(path: &Path, samples: &[f64], rate: u32) {
    let spec = hound::WavSpec { channels: 1, sample_rate: rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut writer = hound::WavWriter::create(path, spec).expect("writable WAV");
    samples.iter().for_each(|&x| writer.write_sample(x as f32).unwrap());
    writer.finalize().unwrap();
}

/// The longest stretch of voiced frames that stays within 100 cents of its recent mean: a held note.
// ponytail: crude stand-in for the real note finder (YIN + pYIN smoothing, onset flux) that comes later.
fn longest_note(f0: &[f64]) -> std::ops::Range<usize> {
    let mut best = 0..0;
    let mut start = 0;
    for frame in 0..=f0.len() {
        let recent = &f0[start..frame];
        let tail = &recent[recent.len().saturating_sub(NOTE_MEAN_FRAMES)..];
        let mean = tail.iter().sum::<f64>() / tail.len().max(1) as f64;
        let breaks = frame == f0.len() || f0[frame] <= 0.0 || (!tail.is_empty() && cents(f0[frame] / mean).abs() > NOTE_SPLIT_CENTS);
        if breaks {
            if frame - start > best.len() {
                best = start..frame;
            }
            start = if frame < f0.len() && f0[frame] > 0.0 { frame } else { frame + 1 };
        }
    }
    best
}

/// F0 curve with `note` moved by `semitones`, ramped in and out over EDGE_RAMP_FRAMES.
fn shifted_curve(f0: &[f64], note: &std::ops::Range<usize>, semitones: f64) -> Vec<f64> {
    let mut curve = f0.to_vec();
    for frame in note.clone() {
        let into = (frame - note.start).min(note.end - 1 - frame) as f64;
        let amount = ((into + 1.0) / (EDGE_RAMP_FRAMES + 1) as f64).min(1.0);
        curve[frame] *= 2f64.powf(semitones * amount / 12.0);
    }
    curve
}

fn run(name: &str, input: &[f64], rate: u32, out_dir: &Path, note: Option<std::ops::Range<usize>>) {
    let seconds = input.len() as f64 / rate as f64;
    let started = Instant::now();
    let analysis = world::analyse(input, rate);
    let analysis_time = started.elapsed().as_secs_f64();
    let note = note.unwrap_or_else(|| longest_note(&analysis.f0));
    let frame_s = FRAME_PERIOD_MS / 1000.0;
    let to_sample = |frame: usize| ((frame as f64 * frame_s) * rate as f64) as usize;
    let (note_start, note_end) = (to_sample(note.start), to_sample(note.end).min(input.len()));
    let note_hz = {
        let mut held: Vec<f64> = analysis.f0[note.clone()].to_vec();
        held.sort_by(f64::total_cmp);
        held[held.len() / 2]
    };
    println!("\n== {name}: {seconds:.2} s, note {:.3}–{:.3} s ({} ms, median {note_hz:.1} Hz)", note_start as f64 / rate as f64, note_end as f64 / rate as f64, note.len() * FRAME_PERIOD_MS as usize);
    println!("analysis (Harvest + CheapTrick + D4C): {:.2} s per second of audio", analysis_time / seconds);
    write_wav(&out_dir.join(format!("{name}_0_original.wav")), input, rate);

    let edge_window = (EDGE_WINDOW_S * rate as f64) as usize;
    let around = |samples: &[f64], at: usize| samples[at.saturating_sub(edge_window / 2)..(at + edge_window / 2).min(samples.len())].to_vec();
    let middle = (note_start + note_end) / 2;
    let mut resynthesised = Vec::new();
    for semitones in SHIFTS {
        let curve = shifted_curve(&analysis.f0, &note, semitones);
        let started = Instant::now();
        let output = world::synthesise(&analysis, &curve, input.len());
        let synthesis_time = started.elapsed().as_secs_f64();
        let label = if semitones == 0.0 { "1_resynth_no_shift".to_string() } else { format!("2_note_plus{semitones}") };
        write_wav(&out_dir.join(format!("{name}_{label}.wav")), &output, rate);

        let (measured, _) = world::pitch(&output, rate);
        let guarded = note.start + EDGE_RAMP_FRAMES + PITCH_GUARD_FRAMES..note.end.saturating_sub(EDGE_RAMP_FRAMES + PITCH_GUARD_FRAMES);
        let mut errors: Vec<f64> =
            guarded.filter(|&f| measured[f] > 0.0 && curve[f] > 0.0).map(|f| cents(measured[f] / curve[f]).abs()).collect();
        errors.sort_by(f64::total_cmp);
        let percentile = |p: f64| errors.get(((errors.len() as f64 - 1.0) * p) as usize).copied().unwrap_or(f64::NAN);
        let level = rms_db(&output[note_start..note_end]) - rms_db(&input[note_start..note_end]);
        let whole = rms_db(&output) - rms_db(input);
        println!(
            "{semitones:+} st: pitch error in the note median {:.1} c, 95 % {:.1} c ({} frames) | note level {level:+.2} dB, whole take {whole:+.2} dB | synthesis {:.2} s per second",
            percentile(0.5),
            percentile(0.95),
            errors.len(),
            synthesis_time / seconds
        );
        if semitones == 0.0 {
            resynthesised = output;
            continue;
        }
        // Edge artefacts: high-frequency level at each note edge compared with the unshifted resynthesis at
        // the same place, next to the same comparison in the middle of the note (the shift's own change).
        let excess = |at: usize| edge_energy_db(&around(&output, at)) - edge_energy_db(&around(&resynthesised, at));
        println!(
            "      edge HF vs unshifted: start {:+.1} dB, end {:+.1} dB (note middle {:+.1} dB)",
            excess(note_start),
            excess(note_end),
            excess(middle)
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out_dir = Path::new(args.get(1).map(String::as_str).unwrap_or("engine_test_out"));
    std::fs::create_dir_all(out_dir).unwrap();

    const RATE: u32 = 48_000;
    // The /i/ vowel between two "s" sounds: 0.5–1.0 s.
    let synthetic_note = (500.0 / FRAME_PERIOD_MS) as usize..(1000.0 / FRAME_PERIOD_MS) as usize;
    run("synthetic", &test_phrase(RATE as f64), RATE, out_dir, Some(synthetic_note));

    if let [_, _, take, start, end] = args.as_slice() {
        let (samples, rate) = read_wav(Path::new(take), start.parse().unwrap(), end.parse().unwrap());
        run("take", &samples, rate, out_dir, None);
    }
}
