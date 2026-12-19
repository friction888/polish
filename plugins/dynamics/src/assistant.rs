//! The assistant: listens to 8 s of input and suggests the two thresholds that have a measurable
//! right amount (RESEARCH.md "Assistant"). The transient shaper has none, so it is left to presets.

use crate::dsp::{Compressor, CompressorSettings, Frame, amplitude_db, peak};
use nice_plug::prelude::Enum;

/// Measurement frames.
const FRAME_SECONDS: f64 = 0.01;
/// How much sound (frames above the floor) the assistant listens to.
pub const LISTEN_SECONDS: f64 = 8.0;
/// Frames quieter than this are silence (stopped transport, gaps) and are skipped.
const SILENCE_FLOOR_DB: f64 = -60.0;
/// Reduction is averaged over frames this loud (the program, not its fades).
const ACTIVE_FLOOR_DB: f64 = -50.0;
/// The gate needs hits and bleed at least this far apart to find a threshold between them.
const GATE_MIN_GAP_DB: f64 = 12.0;
const GATE_PERCENTILES: (f64, f64) = (0.1, 0.9);
const THRESHOLD_RANGE_DB: (f64, f64) = (-60.0, 0.0);
const BISECTION_STEPS: usize = 14;

/// What the compressor is working on; each has its own target average gain reduction (practice:
/// bus 1–3 dB from master_me/Deruty, vocal 3–6 dB as in Polish Vocal, drums 3–8 dB on hits).
#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Vocal,
    Drums,
    Bass,
    Instrument,
    #[name = "Mix bus"]
    Bus,
}

impl Source {
    pub fn target_reduction_db(self) -> f64 {
        match self {
            Source::Vocal => 4.0,
            Source::Drums => 6.0,
            Source::Bass => 4.0,
            Source::Instrument => 3.0,
            Source::Bus => 2.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub compressor_threshold_db: f64,
    /// Average reduction the suggested threshold gives on what was heard.
    pub reduction_db: f64,
    /// `None` when hits and bleed were too close to separate.
    pub gate_threshold_db: Option<f64>,
}

/// Peak of each 10 ms frame, in dBFS.
fn frame_peaks_db(frames: &[Frame], rate: f64) -> Vec<f64> {
    let length = (FRAME_SECONDS * rate) as usize;
    frames.chunks(length).map(|chunk| amplitude_db(chunk.iter().map(|f| peak(*f)).fold(0.0, f64::max))).collect()
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    sorted[((sorted.len() - 1) as f64 * fraction).round() as usize]
}

/// Halfway (dB) between the quiet frames (bleed, room) and the loud ones (hits).
fn gate_threshold(peaks_db: &[f64]) -> Option<f64> {
    let mut sorted: Vec<f64> = peaks_db.iter().copied().filter(|db| *db > crate::dsp::SILENCE_DB).collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_by(f64::total_cmp);
    let (quiet, loud) = (percentile(&sorted, GATE_PERCENTILES.0), percentile(&sorted, GATE_PERCENTILES.1));
    (loud - quiet > GATE_MIN_GAP_DB).then_some(0.5 * (quiet + loud))
}

/// Average reduction over the loud frames with the compressor at `threshold_db`.
fn average_reduction_db(frames: &[Frame], active: &[bool], rate: f64, settings: &CompressorSettings, threshold_db: f64) -> f64 {
    let settings = CompressorSettings { threshold_db, auto_makeup: false, mix: 1.0, external: false, ..*settings };
    let mut compressor = Compressor::new(rate);
    let length = (FRAME_SECONDS * rate) as usize;
    let (mut sum, mut count) = (0.0, 0usize);
    for (n, frame) in frames.iter().enumerate() {
        let (_, reduction) = compressor.process(*frame, None, &settings);
        if active[n / length] {
            sum += reduction;
            count += 1;
        }
    }
    sum / count.max(1) as f64
}

pub fn suggest(frames: &[Frame], rate: f64, settings: &CompressorSettings, source: Source) -> Result<Suggestion, String> {
    let peaks = frame_peaks_db(frames, rate);
    let active: Vec<bool> = peaks.iter().map(|db| *db > ACTIVE_FLOOR_DB).collect();
    if !active.iter().any(|a| *a) {
        return Err("Too quiet: nothing above −50 dBFS".to_owned());
    }
    let target = source.target_reduction_db();
    let (mut low, mut high) = THRESHOLD_RANGE_DB;
    for _ in 0..BISECTION_STEPS {
        let middle = 0.5 * (low + high);
        // Lower threshold → more reduction.
        if average_reduction_db(frames, &active, rate, settings, middle) > target { low = middle } else { high = middle }
    }
    let threshold = (0.5 * (low + high) * 10.0).round() / 10.0;
    Ok(Suggestion {
        compressor_threshold_db: threshold,
        reduction_db: average_reduction_db(frames, &active, rate, settings, threshold),
        gate_threshold_db: gate_threshold(&peaks).map(|db| db.round()),
    })
}

/// Gathers frames above the silence floor until there are 8 s of them.
pub struct Listener {
    rate: f64,
    frames: Vec<Frame>,
    block: Vec<Frame>,
}

impl Listener {
    pub fn new(rate: f64) -> Self {
        Self { rate, frames: Vec::new(), block: Vec::new() }
    }

    pub fn progress(&self) -> f64 {
        (self.frames.len() as f64 / (LISTEN_SECONDS * self.rate)).min(1.0)
    }

    pub fn add(&mut self, frame: Frame) {
        self.block.push(frame);
        if self.block.len() as f64 >= FRAME_SECONDS * self.rate {
            let loud = self.block.iter().map(|f| amplitude_db(peak(*f))).fold(f64::MIN, f64::max) > SILENCE_FLOOR_DB;
            if loud {
                self.frames.append(&mut self.block);
            }
            self.block.clear();
        }
    }

    pub fn done(&self) -> bool {
        self.progress() >= 1.0
    }

    pub fn frames(&self) -> &[Frame] {
        &self.frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::Style;
    use crate::dsp::test_signals::{RATE, hits};

    /// Drum hits with hi-hat-like bleed 40 dB under them.
    fn drums_with_bleed() -> Vec<Frame> {
        let bleed = hits(80, 2_400, 300.0, 0.005);
        hits(16, 24_000, 3_000.0, 0.5).iter().zip(bleed).map(|(hit, bleed)| [hit[0] + bleed[0], hit[1] + bleed[1]]).collect()
    }

    #[test]
    fn finds_the_target_reduction_and_a_gate_threshold_between_bleed_and_hits() {
        let frames = drums_with_bleed();
        for style in [Style::Clean, Style::Opto, Style::Fet] {
            let settings = CompressorSettings { style, ..Default::default() };
            let suggestion = suggest(&frames, RATE, &settings, Source::Drums).unwrap();
            assert!((suggestion.reduction_db - 6.0).abs() < 0.5, "{style:?}: {suggestion:?}");
            let gate = suggestion.gate_threshold_db.expect("gate threshold");
            assert!(gate > -46.0 && gate < -8.0, "{style:?}: gate at {gate} dBFS");
        }
    }

    #[test]
    fn steady_sound_gets_no_gate_and_silence_gets_an_error() {
        let tone = crate::dsp::test_signals::sine(200.0, 0.3, 8.0);
        assert_eq!(suggest(&tone, RATE, &CompressorSettings::default(), Source::Bus).unwrap().gate_threshold_db, None);
        assert!(suggest(&vec![[0.0; 2]; 48_000], RATE, &CompressorSettings::default(), Source::Bus).is_err());
    }
}
