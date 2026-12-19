//! Polish Reverb's FDN engine, shared by every plugin that needs a reverb (Polish Reverb, Polish Vocal).
//! Design and sources: plugins/reverb/RESEARCH.md; chain: FAMILY_PLAN.md "Polish Reverb".
//!
//! Mono sum → pre-delay → input diffusion → 16-line FDN (+ early reflections for Room and Hall) →
//! low cut, high cut → width → equal-power mix with the dry input. Latency 0.

pub mod measure;

#[cfg(feature = "params")]
use nice_plug::prelude::Enum;
use crate::filters::{Filter, FractionalDelay};
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, TAU};

pub const LATENCY_SAMPLES: usize = 0;
const LINES: usize = 16;
pub const PRE_DELAY_MAX_MS: f64 = 250.0;
pub const DECAY_MIN_S: f64 = 0.2;
pub const DECAY_MAX_S: f64 = 12.0;
/// Size 0…1 scales every delay ×0.5…×1.5.
const SIZE_SCALE_MIN: f64 = 0.5;
const SIZE_SCALE_SPAN: f64 = 1.0;
const SIZE_SCALE_MAX: f64 = SIZE_SCALE_MIN + SIZE_SCALE_SPAN;
/// Damping 1 makes the high frequencies decay in 10 % of the set time.
const DAMPING_RATIO_SPAN: f64 = 0.9;
/// Transition of each line's damping shelf.
const DAMPING_SHELF_HZ: f64 = 3_000.0;
/// Dattorro's input diffusers: lengths in samples at his 29 761 Hz rate, and gains.
const DATTORRO_RATE: f64 = 29_761.0;
const DIFFUSER_SAMPLES: [f64; 4] = [142.0, 107.0, 379.0, 277.0];
const DIFFUSER_GAINS: [f64; 4] = [0.75, 0.75, 0.625, 0.625];
/// Dattorro's modulation excursion (8 samples at 29 761 Hz) and a spread of slow rates.
const MODULATION_DEPTH_S: f64 = 8.0 / DATTORRO_RATE;
const MODULATION_MIN_HZ: f64 = 0.3;
const MODULATION_MAX_HZ: f64 = 1.1;
const EARLY_TAPS: usize = 12;
/// Early reflections carry this much energy next to the tail's 1.0 (−6 dB).
const EARLY_ENERGY: f64 = 0.25;
const CUT_Q: f64 = FRAC_1_SQRT_2;
/// Size and pre-delay glide over about this long instead of jumping (a jump clicks).
const GLIDE_SECONDS: f64 = 0.1;
/// Loop gains and filters are recomputed this often (samples).
const CONTROL_BLOCK: usize = 32;

#[cfg_attr(feature = "params", derive(Enum))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    Room,
    Plate,
    Hall,
}

/// Delay lengths of one space at Size 50 % (RESEARCH.md table).
struct Shape {
    line_ms: (f64, f64),
    early_ms: Option<(f64, f64)>,
}

impl Space {
    fn shape(self) -> Shape {
        match self {
            Space::Room => Shape { line_ms: (8.0, 30.0), early_ms: Some((3.0, 35.0)) },
            Space::Plate => Shape { line_ms: (10.0, 40.0), early_ms: None },
            Space::Hall => Shape { line_ms: (25.0, 90.0), early_ms: Some((8.0, 90.0)) },
        }
    }
}

const LONGEST_LINE_MS: f64 = 90.0;
const LONGEST_EARLY_MS: f64 = 90.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub space: Space,
    pub pre_delay_ms: f64,
    /// T60 in seconds at low and middle frequencies.
    pub decay_s: f64,
    /// 0…1: how much faster the highs decay.
    pub damping: f64,
    pub size: f64,
    pub low_cut_hz: f64,
    pub high_cut_hz: f64,
    pub width: f64,
    pub mix: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            space: Space::Hall,
            pre_delay_ms: 20.0,
            decay_s: 1.8,
            damping: 0.3,
            size: 0.5,
            low_cut_hz: 150.0,
            high_cut_hz: 8_000.0,
            width: 1.0,
            mix: 0.2,
        }
    }
}

