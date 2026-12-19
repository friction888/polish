//! Pitch correction (Polish Vocal part 2): a YIN detector and a TD-PSOLA shifter. Numbers and sources:
//! RESEARCH.md "Part 2".
//!
//! The output runs a fixed `latency_samples` behind the input, so the detector measures each stretch
//! before its grains are placed (look-ahead for free) and the latency never changes. Formants stay
//! where they are because every grain plays at its own speed; only the spacing of the grains changes.

use nice_plug::prelude::Enum;
use std::collections::VecDeque;
use std::f64::consts::PI;

/// Lowest and highest note the detector looks for: C2 (under a bass's E2) to C#6 (over a soprano's C6).
pub const LOWEST_HZ: f64 = 65.0;
pub const HIGHEST_HZ: f64 = 1_100.0;
/// YIN's absolute threshold on the normalised difference (practice 0.10–0.15; 0.15 keeps breathy notes).
const YIN_THRESHOLD: f64 = 0.15;
/// Quieter frames count as unvoiced.
const VOICED_ABOVE_DB: f64 = -50.0;
/// The detector runs every 5.3 ms.
const HOP_SECONDS: f64 = 256.0 / 48_000.0;
/// Natural follows the note centre: the pitch through two one-poles at 3 Hz keeps 80 % of a 6 Hz vibrato
/// out of the correction.
const CENTRE_HZ: f64 = 3.0;
/// A note must be this much closer to another scale note before the target moves (no flicker at borders).
const HYSTERESIS_SEMITONES: f64 = 0.15;
/// Grain spacing while unvoiced (consonants, breaths, silence pass through unchanged).
const UNVOICED_PERIOD_SECONDS: f64 = 0.005;
/// Grains span 2 periods; the nearest analysis mark may lie half a period after a grain's centre, so the
/// output needs 2.5 of the longest periods of input in hand.
const LATENCY_PERIODS: f64 = 2.5;
const A4_MIDI: f64 = 69.0;
const A4_HZ: f64 = 440.0;
/// Room in the rings beyond the latency (grains, the detector window).
const SPARE_PERIODS: f64 = 4.0;
/// Pitch points kept for the GUI between two blocks (the GUI keeps its own history).
pub const TRACE_CAPACITY: usize = 512;

/// Fixed delay of the corrected voice at `rate`.
pub fn latency_samples(rate: f64) -> usize {
    (LATENCY_PERIODS * rate / LOWEST_HZ).ceil() as usize
}

pub fn hz_to_midi(hz: f64) -> f64 {
    A4_MIDI + 12.0 * (hz / A4_HZ).log2()
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    C,
    #[name = "C#"]
    CSharp,
    D,
    #[name = "Eb"]
    EFlat,
    E,
    F,
    #[name = "F#"]
    FSharp,
    G,
    #[name = "Ab"]
    AFlat,
    A,
    #[name = "Bb"]
    BFlat,
    B,
}

impl Key {
    pub const ALL: [Key; 12] = [
        Key::C,
        Key::CSharp,
        Key::D,
        Key::EFlat,
        Key::E,
        Key::F,
        Key::FSharp,
        Key::G,
        Key::AFlat,
        Key::A,
        Key::BFlat,
        Key::B,
    ];

    pub fn pitch_class(self) -> usize {
        Key::ALL.iter().position(|&key| key == self).unwrap_or(0)
    }

    pub fn name(self) -> &'static str {
        ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"][self.pitch_class()]
    }
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    Chromatic,
    Major,
    /// Natural minor.
    Minor,
}

impl Scale {
    /// Semitones above the key that belong to the scale.
    fn steps(self) -> &'static [usize] {
        match self {
            Scale::Chromatic => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
            Scale::Major => &[0, 2, 4, 5, 7, 9, 11],
            Scale::Minor => &[0, 2, 3, 5, 7, 8, 10],
        }
    }

    /// Whether MIDI note `note` belongs to this scale on `key`.
    pub fn contains(self, key: Key, note: i64) -> bool {
        self.steps().contains(&((note - key.pitch_class() as i64).rem_euclid(12) as usize))
    }
}

