//! The delay engine: line(s) with wobble, the loop tone, feedback (crossed for ping-pong), ducking and the
//! echo level. Zero latency. Chain and numbers: RESEARCH.md "Chain" and "Modules".

pub mod duck;
pub mod loop_tone;
pub mod measure;
pub mod time;
pub use polish_dsp::wobble;

use duck::Ducker;
use loop_tone::{LoopTone, ToneSettings};
use nice_plug::prelude::Enum;
use polish_dsp::filters::FractionalDelay;
use polish_dsp::units::db_to_gain;
use time::TimeSettings;
use wobble::Wobble;

pub type Frame = [f64; 2];

/// No look-ahead and no oversampling (ADAA needs none), so the echoes add no latency.
pub const LATENCY_SAMPLES: usize = 0;
/// Highest feedback; the loop filters and drive only ever lower the loop gain further.
pub const MAX_FEEDBACK: f64 = 0.95;
/// Echo level at or below this is off.
pub const ECHO_OFF_DB: f64 = -60.0;
/// Time changes glide over this long instead of jumping (Polish Vocal's delay).
const TIME_GLIDE_S: f64 = 0.05;

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Dry signal plus echoes, for a delay on the track itself.
    Insert,
    /// Echoes only, for an effects track fed by a send.
    Send,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub time: TimeSettings,
    /// 0–`MAX_FEEDBACK`.
    pub feedback: f64,
    pub ping_pong: bool,
    /// 0 = echoes in the middle, 1 = as they come (ping-pong: fully left and right).
    pub width: f64,
    pub tone: ToneSettings,
    /// 0–1 of `wobble::MAX_PITCH_SWING`.
    pub wobble: f64,
    /// 0–1 of `duck::MAX_DIP_DB`.
    pub duck: f64,
    pub duck_threshold_db: f64,
    pub echo_level_db: f64,
    pub mode: Mode,
}

/// Echo level at the defaults: C50 on the target at 1/4, 25 % feedback (measured, `print_default_level`).
pub const DEFAULT_ECHO_LEVEL_DB: f64 = -9.6;

impl Default for Settings {
    fn default() -> Self {
        Self {
            time: TimeSettings::default(),
            feedback: 0.25,
            ping_pong: false,
            width: 1.0,
            tone: ToneSettings::default(),
            wobble: 0.0,
            duck: 0.0,
            duck_threshold_db: -30.0,
            echo_level_db: DEFAULT_ECHO_LEVEL_DB,
            mode: Mode::Insert,
        }
    }
}

impl Settings {
    pub fn echo_gain(&self) -> f64 {
        if self.echo_level_db <= ECHO_OFF_DB { 0.0 } else { db_to_gain(self.echo_level_db) }
    }
}

pub struct Engine {
    rate: f64,
    settings: Settings,
    lines: [FractionalDelay; 2],
    tones: [LoopTone; 2],
    wobble: Wobble,
    ducker: Ducker,
    target_samples: f64,
    samples: f64,
    glide: f64,
}

impl Engine {
    pub fn new(rate: f64) -> Self {
        let capacity = ((time::MAX_SECONDS + Wobble::max_offset_seconds()) * rate).ceil() as usize + 2;
        Self {
            rate,
            settings: Settings::default(),
            lines: [FractionalDelay::new(capacity), FractionalDelay::new(capacity)],
            tones: [LoopTone::new(rate), LoopTone::new(rate)],
            wobble: Wobble::new(rate),
            ducker: Ducker::new(rate),
            target_samples: 0.0,
            samples: 0.0,
            glide: (-1.0 / (TIME_GLIDE_S * rate)).exp(),
        }
    }

    /// Once per buffer: new settings and the host tempo.
    pub fn configure(&mut self, settings: &Settings, tempo_bpm: f64) {
        self.settings = *settings;
        for tone in &mut self.tones {
            tone.configure(&settings.tone);
        }
        self.target_samples = settings.time.seconds(tempo_bpm) * self.rate;
        if self.samples == 0.0 {
            self.samples = self.target_samples;
        }
    }