impl Settings {
    /// Polish Reverb's "Vocal plate" tone: Polish Vocal sets space, decay, pre-delay and level on top.
    pub const VOCAL: Settings = Settings {
        space: Space::Plate,
        pre_delay_ms: 30.0,
        decay_s: 1.6,
        damping: 0.25,
        size: 0.5,
        low_cut_hz: 200.0,
        high_cut_hz: 8_000.0,
        width: 1.0,
        mix: 1.0,
    };

    /// T60 of the high frequencies.
    pub fn high_decay_s(&self) -> f64 {
        self.decay_s * (1.0 - DAMPING_RATIO_SPAN * self.damping)
    }

    fn size_scale(&self) -> f64 {
        SIZE_SCALE_MIN + SIZE_SCALE_SPAN * self.size.clamp(0.0, 1.0)
    }

    /// Dry and wet gains of the equal-power mix.
    pub fn mix_gains(&self) -> (f64, f64) {
        let angle = self.mix.clamp(0.0, 1.0) * FRAC_PI_2;
        (angle.cos(), angle.sin())
    }
}

/// Schroeder allpass with a fixed delay.
struct Allpass {
    line: FractionalDelay,
    delay: usize,
    gain: f64,
}

impl Allpass {
    fn new(delay: usize, gain: f64) -> Self {
        Self { line: FractionalDelay::new(delay), delay, gain }
    }

    fn process(&mut self, x: f64) -> f64 {
        let delayed = self.line.at(self.delay - 1);
        let w = x + self.gain * delayed;
        self.line.push(w);
        delayed - self.gain * w
    }
}

/// In-place Hadamard transform, scaled to stay unitary.
fn hadamard(values: &mut [f64; LINES]) {
    let mut span = 1;
    while span < LINES {
        for start in (0..LINES).step_by(2 * span) {
            for i in start..start + span {
                let (a, b) = (values[i], values[i + span]);
                values[i] = a + b;
                values[i + span] = a - b;
            }
        }
        span *= 2;
    }
    let scale = 1.0 / (LINES as f64).sqrt();
    values.iter_mut().for_each(|v| *v *= scale);
}

/// ±1 from a row of the Hadamard matrix, so inputs and the two outputs are mutually orthogonal.
fn hadamard_sign(row: usize, column: usize) -> f64 {
    if (row & column).count_ones().is_multiple_of(2) { 1.0 } else { -1.0 }
}
const INPUT_ROW: usize = 0b0101;
const LEFT_ROW: usize = 0b0001;
const RIGHT_ROW: usize = 0b0010;

/// Where each line sits between its space's shortest and longest length (geometric spread).
fn line_position(line: usize) -> f64 {
    line as f64 / (LINES - 1) as f64
}

/// Early-reflection tap position in its window (golden-ratio spread) and sign, per channel.
fn early_tap(channel: usize, tap: usize) -> (f64, f64) {
    const GOLDEN: f64 = 0.618_033_988_75;
    let position = ((tap as f64 + 1.0) * GOLDEN + channel as f64 * 0.31).fract();
    let sign = if (tap + channel).is_multiple_of(2) { 1.0 } else { -1.0 };
    (position, sign)
}

/// Per-sample glide toward a target.
struct Glide {
    value: f64,
    coefficient: f64,
}

impl Glide {
    fn new(value: f64, rate: f64) -> Self {
        Self { value, coefficient: (-1.0 / (GLIDE_SECONDS * rate)).exp() }
    }

    fn next(&mut self, target: f64) -> f64 {
        self.value = target + (self.value - target) * self.coefficient;
        self.value
    }
}

/// Sine oscillator as a unit phasor rotated by a fixed step: one complex multiply per sample instead of
/// a `sin` and an `fmod`.
struct Quadrature {
    cos: f64,
    sin: f64,
    step_cos: f64,
    step_sin: f64,
}

impl Quadrature {
    fn new(phase: f64, step: f64) -> Self {
        Self { cos: phase.cos(), sin: phase.sin(), step_cos: step.cos(), step_sin: step.sin() }
    }

    /// Advances one step and returns the sine of the new phase.
    fn next_sin(&mut self) -> f64 {
        let cos = self.cos * self.step_cos - self.sin * self.step_sin;
        self.sin = self.sin * self.step_cos + self.cos * self.step_sin;
        self.cos = cos;
        self.sin
    }

