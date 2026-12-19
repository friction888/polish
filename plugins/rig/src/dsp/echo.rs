//! Delay and tape echo on one line (Polish Delay's parts: `FractionalDelay`, `wobble`, `loop_tone`).
//! The tape echo follows Downing & Terjesen's RE-201 model (2016): wow and flutter on the read head,
//! erf-like saturation and tone inside the loop, and a time knob that glides like the tape motor
//! (two time constants: 1.89 s going longer, 1.07 s going shorter).

use polish_dsp::filters::{Filter, FractionalDelay};
use polish_dsp::loop_tone::{LoopTone, ToneSettings};
use polish_dsp::units::db_to_gain;
use polish_dsp::wobble::Wobble;

pub type Frame = [f64; 2];

pub const MAX_SECONDS: f64 = 2.0;
pub const MAX_FEEDBACK: f64 = 0.95;
/// Polish Delay's clean digital glide.
const DIGITAL_GLIDE_S: f64 = 0.05;
/// Downing & Terjesen: 0.86 of a step (two time constants) in 1.89 s longer, 1.07 s shorter.
const TAPE_GLIDE_LONGER_S: f64 = 1.89 / 2.0;
const TAPE_GLIDE_SHORTER_S: f64 = 1.07 / 2.0;
/// RE-201 tone stack: bass and treble crossovers at 750 Hz (Downing & Terjesen sec. 5).
const TAPE_TONE_CROSSOVER_HZ: f64 = 750.0;
/// Range of the echo's tone knob (Baxandall shelves; range not given, ±12 dB like Polish's other tone knobs).
const TAPE_TONE_RANGE_DB: f64 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EchoSettings {
    pub enabled: bool,
    pub time_ms: f64,
    pub feedback: f64,
    /// Echo level under the dry signal, dB.
    pub level_db: f64,
    /// Tape only: wobble 0–1 and tone −1…1 (dark … bright).
    pub wobble: f64,
    pub tone: f64,
}

impl EchoSettings {
    /// Polish Delay's defaults: 300 ms, 25 % feedback, echo level from its C50 target.
    pub const DELAY: Self = Self { enabled: false, time_ms: 300.0, feedback: 0.25, level_db: -9.6, wobble: 0.0, tone: 0.0 };
    /// Tape: same level, a third of Polish Delay's wobble range and more repeats.
    pub const TAPE: Self = Self { enabled: false, time_ms: 300.0, feedback: 0.4, level_db: -9.6, wobble: 0.3, tone: 0.0 };
}

pub struct Echo {
    tape: bool,
    rate: f64,
    lines: [FractionalDelay; 2],
    loop_tone: [LoopTone; 2],
    shelves: [[Filter; 2]; 2],
    tone: f64,
    wobble: Wobble,
    samples: f64,
}

impl Echo {
    pub fn new(rate: f64, tape: bool) -> Self {
        let capacity = ((MAX_SECONDS + Wobble::max_offset_seconds()) * rate).ceil() as usize + 2;
        let mut loop_tone = [LoopTone::new(rate), LoopTone::new(rate)];
        // Polish Delay's loop filters; tape adds its drive (saturation).
        let tone = ToneSettings { drive: if tape { 0.5 } else { 0.0 }, ..ToneSettings::default() };
        loop_tone.iter_mut().for_each(|t| t.configure(&tone));
        Self {
            tape,
            rate,
            lines: [FractionalDelay::new(capacity), FractionalDelay::new(capacity)],
            loop_tone,
            shelves: [[Filter::IDENTITY; 2]; 2],
            tone: f64::NAN,
            wobble: Wobble::new(rate),
            samples: 0.0,
        }
    }

    pub fn process(&mut self, input: Frame, s: &EchoSettings) -> Frame {
        let target = s.time_ms.clamp(1.0, MAX_SECONDS * 1e3) * 1e-3 * self.rate;
        if self.samples == 0.0 {
            self.samples = target;
        }
        let glide_s = if !self.tape {
            DIGITAL_GLIDE_S
        } else if target > self.samples {
            TAPE_GLIDE_LONGER_S
        } else {
            TAPE_GLIDE_SHORTER_S
        };
        self.samples = target + (self.samples - target) * (-1.0 / (glide_s * self.rate)).exp();
        if self.tape && s.tone != self.tone {
            self.tone = s.tone;
            let db = s.tone.clamp(-1.0, 1.0) * TAPE_TONE_RANGE_DB;
            for shelves in &mut self.shelves {
                shelves[0].retune(Filter::from(polish_dsp::biquad::Coefficients::high_shelf(TAPE_TONE_CROSSOVER_HZ, std::f64::consts::FRAC_1_SQRT_2, db, self.rate)));
                shelves[1].retune(Filter::from(polish_dsp::biquad::Coefficients::low_shelf(TAPE_TONE_CROSSOVER_HZ, std::f64::consts::FRAC_1_SQRT_2, -db, self.rate)));
            }
        }
        let offset = if self.tape { self.wobble.next(s.wobble) * self.rate } else { 0.0 };
        let distance = (self.samples + offset - 1.0).max(0.0);
        let feedback = s.feedback.clamp(0.0, MAX_FEEDBACK);
        let gain = db_to_gain(s.level_db);
        let mut output = input;
        for channel in 0..2 {
            let mut echo = self.loop_tone[channel].process(self.lines[channel].read(distance));
            if self.tape {
                let [treble, bass] = &mut self.shelves[channel];
                echo = bass.process(treble.process(echo));
            }
            self.lines[channel].push(input[channel] + feedback * echo);
            output[channel] += gain * echo;
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echo_arrives_after_the_set_time_and_repeats_quieter() {
        let rate = 48_000.0;
        let settings = EchoSettings { enabled: true, level_db: 0.0, ..EchoSettings::DELAY };
        let mut echo = Echo::new(rate, false);
        let response: Vec<f64> = (0..(0.7 * rate) as usize).map(|n| echo.process([if n == 0 { 1.0 } else { 0.0 }; 2], &settings)[0]).collect();
        let peak_index = |from: usize, to: usize| (from..to).max_by(|&a, &b| response[a].abs().total_cmp(&response[b].abs())).unwrap();
        let first = peak_index(1_000, 20_000);
        let second = peak_index(20_000, 33_000);
        // The loop's filters delay the peak by a few samples.
        assert!((first as f64 - 0.3 * rate).abs() < 40.0, "{first}");
        assert!(response[second].abs() < response[first].abs());
    }
}