    /// One frame; also returns the duck dip in dB for the GUI.
    pub fn process(&mut self, input: Frame) -> (Frame, f64) {
        let s = &self.settings;
        let dip_db = self.ducker.process(input, s.duck, s.duck_threshold_db);
        self.samples = self.target_samples + (self.samples - self.target_samples) * self.glide;
        let offset = self.wobble.next(s.wobble) * self.rate;
        // Read before writing, so a distance of d − 1 is an echo d samples late.
        let distance = (self.samples + offset - 1.0).max(0.0);
        let echo: Frame = [0, 1].map(|channel| self.tones[channel].process(self.lines[channel].read(distance)));
        let feedback = s.feedback.clamp(0.0, MAX_FEEDBACK);
        if s.ping_pong {
            // Mono into the left line; each side feeds the other, so repeats alternate L, R, L…
            self.lines[0].push(0.5 * (input[0] + input[1]) + feedback * echo[1]);
            self.lines[1].push(feedback * echo[0]);
        } else {
            for channel in 0..2 {
                self.lines[channel].push(input[channel] + feedback * echo[channel]);
            }
        }
        let width = s.width.clamp(0.0, 1.0);
        let (near, far) = (0.5 * (1.0 + width), 0.5 * (1.0 - width));
        let gain = s.echo_gain() * db_to_gain(-dip_db);
        let dry = if s.mode == Mode::Insert { input } else { [0.0; 2] };
        let output = [dry[0] + gain * (near * echo[0] + far * echo[1]), dry[1] + gain * (near * echo[1] + far * echo[0])];
        (output, dip_db)
    }
}

#[cfg(test)]
pub mod test_signals {
    pub use polish_dsp::test_signals::{RATE, sine_sample as sine};

    pub fn rms_db(signal: &[f64]) -> f64 {
        let power = signal.iter().map(|x| x * x).sum::<f64>() / signal.len().max(1) as f64;
        10.0 * power.max(1e-30).log10()
    }
}

#[cfg(test)]
mod tests {
    use super::test_signals::{RATE, sine};
    use super::time::{Feel, Note};
    use super::*;

    /// Filters wide open, echoes at 0 dB, so levels are easy to read.
    fn plain() -> Settings {
        Settings { tone: ToneSettings { low_cut_hz: 20.0, high_cut_hz: 20_000.0, drive: 0.0 }, echo_level_db: 0.0, mode: Mode::Send, ..Settings::default() }
    }

    fn impulse(settings: &Settings, tempo: f64, seconds: f64) -> Vec<Frame> {
        let mut engine = Engine::new(RATE);
        engine.configure(settings, tempo);
        (0..(seconds * RATE) as usize).map(|n| engine.process(if n == 0 { [1.0; 2] } else { [0.0; 2] }).0).collect()
    }

    /// Peaks (index, value) of one channel above `floor`, at least 10 ms apart.
    fn peaks(response: &[Frame], channel: usize, floor: f64) -> Vec<(usize, f64)> {
        let mut found: Vec<(usize, f64)> = Vec::new();
        for (n, frame) in response.iter().enumerate() {
            let x = frame[channel].abs();
            if x < floor {
                continue;
            }
            match found.last_mut() {
                Some(last) if n - last.0 < (0.01 * RATE) as usize => {
                    if x > last.1 {
                        *last = (n, x);
                    }
                }
                _ => found.push((n, x)),
            }
        }
        found
    }

    #[test]
    fn echoes_land_on_the_note() {
        for (note, feel, expected_s) in [(Note::Quarter, Feel::Straight, 0.5), (Note::Eighth, Feel::Dotted, 0.375), (Note::Eighth, Feel::Triplet, 1.0 / 6.0)] {
            let s = Settings { time: TimeSettings { note, feel, ..TimeSettings::default() }, feedback: 0.0, ..plain() };
            let first = peaks(&impulse(&s, 120.0, 1.0), 0, 0.1)[0].0;
            let expected = (expected_s * RATE).round() as usize;
            assert!(first.abs_diff(expected) <= 1, "{note:?} {feel:?}: {first} vs {expected}");
        }
    }

    #[test]
    fn each_repeat_is_feedback_quieter() {
        let s = Settings { feedback: 0.5, ..plain() };
        let found = peaks(&impulse(&s, 120.0, 2.2), 0, 1e-3);
        let ratio_db = 20.0 * (found[1].1 / found[0].1).log10();
        println!("feedback 50 %: second echo {ratio_db:+.2} dB against the first");
        assert!((ratio_db - 20.0 * 0.5f64.log10()).abs() < 0.2, "{ratio_db}");
    }

    #[test]
    fn highest_feedback_with_drive_stays_bounded() {
        let s = Settings { feedback: MAX_FEEDBACK, tone: ToneSettings { drive: 1.0, ..ToneSettings::default() }, time: TimeSettings { note: Note::Sixteenth, ..TimeSettings::default() }, ..plain() };
        let mut engine = Engine::new(RATE);
        engine.configure(&s, 120.0);
        let mut peak: f64 = 0.0;
        for n in 0..(60.0 * RATE) as usize {
            let x = if n < RATE as usize { sine(220.0, 0.9, n) } else { 0.0 };
            let (y, _) = engine.process([x, x]);
            assert!(y[0].is_finite() && y[1].is_finite());
            peak = peak.max(y[0].abs());
        }
        println!("feedback 95 % + drive 100 %: peak {peak:.2} over 60 s");
        assert!(peak < 2.0, "{peak}");
    }