    /// Pulls the phasor back to unit length so rounding can't grow or shrink the depth over time.
    fn renormalise(&mut self) {
        let scale = (self.cos * self.cos + self.sin * self.sin).sqrt().recip();
        self.cos *= scale;
        self.sin *= scale;
    }
}

pub struct Engine {
    rate: f64,
    pub settings: Settings,
    pre_delay: FractionalDelay,
    pre_delay_glide: Glide,
    size_glide: Glide,
    diffusers: Vec<Allpass>,
    lines: Vec<FractionalDelay>,
    /// Current line lengths in samples (without modulation).
    lengths: [f64; LINES],
    damping: [Filter; LINES],
    input_gain: f64,
    modulation: [Quadrature; LINES],
    modulation_depth: f64,
    /// `settings.mix` and its (dry, wet) gains, recomputed only when the mix changes.
    mix_gains: (f64, (f64, f64)),
    /// Early taps: delay after the pre-delay (samples) and gain, per channel.
    early: [[(f64, f64); EARLY_TAPS]; 2],
    low_cut: [Filter; 2],
    high_cut: [Filter; 2],
    until_control: usize,
    /// The first frame jumps straight to the settings instead of gliding from the defaults.
    fresh: bool,
}

impl Engine {
    pub fn new(rate: f64) -> Self {
        let settings = Settings::default();
        let samples = |ms: f64| (ms * 1e-3 * rate).ceil() as usize;
        let modulation_depth = MODULATION_DEPTH_S * rate;
        let longest_line = samples(LONGEST_LINE_MS * SIZE_SCALE_MAX) + modulation_depth.ceil() as usize;
        let pre_delay_capacity = samples(PRE_DELAY_MAX_MS + LONGEST_EARLY_MS * SIZE_SCALE_MAX);
        let diffusers = DIFFUSER_SAMPLES
            .iter()
            .zip(DIFFUSER_GAINS)
            .map(|(&length, gain)| Allpass::new(((length / DATTORRO_RATE * rate).round() as usize).max(1), gain))
            .collect();
        let modulation = std::array::from_fn(|line| {
            let hz = MODULATION_MIN_HZ + (MODULATION_MAX_HZ - MODULATION_MIN_HZ) * line_position((line * 7) % LINES);
            Quadrature::new(TAU * line_position(line), TAU * hz / rate)
        });
        let mut engine = Self {
            rate,
            settings,
            pre_delay: FractionalDelay::new(pre_delay_capacity),
            pre_delay_glide: Glide::new(settings.pre_delay_ms * 1e-3 * rate, rate),
            size_glide: Glide::new(settings.size_scale(), rate),
            diffusers,
            lines: (0..LINES).map(|_| FractionalDelay::new(longest_line)).collect(),
            lengths: [0.0; LINES],
            damping: [Filter::default(); LINES],
            input_gain: 0.0,
            modulation,
            modulation_depth,
            mix_gains: (settings.mix, settings.mix_gains()),
            early: [[(0.0, 0.0); EARLY_TAPS]; 2],
            low_cut: [Filter::default(); 2],
            high_cut: [Filter::default(); 2],
            until_control: 0,
            fresh: true,
        };
        engine.update_controls();
        engine
    }