/// "A3" for MIDI note 57.
pub fn note_name(note: i64) -> String {
    format!("{}{}", Key::ALL[note.rem_euclid(12) as usize].name(), note.div_euclid(12) - 1)
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// Moves the centre of each note to the scale; vibrato and scoops stay.
    Natural,
    /// Holds every moment on the note: flat notes, no vibrato (the effect).
    Hard,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PitchSettings {
    pub on: bool,
    pub key: Key,
    pub scale: Scale,
    pub style: Style,
    /// Natural only: time constant of the correction, ms (0 = at once).
    pub speed_ms: f64,
}

impl Default for PitchSettings {
    fn default() -> Self {
        Self { on: false, key: Key::C, scale: Scale::Chromatic, style: Style::Natural, speed_ms: 20.0 }
    }
}

/// The scale note nearest `midi`, kept at `current` unless another is clearly nearer.
fn target_note(midi: f64, settings: &PitchSettings, current: Option<f64>) -> f64 {
    let in_scale = |note: i64| settings.scale.contains(settings.key, note);
    let base = midi.round() as i64;
    let nearest = (base - 2..=base + 2).filter(|&note| in_scale(note)).min_by(|&a, &b| (midi - a as f64).abs().total_cmp(&(midi - b as f64).abs())).unwrap_or(base) as f64;
    match current {
        Some(note) if in_scale(note as i64) && (midi - note).abs() < (midi - nearest).abs() + HYSTERESIS_SEMITONES => note,
        _ => nearest,
    }
}

/// YIN (de Cheveigné & Kawahara 2002): the period of `frame` in samples, or `None` when it is not
/// clearly periodic. `frame` must hold `window + longest + 1` samples; owns its scratch memory.
pub struct Yin {
    shortest: usize,
    longest: usize,
    difference: Vec<f64>,
}

impl Yin {
    pub fn new(rate: f64) -> Self {
        let longest = (rate / LOWEST_HZ).ceil() as usize;
        Self { shortest: (rate / HIGHEST_HZ).floor() as usize, longest, difference: vec![0.0; longest + 2] }
    }

    /// Samples a frame needs: one longest period to compare plus the longest lag.
    pub fn frame_length(&self) -> usize {
        2 * self.longest + 2
    }

    pub fn period(&mut self, frame: &[f64]) -> Option<f64> {
        let window = frame.len().checked_sub(self.longest + 2)?;
        let d = &mut self.difference;
        d[0] = 1.0;
        let mut running = 0.0;
        for lag in 1..d.len() {
            let sum: f64 = frame[..window].iter().zip(&frame[lag..lag + window]).map(|(a, b)| (a - b) * (a - b)).sum();
            running += sum;
            // Cumulative mean normalised difference.
            d[lag] = if running > 0.0 { sum * lag as f64 / running } else { 1.0 };
        }
        let mut lag = (self.shortest.max(2)..=self.longest).find(|&lag| d[lag] < YIN_THRESHOLD)?;
        while lag < self.longest && d[lag + 1] < d[lag] {
            lag += 1;
        }
        // Parabolic interpolation around the dip.
        let (before, at, after) = (d[lag - 1], d[lag], d[lag + 1]);
        let curvature = before - 2.0 * at + after;
        let offset = if curvature > 0.0 { 0.5 * (before - after) / curvature } else { 0.0 };
        Some(lag as f64 + offset.clamp(-0.5, 0.5))
    }
}

/// What the corrector measured at one hop, for the GUI: sung and corrected pitch (MIDI notes), NaN
/// while unvoiced.
pub type TracePoint = [f32; 2];

/// Turns detected pitches into a correction in semitones.
#[derive(Default)]
struct Tracker {
    centre: Option<[f64; 2]>,
    target: Option<f64>,
    correction: f64,
}

impl Tracker {
    fn update(&mut self, midi: Option<f64>, settings: &PitchSettings, hop_seconds: f64) -> f64 {
        let Some(midi) = midi else {
            *self = Self::default();
            return 0.0;
        };
        let centre_coefficient = 1.0 - (-2.0 * PI * CENTRE_HZ * hop_seconds).exp();
        let centre = self.centre.get_or_insert([midi; 2]);
        centre[0] += centre_coefficient * (midi - centre[0]);
        centre[1] += centre_coefficient * (centre[0] - centre[1]);
        let followed = match settings.style {
            Style::Natural => centre[1],
            Style::Hard => midi,
        };
        let target = target_note(followed, settings, self.target);
        self.target = Some(target);
        let wanted = target - followed;
        let speed_seconds = settings.speed_ms / 1000.0;
        self.correction = match settings.style {
            Style::Natural if speed_seconds > 0.0 => self.correction + (1.0 - (-hop_seconds / speed_seconds).exp()) * (wanted - self.correction),
            _ => wanted,
        };
        self.correction
    }
}

/// One detector result, placed at the middle of the frame it measured.
#[derive(Clone, Copy)]
struct Stamp {
    time: f64,
    /// Samples; `None` while unvoiced.
    period: Option<f64>,
    correction: f64,
}

#[derive(Clone, Copy)]
struct Mark {
    time: f64,
    period: f64,
    ratio: f64,
}

pub struct PitchCorrector {
    rate: f64,
    latency: usize,
    hop: usize,
    yin: Yin,
    frame: Vec<f64>,
    tracker: Tracker,
    /// Input and output rings, indexed by absolute sample time modulo their length.
    input: [Vec<f64>; 2],
    output: [Vec<f64>; 2],
    mask: usize,
    /// Samples pushed so far.
    now: u64,
    stamps: VecDeque<Stamp>,
    marks: VecDeque<Mark>,
    next_analysis: f64,
    next_synthesis: f64,
    was_on: bool,
    trace: Vec<TracePoint>,
    unvoiced_period: f64,
}

impl PitchCorrector {
    pub fn new(rate: f64) -> Self {
        let latency = latency_samples(rate);
        let yin = Yin::new(rate);
        let size = (latency + yin.frame_length() + (SPARE_PERIODS * rate / LOWEST_HZ) as usize).next_power_of_two();
        let longest = rate / LOWEST_HZ;
        let unvoiced_period = (UNVOICED_PERIOD_SECONDS * rate).round();
        // Enough marks and stamps for everything between the output and the input, with room.
        let marks = ((latency as f64 + 4.0 * longest) / (rate / HIGHEST_HZ)) as usize;
        Self {
            rate,
            latency,
            hop: ((HOP_SECONDS * rate).round() as usize).max(1),
            frame: vec![0.0; yin.frame_length()],
            yin,
            tracker: Tracker::default(),
            input: [vec![0.0; size], vec![0.0; size]],
            output: [vec![0.0; size], vec![0.0; size]],
            mask: size - 1,
            now: 0,
            stamps: VecDeque::with_capacity(size / 64),
            marks: VecDeque::with_capacity(marks),
            next_analysis: 0.0,
            next_synthesis: 0.0,
            was_on: false,
            trace: Vec::with_capacity(TRACE_CAPACITY),
            unvoiced_period,
        }
    }

    pub fn latency(&self) -> usize {
        self.latency
    }

    /// The correction the tracker asks for right now, semitones.
    pub fn correction_semitones(&self) -> f64 {
        self.tracker.correction
    }

    /// Pitch points since the last call (oldest first).
    pub fn trace(&mut self) -> &mut Vec<TracePoint> {
        &mut self.trace
    }

    /// One stereo frame in, the frame `latency` samples ago out (corrected when `settings` is given).
    pub fn process(&mut self, frame: [f64; 2], settings: Option<&PitchSettings>) -> [f64; 2] {
        let now = self.now as usize;
        for channel in 0..2 {
            self.input[channel][now & self.mask] = frame[channel];
        }
        self.now += 1;
        let Some(settings) = settings else {
            self.was_on = false;
            return self.delayed_input();
        };
        if !self.was_on {
            self.start();
        }
        if self.now.is_multiple_of(self.hop as u64) && self.now as usize >= self.frame.len() {
            self.detect(settings);
        }
        self.place_analysis_marks();
        self.place_grains();
        let out_time = self.out_time();
        if out_time < 0 {
            return [0.0; 2];
        }
        let index = out_time as usize & self.mask;
        std::array::from_fn(|channel| std::mem::take(&mut self.output[channel][index]))
    }

    fn out_time(&self) -> i64 {
        self.now as i64 - 1 - self.latency as i64
    }

    fn delayed_input(&self) -> [f64; 2] {
        let out_time = self.out_time();
        if out_time < 0 {
            return [0.0; 2];
        }
        std::array::from_fn(|channel| self.input[channel][out_time as usize & self.mask])
    }

    /// Switched on: start both mark streams at the next output sample with nothing pending.
    fn start(&mut self) {
        self.was_on = true;
        self.tracker = Tracker::default();
        self.stamps.clear();
        self.marks.clear();
        self.output.iter_mut().for_each(|ring| ring.fill(0.0));
        let start = (self.out_time() + 1).max(0) as f64;
        self.next_analysis = start;
        self.next_synthesis = start;
    }

    fn detect(&mut self, settings: &PitchSettings) {
        let end = self.now as usize;
        let length = self.frame.len();
        for (n, sample) in self.frame.iter_mut().enumerate() {
            let index = (end - length + n) & self.mask;
            *sample = 0.5 * (self.input[0][index] + self.input[1][index]);
        }
        let power = self.frame.iter().map(|x| x * x).sum::<f64>() / length as f64;
        let loud_enough = 10.0 * (power + 1e-30).log10() > VOICED_ABOVE_DB;
        let period = if loud_enough { self.yin.period(&self.frame) } else { None };
        let midi = period.map(|period| hz_to_midi(self.rate / period));
        let correction = self.tracker.update(midi, settings, self.hop as f64 / self.rate);
        // YIN compares the first `window` samples with the ones a period later: that span's middle is
        // the moment it measured.
        let window = (length - self.yin.longest - 2) as f64;
        let time = (end - length) as f64 + 0.5 * (window + period.unwrap_or(self.yin.longest as f64));
        if self.stamps.len() == self.stamps.capacity() {
            self.stamps.pop_front();
        }
        self.stamps.push_back(Stamp { time, period, correction });
        // Stamps older than everything still to be placed are no longer needed.
        while self.stamps.len() > 1 && self.stamps[1].time < self.next_analysis.min(self.next_synthesis) - self.rate / LOWEST_HZ {
            self.stamps.pop_front();
        }
        if self.trace.len() < TRACE_CAPACITY {
            self.trace.push(midi.map_or([f32::NAN; 2], |midi| [midi as f32, (midi + correction) as f32]));
        }
    }

    /// The measurement at `time`: interpolated between the two stamps around it while both are voiced
    /// (a vibrato's correction must not lag by half a hop), else the nearest earlier stamp.
    fn stamp_at(&self, time: f64) -> Option<Stamp> {
        let after = self.stamps.iter().position(|stamp| stamp.time > time);
        let before = match after {
            Some(0) => return self.stamps.front().copied(),
            Some(index) => self.stamps[index - 1],
            None => return self.stamps.back().copied(),
        };
        let next = self.stamps[after.unwrap_or(0)];
        let (Some(from), Some(to)) = (before.period, next.period) else {
            return Some(before);
        };
        let share = (time - before.time) / (next.time - before.time);
        Some(Stamp { time, period: Some(from + share * (to - from)), correction: before.correction + share * (next.correction - before.correction) })
    }

    /// Analysis marks one period apart, up to the newest measured moment (each mark takes the period and
    /// correction measured at its own time, or the vibrato's correction would arrive late).
    fn place_analysis_marks(&mut self) {
        let newest = self.stamps.back().map_or((self.now - 1) as f64, |stamp| stamp.time);
        while self.next_analysis <= newest {
            let stamp = self.stamp_at(self.next_analysis);
            let (period, ratio) = match stamp.and_then(|stamp| stamp.period.map(|period| (period, stamp.correction))) {
                Some((period, correction)) => (period, 2f64.powf(correction / 12.0)),
                None => (self.unvoiced_period, 1.0),
            };
            if self.marks.len() == self.marks.capacity() {
                self.marks.pop_front();
            }
            self.marks.push_back(Mark { time: self.next_analysis, period, ratio });
            self.next_analysis += period;
        }
    }

    fn nearest_mark(&self, time: f64) -> Option<Mark> {
        self.marks.iter().min_by(|a, b| (a.time - time).abs().total_cmp(&(b.time - time).abs())).copied()
    }

    /// Overlap-adds every grain whose start the output has reached.
    fn place_grains(&mut self) {
        let out_time = self.out_time() as f64;
        while let Some(mark) = self.nearest_mark(self.next_synthesis) {
            let centre = self.next_synthesis;
            let marked_past_centre = self.marks.back().is_some_and(|last| last.time >= centre);
            if centre - mark.period > out_time || !marked_past_centre {
                break;
            }
            // A grain must have all its input already: mark + period ≤ now.
            if mark.time + mark.period > (self.now - 1) as f64 {
                break;
            }
            let spacing = mark.period / mark.ratio;
            self.add_grain(centre, mark, spacing / mark.period);
            self.next_synthesis += spacing;
            while self.marks.len() > 1 && self.marks[0].time + self.marks[0].period < centre - 2.0 * mark.period {
                self.marks.pop_front();
            }
        }
    }

    /// The input around `mark` under a 2-period Hann window, centred at `centre` in the output.
    fn add_grain(&mut self, centre: f64, mark: Mark, gain: f64) {
        let first = (centre - mark.period).floor() as i64 + 1;
        let last = (centre + mark.period).ceil() as i64 - 1;
        let out_time = self.out_time();
        for time in first.max(out_time).max(0)..=last {
            let offset = time as f64 - centre;
            let window = 0.5 * (1.0 + (PI * offset / mark.period).cos()) * gain;
            let source = mark.time + offset;
            for channel in 0..2 {
                let sample = self.read(channel, source);
                self.output[channel][time as usize & self.mask] += window * sample;
            }
        }
    }

    /// Input at a fractional time (4-point Hermite).
    fn read(&self, channel: usize, time: f64) -> f64 {
        let whole = time.floor();
        let fraction = time - whole;
        let at = |offset: i64| {
            let index = whole as i64 + offset;
            if index < 0 || index >= self.now as i64 { 0.0 } else { self.input[channel][index as usize & self.mask] }
        };
        let (y0, y1, y2, y3) = (at(-1), at(0), at(1), at(2));
        if fraction == 0.0 {
            return y1;
        }
        let c1 = 0.5 * (y2 - y0);
        let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
        ((c3 * fraction + c2) * fraction + c1) * fraction + y1
    }
}

/// Krumhansl–Kessler probe-tone profiles (1982), tonic first.
const MAJOR_PROFILE: [f64; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
const MINOR_PROFILE: [f64; 12] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];

/// Krumhansl–Schmuckler: the key and scale whose profile correlates best with a duration-weighted
/// pitch-class histogram, and that correlation.
pub fn find_key(histogram: &[f64; 12]) -> (Key, Scale, f64) {
    let correlation = |profile: &[f64; 12], tonic: usize| {
        let rotated: [f64; 12] = std::array::from_fn(|pc| profile[(pc + 12 - tonic) % 12]);
        pearson(histogram, &rotated)
    };
    let mut best = (Key::C, Scale::Major, f64::MIN);
    for (tonic, &key) in Key::ALL.iter().enumerate() {
        for (scale, profile) in [(Scale::Major, &MAJOR_PROFILE), (Scale::Minor, &MINOR_PROFILE)] {
            let r = correlation(profile, tonic);
            if r > best.2 {
                best = (key, scale, r);
            }
        }
    }
    best
}

fn pearson(a: &[f64; 12], b: &[f64; 12]) -> f64 {
    let mean = |v: &[f64; 12]| v.iter().sum::<f64>() / 12.0;
    let (mean_a, mean_b) = (mean(a), mean(b));
    let (mut product, mut square_a, mut square_b) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        product += (x - mean_a) * (y - mean_b);
        square_a += (x - mean_a).powi(2);
        square_b += (y - mean_b).powi(2);
    }
    product / (square_a * square_b).sqrt().max(1e-30)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::test_signal::{Noise, RATE};
    use std::f64::consts::TAU;

    /// A sung-like tone: harmonics up to 5 kHz at 1/h under one formant at `formant_hz`, its pitch
    /// following `f0(t)`.
    fn voice(seconds: f64, formant_hz: f64, f0: impl Fn(f64) -> f64) -> Vec<f64> {
        let mut phase = 0.0;
        (0..(seconds * RATE) as usize)
            .map(|n| {
                let hz = f0(n as f64 / RATE);
                phase = (phase + TAU * hz / RATE) % (TAU * 1_000.0);
                let harmonics = (5_000.0 / hz) as usize;
                0.1 * (1..=harmonics)
                    .map(|h| {
                        let envelope = 0.1 + 1.0 / (1.0 + ((h as f64 * hz - formant_hz) / 150.0).powi(2));
                        envelope / h as f64 * (h as f64 * phase).sin()
                    })
                    .sum::<f64>()
            })
            .collect()
    }

    fn correct(input: &[f64], settings: &PitchSettings) -> Vec<f64> {
        let mut corrector = PitchCorrector::new(RATE);
        let latency = corrector.latency();
        let mut out: Vec<f64> = input.iter().chain(std::iter::repeat_n(&0.0, latency)).map(|&x| corrector.process([x, x], Some(settings))[0]).collect();
        out.drain(..latency);
        out
    }

    /// Pitch (MIDI) every 256 samples from `from` seconds on.
    fn track(signal: &[f64], from: f64) -> Vec<f64> {
        let mut yin = Yin::new(RATE);
        let length = yin.frame_length();
        ((from * RATE) as usize..signal.len() - length).step_by(256).filter_map(|start| yin.period(&signal[start..start + length])).map(|period| hz_to_midi(RATE / period)).collect()
    }

    fn mean(values: &[f64]) -> f64 {
        values.iter().sum::<f64>() / values.len() as f64
    }

    /// Half the peak-to-peak pitch swing, cents (outer 5 % cut).
    fn extent_cents(track: &[f64]) -> f64 {
        let mut sorted = track.to_vec();
        sorted.sort_by(f64::total_cmp);
        let at = |p: f64| sorted[((sorted.len() - 1) as f64 * p) as usize];
        50.0 * (at(0.95) - at(0.05))
    }

    const A3_HZ: f64 = 220.0;
    const A3_MIDI: f64 = 57.0;

    #[test]
    fn yin_finds_a_sine_within_a_cent() {
        let mut yin = Yin::new(RATE);
        for hz in [82.0, 110.0, 220.0, 440.0, 1_000.0] {
            let frame: Vec<f64> = (0..yin.frame_length()).map(|n| 0.5 * (TAU * hz * n as f64 / RATE).sin()).collect();
            let found = RATE / yin.period(&frame).expect("periodic");
            let cents = 1200.0 * (found / hz).log2();
            println!("YIN: {hz} Hz sine read {found:.2} Hz ({cents:+.2} cents)");
            assert!(cents.abs() < 1.0, "{hz} Hz: {cents:+.2} cents");
        }
        let mut noise = Noise::default();
        let frame: Vec<f64> = (0..yin.frame_length()).map(|_| noise.next()).collect();
        assert!(yin.period(&frame).is_none(), "noise is not pitched");
    }

    #[test]
    fn a_detuned_note_lands_on_the_scale_note() {
        for (style, cents_off) in [(Style::Natural, 30.0), (Style::Natural, -40.0), (Style::Hard, 35.0)] {
            let hz = A3_HZ * 2f64.powf(cents_off / 1200.0);
            let input = voice(1.5, 800.0, |_| hz);
            let settings = PitchSettings { on: true, style, ..PitchSettings::default() };
            let out = correct(&input, &settings);
            let error = 100.0 * (mean(&track(&out, 0.7)) - A3_MIDI);
            println!("{style:?}: {cents_off:+.0} cents off → {error:+.2} cents after correction");
            assert!(error.abs() < 5.0, "{style:?} {cents_off}: {error:+.2} cents");
        }
        // In A major a G (not in the scale) sung 20 cents sharp is 0.8 semitones under G# and 1.2 over
        // F#, so it goes to G#.
        let input = voice(1.5, 800.0, |_| 196.0 * 2f64.powf(20.0 / 1200.0));
        let settings = PitchSettings { on: true, key: Key::A, scale: Scale::Major, ..PitchSettings::default() };
        let landed = mean(&track(&correct(&input, &settings), 0.7));
        println!("A major: G +20 cents → {landed:.2} (G# = 56)");
        assert!((landed - 56.0).abs() < 0.05, "{landed:.2}");
    }

    #[test]
    fn natural_keeps_the_vibrato_and_hard_removes_it() {
        // 6 Hz vibrato (Prame: ≈ 6 Hz, ± 71 cents typical) around a sharp note. Hard snaps to whichever
        // note is nearest at each moment, so its vibrato stays inside ±50 cents of A3 (wider swings
        // jump between notes, which is the effect, not a failure). Natural keeps 80–120 % of the swing;
        // Hard leaves less than ±5 cents (half what experts hear, Larrouy-Maestri).
        for (style, sharp, depth) in [(Style::Natural, 25.0, 50.0), (Style::Hard, 10.0, 35.0)] {
            let f0 = |t: f64| A3_HZ * 2f64.powf((sharp + depth * (TAU * 6.0 * t).sin()) / 1200.0);
            let input = voice(2.5, 800.0, f0);
            let sung = extent_cents(&track(&input, 1.0));
            let out = correct(&input, &PitchSettings { on: true, style, ..PitchSettings::default() });
            let output = track(&out, 1.0);
            let left = extent_cents(&output);
            let centre = 100.0 * (mean(&output) - A3_MIDI);
            println!("{style:?}: vibrato ±{sung:.0} cents → ±{left:.1} cents ({:.0} % kept), centre {centre:+.1} cents", 100.0 * left / sung);
            match style {
                Style::Natural => assert!((0.8..=1.2).contains(&(left / sung)), "Natural kept {:.2}", left / sung),
                Style::Hard => assert!(left < 5.0, "Hard left ±{left:.1} cents"),
            }
            assert!(centre.abs() < 5.0, "{style:?}: centre {centre:+.1} cents");
        }
    }

    /// Power-weighted mean frequency between 300 Hz and 3 kHz (where the formant sits), Hz.
    fn centroid_hz(signal: &[f64]) -> f64 {
        let (mut weighted, mut total) = (0.0, 0.0);
        let mut hz = 300.0;
        while hz <= 3_000.0 {
            let (mut re, mut im) = (0.0, 0.0);
            for (n, x) in signal.iter().enumerate() {
                let window = 0.5 - 0.5 * (TAU * n as f64 / signal.len() as f64).cos();
                re += window * x * (TAU * hz * n as f64 / RATE).cos();
                im += window * x * (TAU * hz * n as f64 / RATE).sin();
            }
            let power = re * re + im * im;
            weighted += hz * power;
            total += power;
            hz += 10.0;
        }
        weighted / total
    }

    #[test]
    fn formants_stay_put() {
        // A low voice 40 cents flat: the correction raises it by 2.3 %; resampling would move the
        // 1 kHz formant just as much (Kewley-Port: F2 JND 1.1–1.3 %).
        let input = voice(1.5, 1_000.0, |_| 110.0 * 2f64.powf(-40.0 / 1200.0));
        let out = correct(&input, &PitchSettings { on: true, ..PitchSettings::default() });
        let segment = (0.8 * RATE) as usize..(1.3 * RATE) as usize;
        let reference = voice(1.5, 1_000.0, |_| 110.0);
        let (before, after) = (centroid_hz(&reference[segment.clone()]), centroid_hz(&out[segment]));
        let pitch = 100.0 * (mean(&track(&out, 0.8)) - hz_to_midi(110.0));
        let shift = 100.0 * (after / before - 1.0);
        println!("formants: centroid {before:.0} → {after:.0} Hz ({shift:+.2} %) after a 40-cent correction (now {pitch:+.1} cents off)");
        assert!(shift.abs() < 1.0, "{shift:+.2} %");
        assert!(pitch.abs() < 5.0, "{pitch:+.1} cents");
    }

    #[test]
    fn latency_is_fixed_and_unvoiced_audio_passes_unchanged() {
        assert_eq!(latency_samples(RATE), 1_847);
        let mut noise = Noise::default();
        let input: Vec<f64> = (0..(0.5 * RATE) as usize).map(|_| 0.3 * noise.next()).collect();
        for on in [false, true] {
            let mut corrector = PitchCorrector::new(RATE);
            let settings = PitchSettings { on: true, ..PitchSettings::default() };
            let out: Vec<f64> = input.iter().map(|&x| corrector.process([x, x], on.then_some(&settings))[0]).collect();
            let latency = corrector.latency();
            let worst = (latency..out.len()).map(|n| (out[n] - input[n - latency]).abs()).fold(0.0, f64::max);
            println!("unvoiced noise, pitch on = {on}: largest difference from the input {latency} samples earlier {worst:.1e}");
            assert!(worst < 1e-9, "{worst}");
        }
    }

    #[test]
    fn key_finder_names_the_key_of_a_scale_melody() {
        // Duration-weighted pitch classes of a melody in E minor (tonic and fifth longest).
        let steps = [(0, 4.0), (2, 1.0), (3, 2.0), (5, 1.0), (7, 3.0), (8, 1.0), (10, 1.0)];
        let mut histogram = [0.0; 12];
        for (step, weight) in steps {
            histogram[(Key::E.pitch_class() + step) % 12] += weight;
        }
        let (key, scale, r) = find_key(&histogram);
        println!("key finder: {} {scale:?} (r = {r:.2})", key.name());
        assert_eq!((key, scale), (Key::E, Scale::Minor));
        assert!(r > 0.8, "{r:.2}");
    }
}