    #[test]
    fn ping_pong_alternates_sides_and_width_zero_is_mono() {
        let s = Settings { ping_pong: true, feedback: 0.5, ..plain() };
        let response = impulse(&s, 120.0, 1.2);
        let (left, right) = (peaks(&response, 0, 1e-3), peaks(&response, 1, 1e-3));
        let half_second = (0.5 * RATE) as usize;
        assert!(left[0].0.abs_diff(half_second) <= 1 && right[0].0.abs_diff(2 * half_second) <= 1, "{left:?} {right:?}");
        assert!(response[half_second - 50..half_second + 50].iter().all(|f| f[1].abs() < 1e-9));
        let narrow = impulse(&Settings { width: 0.0, ..s }, 120.0, 1.2);
        assert!(narrow.iter().all(|f| (f[0] - f[1]).abs() < 1e-12));
    }

    #[test]
    fn wobble_bends_the_echo_by_the_set_pitch_swing() {
        for amount in [0.0, 0.25, 1.0] {
            let s = Settings { wobble: amount, feedback: 0.0, time: TimeSettings { sync: false, free_ms: 50.0, ..TimeSettings::default() }, ..plain() };
            let mut engine = Engine::new(RATE);
            engine.configure(&s, 120.0);
            let output: Vec<f64> = (0..(60.0 * RATE) as usize).map(|n| engine.process([sine(1_000.0, 0.5, n); 2]).0[0]).collect();
            // Instantaneous frequency from rising zero crossings (linearly interpolated), after the glide.
            let crossings: Vec<f64> = (RATE as usize..output.len() - 1)
                .filter(|&n| output[n] <= 0.0 && output[n + 1] > 0.0)
                .map(|n| n as f64 + output[n] / (output[n] - output[n + 1]))
                .collect();
            let swing = crossings.windows(2).map(|w| (RATE / (w[1] - w[0]) / 1_000.0 - 1.0).abs()).fold(0.0, f64::max);
            let expected = amount * wobble::MAX_PITCH_SWING;
            println!("wobble {:.0} %: peak pitch swing {:.3} % (set {:.3} %)", amount * 100.0, swing * 100.0, expected * 100.0);
            assert!((swing - expected).abs() <= 0.1 * expected + 2e-5, "{swing} vs {expected}");
        }
    }

    #[test]
    fn ducking_dips_the_echoes_only() {
        let s = Settings { duck: 1.0, feedback: 0.0, mode: Mode::Insert, time: TimeSettings { sync: false, free_ms: 100.0, ..TimeSettings::default() }, ..plain() };
        let mut ducked = Engine::new(RATE);
        ducked.configure(&s, 120.0);
        let mut open = Engine::new(RATE);
        open.configure(&Settings { duck: 0.0, ..s }, 120.0);
        let mut difference_db = 0.0;
        for n in 0..RATE as usize {
            let x = sine(440.0, 0.25, n);
            let (a, dip) = ducked.process([x, x]);
            let (b, _) = open.process([x, x]);
            difference_db = dip;
            // Echo = output − dry.
            if n == RATE as usize - 1 {
                let ratio = 20.0 * ((a[0] - x).abs() / (b[0] - x).abs()).log10();
                println!("duck 100 %: echo {ratio:+.1} dB, reported dip {dip:.1} dB");
                assert!((ratio + duck::MAX_DIP_DB).abs() < 0.2, "{ratio}");
            }
        }
        assert!((difference_db - duck::MAX_DIP_DB).abs() < 0.1);
    }

    #[test]
    fn send_has_no_dry_and_insert_with_echo_off_is_the_input_untouched() {
        let send = impulse(&Settings { feedback: 0.0, ..plain() }, 120.0, 0.1);
        assert_eq!(send[0], [0.0; 2]);
        let s = Settings { echo_level_db: ECHO_OFF_DB, mode: Mode::Insert, ..Settings::default() };
        let mut engine = Engine::new(RATE);
        engine.configure(&s, 120.0);
        // Zero latency, as reported to the host: every output sample is the same sample's input.
        assert_eq!(LATENCY_SAMPLES, 0);
        assert!((0..RATE as usize).all(|n| {
            let x = [sine(440.0, 0.5, n), sine(660.0, 0.3, n)];
            engine.process(x).0 == x
        }));
    }
}