    /// Lengths, loop gains, damping, early taps and cuts for the current settings and glide state.
    fn update_controls(&mut self) {
        let s = self.settings;
        let rate = self.rate;
        let scale = self.size_glide.value;
        let shape = s.space.shape();
        let (shortest, longest) = shape.line_ms;
        let mut mean_square_gain = 0.0;
        for line in 0..LINES {
            let ms = shortest * (longest / shortest).powf(line_position(line)) * scale;
            let length = ms * 1e-3 * rate;
            self.lengths[line] = length;
            // Jot: −60 dB per T60 on every path, whatever its length.
            let gain = |t60: f64| 10f64.powf(-3.0 * length / (t60 * rate));
            let (low, high) = (gain(s.decay_s), gain(s.high_decay_s()));
            let wc = TAU * DAMPING_SHELF_HZ;
            self.damping[line].retune(Filter::analog([low * wc, high, 0.0, 0.0], [wc, 1.0, 0.0, 0.0], 1, rate));
            mean_square_gain += low * low / LINES as f64;
        }
        // Lines hold input²/(1 − ḡ²) and lose ḡ² on the way out: this keeps the wet white-noise power
        // near 1 for any decay.
        self.input_gain = ((1.0 - mean_square_gain) / mean_square_gain).sqrt();

        self.early = match shape.early_ms {
            None => [[(0.0, 0.0); EARLY_TAPS]; 2],
            Some((first, last)) => std::array::from_fn(|channel| {
                let mut taps: [(f64, f64); EARLY_TAPS] = std::array::from_fn(|tap| {
                    let (position, sign) = early_tap(channel, tap);
                    let seconds = (first + (last - first) * position) * 1e-3 * scale;
                    (seconds * rate, sign * 10f64.powf(-3.0 * seconds / s.decay_s))
                });
                let energy: f64 = taps.iter().map(|(_, g)| g * g).sum();
                let normalise = (EARLY_ENERGY / energy).sqrt();
                taps.iter_mut().for_each(|(_, g)| *g *= normalise);
                taps
            }),
        };
        for channel in 0..2 {
            self.low_cut[channel].retune(Filter::high_pass(s.low_cut_hz, CUT_Q, rate));
            self.high_cut[channel].retune(Filter::low_pass(s.high_cut_hz, CUT_Q, rate));
        }
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], settings: &Settings) {
        self.settings = *settings;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let [out_l, out_r] = self.process_frame([*l as f64, *r as f64]);
            *l = out_l as f32;
            *r = out_r as f32;
        }
    }

    pub fn process_frame(&mut self, dry: [f64; 2]) -> [f64; 2] {
        let s = self.settings;
        let pre_delay_target = s.pre_delay_ms.clamp(0.0, PRE_DELAY_MAX_MS) * 1e-3 * self.rate;
        if self.fresh {
            self.fresh = false;
            self.size_glide.value = s.size_scale();
            self.pre_delay_glide.value = pre_delay_target;
            self.until_control = 0;
        }
        self.size_glide.next(s.size_scale());
        let pre_delay = self.pre_delay_glide.next(pre_delay_target);
        if self.until_control == 0 {
            self.update_controls();
            self.modulation.iter_mut().for_each(Quadrature::renormalise);
            self.until_control = CONTROL_BLOCK;
        }
        self.until_control -= 1;

        self.pre_delay.push(0.5 * (dry[0] + dry[1]));
        let delayed = self.pre_delay.read(pre_delay);
        let diffused = self.diffusers.iter_mut().fold(delayed, |x, allpass| allpass.process(x));

        let mut outputs = [0.0; LINES];
        for line in 0..LINES {
            let length = self.lengths[line] + self.modulation_depth * self.modulation[line].next_sin();
            outputs[line] = self.damping[line].process(self.lines[line].read(length - 1.0));
        }
        let mut wet = [0.0; 2];
        for (line, output) in outputs.iter().enumerate() {
            wet[0] += hadamard_sign(LEFT_ROW, line) * output;
            wet[1] += hadamard_sign(RIGHT_ROW, line) * output;
        }
        let mut feedback = outputs;
        hadamard(&mut feedback);
        let input = diffused * self.input_gain;
        for line in 0..LINES {
            self.lines[line].push(feedback[line] + hadamard_sign(INPUT_ROW, line) * input);
        }

        let output_scale = 1.0 / (LINES as f64).sqrt();
        if self.mix_gains.0 != s.mix {
            self.mix_gains = (s.mix, s.mix_gains());
        }
        let (dry_gain, wet_gain) = self.mix_gains.1;
        let mut channels = [0.0; 2];
        for channel in 0..2 {
            let early: f64 = self.early[channel].iter().map(|&(delay, gain)| gain * self.pre_delay.read(pre_delay + delay)).sum();
            let filtered = self.high_cut[channel].process(self.low_cut[channel].process(wet[channel] * output_scale + early));
            channels[channel] = filtered;
        }
        let mid = 0.5 * (channels[0] + channels[1]);
        let side = 0.5 * (channels[0] - channels[1]) * s.width.clamp(0.0, 1.0);
        [dry[0] * dry_gain + (mid + side) * wet_gain, dry[1] * dry_gain + (mid - side) * wet_gain]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    fn wet_only(settings: Settings) -> Settings {
        Settings { mix: 1.0, ..settings }
    }

    #[test]
    fn quadrature_oscillator_tracks_sin_for_ten_minutes() {
        let (phase, step) = (TAU * 0.3, TAU * 1.1 / RATE);
        let mut oscillator = Quadrature::new(phase, step);
        let mut max_error = 0.0f64;
        for n in 1..=(600.0 * RATE) as usize {
            if n % CONTROL_BLOCK == 0 {
                oscillator.renormalise();
            }
            max_error = max_error.max((oscillator.next_sin() - (phase + step * n as f64).sin()).abs());
        }
        // The depth is ~13 samples at 48 kHz, so this is far below a 1e-6-sample change in delay.
        assert!(max_error < 1e-8, "{max_error:e}");
    }

    #[test]
    fn hadamard_is_unitary() {
        let mut values: [f64; LINES] = std::array::from_fn(|i| (i as f64 * 1.3).sin());
        let before: f64 = values.iter().map(|v| v * v).sum();
        hadamard(&mut values);
        let after: f64 = values.iter().map(|v| v * v).sum();
        assert!((before - after).abs() < 1e-12);
    }

    #[test]
    fn allpass_is_flat() {
        let mut allpass = Allpass::new(37, 0.7);
        let response: Vec<f64> = (0..4096).map(|n| allpass.process(if n == 0 { 1.0 } else { 0.0 })).collect();
        let energy: f64 = response.iter().map(|x| x * x).sum();
        assert!((energy - 1.0).abs() < 1e-6, "{energy}");
    }

    #[test]
    fn mix_zero_passes_the_dry_signal() {
        let mut engine = Engine::new(RATE);
        let settings = Settings { mix: 0.0, ..Settings::default() };
        engine.settings = settings;
        for n in 0..2000 {
            let x = [(n as f64 * 0.01).sin(), (n as f64 * 0.013).cos()];
            let y = engine.process_frame(x);
            assert!((y[0] - x[0]).abs() < 1e-12 && (y[1] - x[1]).abs() < 1e-12);
        }
    }

    #[test]
    fn pre_delay_delays_the_first_wet_sample() {
        // Plate has no early reflections; its first wet sample comes through the diffusers and the
        // shortest line, so it can only arrive later than the pre-delay, never earlier.
        for pre_delay_ms in [0.0, 50.0] {
            let settings = wet_only(Settings { space: Space::Plate, pre_delay_ms, ..Settings::default() });
            let response = measure::impulse_response(&settings, RATE, 0.5);
            let first = response.iter().position(|f| f[0].abs() > 1e-9).unwrap();
            let expected = (pre_delay_ms * 1e-3 * RATE) as usize;
            assert!(first >= expected && first < expected + (0.02 * RATE) as usize, "{pre_delay_ms} ms: first at {first}");
        }
        // Hall's earliest reflection lands at pre-delay + its first tap.
        let settings = wet_only(Settings { pre_delay_ms: 50.0, ..Settings::default() });
        let response = measure::impulse_response(&settings, RATE, 0.5);
        let first = response.iter().position(|f| f[0].abs() > 1e-9).unwrap();
        assert!(first >= (0.05 * RATE) as usize - 2, "hall first at {first}");
    }

    #[test]
    fn measured_decay_matches_the_setting_in_every_space() {
        for space in [Space::Room, Space::Plate, Space::Hall] {
            for decay_s in [0.5, 1.8, 4.0] {
                let settings = wet_only(Settings { space, decay_s, damping: 0.0, pre_delay_ms: 0.0, low_cut_hz: 20.0, high_cut_hz: 20_000.0, ..Settings::default() });
                let t30 = measure::t30(&settings, RATE, None);
                let error = (t30 - decay_s).abs() / decay_s;
                assert!(error < 0.1, "{space:?} {decay_s} s: measured {t30:.2} s");
            }
        }
    }

    #[test]
    fn damping_shortens_the_high_decay() {
        let settings = wet_only(Settings { damping: 0.5, decay_s: 2.0, pre_delay_ms: 0.0, low_cut_hz: 20.0, high_cut_hz: 20_000.0, ..Settings::default() });
        let low = measure::t30(&settings, RATE, Some(500.0));
        let high = measure::t30(&settings, RATE, Some(8_000.0));
        let expected = settings.high_decay_s();
        assert!((low - 2.0).abs() / 2.0 < 0.1, "500 Hz: {low:.2} s");
        assert!((high - expected).abs() / expected < 0.15, "8 kHz: {high:.2} s, set {expected:.2} s");
    }

    #[test]
    fn longest_decay_stays_stable_and_finite() {
        let mut engine = Engine::new(RATE);
        engine.settings = wet_only(Settings { decay_s: DECAY_MAX_S, damping: 0.0, size: 1.0, low_cut_hz: 20.0, high_cut_hz: 20_000.0, ..Settings::default() });
        let mut noise = 1u32;
        let mut peak: f64 = 0.0;
        for n in 0..(30.0 * RATE) as usize {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            // Full-scale noise for 5 s, then silence.
            let x = if n < (5.0 * RATE) as usize { (noise as f64 / u32::MAX as f64) * 2.0 - 1.0 } else { 0.0 };
            let y = engine.process_frame([x, x]);
            assert!(y[0].is_finite() && y[1].is_finite());
            peak = peak.max(y[0].abs()).max(y[1].abs());
        }
        assert!(peak < 8.0, "peak {peak}");
    }

    #[test]
    fn wet_level_hardly_depends_on_decay() {
        let level = |decay_s: f64| {
            let settings = wet_only(Settings { decay_s, damping: 0.0, low_cut_hz: 20.0, high_cut_hz: 20_000.0, ..Settings::default() });
            let response = measure::impulse_response(&settings, RATE, decay_s * 1.2 + 0.2);
            10.0 * response.iter().map(|f| 0.5 * (f[0] * f[0] + f[1] * f[1])).sum::<f64>().log10()
        };
        for decay_s in [0.3, 1.0, 3.0, 10.0] {
            let db = level(decay_s);
            assert!(db.abs() < 3.0, "{decay_s} s: {db:.1} dB");
        }
    }

    #[test]
    fn cuts_attenuate_outside_the_band() {
        // Same sine with the cuts open and closed, so the reverb's own modes cancel out.
        let open = wet_only(Settings { low_cut_hz: 20.0, high_cut_hz: 20_000.0, ..Settings::default() });
        let cut = Settings { low_cut_hz: 400.0, high_cut_hz: 4_000.0, ..open };
        let attenuation = |hz: f64| measure::sine_gain_db(&open, RATE, hz) - measure::sine_gain_db(&cut, RATE, hz);
        // 2nd order: −12 dB per octave, two octaves out ≈ −24 dB; one octave inside ≈ 0 dB.
        assert!(attenuation(100.0) > 18.0, "100 Hz only {:.1} dB down", attenuation(100.0));
        assert!(attenuation(16_000.0) > 18.0, "16 kHz only {:.1} dB down", attenuation(16_000.0));
        assert!(attenuation(1_200.0).abs() < 1.5, "1.2 kHz changed {:.1} dB", attenuation(1_200.0));
    }

    #[test]
    fn width_zero_makes_the_wet_signal_mono() {
        let settings = wet_only(Settings { width: 0.0, ..Settings::default() });
        let response = measure::impulse_response(&settings, RATE, 0.5);
        assert!(response.iter().all(|f| (f[0] - f[1]).abs() < 1e-12));
        let wide = measure::impulse_response(&wet_only(Settings::default()), RATE, 0.5);
        let correlation = measure::correlation(&wide);
        assert!(correlation.abs() < 0.5, "full width should decorrelate the channels: {correlation:.2}");
    }

    #[test]
    fn latency_is_zero() {
        let settings = Settings { mix: 0.5, ..Settings::default() };
        let response = measure::impulse_response(&settings, RATE, 0.01);
        assert!((response[0][0] - settings.mix_gains().0).abs() < 1e-12);
        assert_eq!(LATENCY_SAMPLES, 0);
    }

    #[test]
    fn clarity_of_a_single_echo_is_its_level_under_the_direct_sound() {
        // Direct sound plus one echo at half amplitude 150 ms later: C50 = 20·log10(2) = +6.0 dB.
        let echo_at = (0.15 * RATE) as usize;
        let mut response = vec![[0.0; 2]; (0.5 * RATE) as usize];
        response[0] = [1.0, 1.0];
        response[echo_at] = [0.5, 0.5];
        let c50 = measure::response_c50_db(&response, RATE);
        assert!((c50 - 6.02).abs() < 0.3, "C50 {c50:.2} dB");
    }
}
