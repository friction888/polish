//! One-band compressor in four styles (behaviour models, RESEARCH.md "Compressor").
//!
//! Every style shares the Giannoulis/Massberg/Reiss (2012) core: a soft-knee gain computer in dB and
//! smoothing of the gain reduction in the log domain. The styles change the detector, the knee, the
//! ratio curve, how the release behaves and whether the gain stage adds colour.

use super::{Frame, coefficient, peak, scale};
use crate::dsp::amplitude_db;
use nice_plug::prelude::Enum;
use polish_dsp::filters::Filter;
use polish_dsp::units::db_to_gain;
use std::f64::consts::FRAC_1_SQRT_2;

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Clean,
    Opto,
    #[name = "Vari-mu"]
    VariMu,
    #[name = "FET"]
    Fet,
}

impl Style {
    pub fn knee_db(self) -> f64 {
        match self {
            Style::Clean => CLEAN_KNEE_DB,
            Style::Opto => OPTO_KNEE_DB,
            Style::VariMu => VARI_MU_KNEE_DB,
            Style::Fet => 0.0,
        }
    }
}

const CLEAN_KNEE_DB: f64 = 6.0;
/// Opto: the light cell averages the level over ~5 ms; half the reduction recovers at Release, the
/// rest over 0.5–5 s depending on how long it has been compressing (spec, Mastering's Vintage Comp).
const OPTO_KNEE_DB: f64 = 10.0;
const OPTO_DETECTOR_MS: f64 = 5.0;
const OPTO_TAIL_MS: (f64, f64) = (500.0, 5_000.0);
/// Share of the reduction that recovers at the Release time in the two-stage styles.
const FAST_SHARE: f64 = 0.5;
/// Vari-mu: the ratio grows by this much per dB of gain reduction (1.5:1 → 3:1 at 12 dB).
const VARI_MU_KNEE_DB: f64 = 12.0;
const VARI_MU_RATIO_GROWTH_PER_DB: f64 = 1.0 / 12.0;
const VARI_MU_TAIL_MS: (f64, f64) = (300.0, 5_000.0);
/// FET: release runs up to twice as fast after short peaks than after long compression.
const FET_FAST_RELEASE_SHARE: f64 = 0.5;
/// FET colour: second harmonic proportional to the gain reduction. Measured: ≈ 9 dB GR with a 500 ms
/// release reads 1.8 % multitone ("warm", 1–3 %) against Clean's 1.0 % from gain movement alone.
const FET_COLOUR_PER_DB: f64 = 0.02;
const DC_BLOCK_HZ: f64 = 5.0;
/// The memory fills over 3 s of compressing and empties over 10 s (Vintage Comp).
const MEMORY_CHARGE_MS: f64 = 3_000.0;
const MEMORY_DISCHARGE_MS: f64 = 10_000.0;
/// Below this much reduction the compressor counts as idle (memory empties).
const COMPRESSING_DB: f64 = 0.1;
/// Auto makeup compares the compressor's input and output power over this long (Ma et al. 2015:
/// makeup so output loudness equals input loudness), only while the input is above the floor.
const AUTO_MAKEUP_MS: f64 = 3_000.0;
const AUTO_MAKEUP_MAX_DB: f64 = 24.0;
const AUTO_MAKEUP_FLOOR_DB: f64 = -60.0;
/// The sidechain high-pass is off at its lowest setting.
pub const SIDECHAIN_OFF_HZ: f64 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompressorSettings {
    pub enabled: bool,
    pub style: Style,
    pub threshold_db: f64,
    pub ratio: f64,
    pub attack_ms: f64,
    pub release_ms: f64,
    pub makeup_db: f64,
    pub auto_makeup: bool,
    /// 0–1, dry/wet (parallel compression).
    pub mix: f64,
    /// Detect the external sidechain input instead of the signal itself.
    pub external: bool,
    pub sidechain_hz: f64,
}

impl Default for CompressorSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            style: Style::Clean,
            threshold_db: -20.0,
            ratio: 3.0,
            attack_ms: 10.0,
            release_ms: 150.0,
            makeup_db: 0.0,
            auto_makeup: true,
            mix: 1.0,
            external: false,
            sidechain_hz: SIDECHAIN_OFF_HZ,
        }
    }
}

/// Gain reduction (positive dB) of a quadratic soft knee with the given slope: 1 − 1/ratio for a
/// feed-forward detector, ratio − 1 for a feedback one (so both settle on the same curve).
fn knee_reduction_db(level_db: f64, threshold_db: f64, slope: f64, knee_db: f64) -> f64 {
    let overshoot = level_db - threshold_db;
    if 2.0 * overshoot <= -knee_db {
        0.0
    } else if 2.0 * overshoot < knee_db {
        slope * (overshoot + knee_db / 2.0).powi(2) / (2.0 * knee_db)
    } else {
        slope * overshoot
    }
}

/// Settled gain reduction for a steady level (the transfer curve the GUI draws). Vari-mu's ratio
/// depends on the reduction itself, so it is found by fixed-point iteration.
pub fn static_reduction_db(style: Style, level_db: f64, threshold_db: f64, ratio: f64) -> f64 {
    let at = |ratio: f64| knee_reduction_db(level_db, threshold_db, 1.0 - 1.0 / ratio.max(1.0), style.knee_db());
    if style != Style::VariMu {
        return at(ratio);
    }
    (0..20).fold(0.0, |reduction, _| at(ratio * (1.0 + reduction * VARI_MU_RATIO_GROWTH_PER_DB)))
}

/// How long it has been compressing, 0 (idle) to 1 (long, steady compression).
struct Memory {
    value: f64,
    charge: f64,
    discharge: f64,
}

impl Memory {
    fn new(rate: f64) -> Self {
        Self { value: 0.0, charge: coefficient(MEMORY_CHARGE_MS, rate), discharge: coefficient(MEMORY_DISCHARGE_MS, rate) }
    }

    fn next(&mut self, compressing: bool) -> f64 {
        let (target, c) = if compressing { (1.0, self.charge) } else { (0.0, self.discharge) };
        self.value = target + (self.value - target) * c;
        self.value
    }
}

pub struct Compressor {
    rate: f64,
    /// Sidechain high-pass per channel, and the frequency it is tuned to.
    high_pass: [Filter; 2],
    high_pass_hz: f64,
    opto_level: f64,
    /// Gain reduction in dB: one stage, or the fast and slow halves of the two-stage styles.
    fast_db: f64,
    slow_db: f64,
    memory: Memory,
    /// The FET style detects its own output (wet, before makeup) from the previous sample.
    last_output_peak: f64,
    /// The FET detector's input peak, held and falling at Release (decoupled, so a tone reads steady).
    fet_peak: f64,
    colour_dc: [Filter; 2],
    input_power: f64,
    output_power: f64,
    auto_makeup_coefficient: f64,
}

impl Compressor {
    pub fn new(rate: f64) -> Self {
        Self {
            rate,
            high_pass: [Filter::default(); 2],
            high_pass_hz: SIDECHAIN_OFF_HZ,
            opto_level: 0.0,
            fast_db: 0.0,
            slow_db: 0.0,
            memory: Memory::new(rate),
            last_output_peak: 0.0,
            fet_peak: 0.0,
            colour_dc: [Filter::high_pass_1(DC_BLOCK_HZ, rate); 2],
            input_power: 0.0,
            output_power: 0.0,
            auto_makeup_coefficient: coefficient(AUTO_MAKEUP_MS, rate),
        }
    }

    fn key(&mut self, frame: Frame, hz: f64) -> Frame {
        if hz <= SIDECHAIN_OFF_HZ {
            return frame;
        }
        if hz != self.high_pass_hz {
            self.high_pass_hz = hz;
            for filter in &mut self.high_pass {
                filter.retune(Filter::high_pass(hz, FRAC_1_SQRT_2, self.rate));
            }
        }
        [self.high_pass[0].process(frame[0]), self.high_pass[1].process(frame[1])]
    }

    /// Returns the frame and the gain reduction it applied (positive dB, before makeup).
    pub fn process(&mut self, input: Frame, sidechain: Option<Frame>, s: &CompressorSettings) -> (Frame, f64) {
        let key = self.key(sidechain.unwrap_or(input), s.sidechain_hz);
        let attack = coefficient(s.attack_ms, self.rate);
        let release = coefficient(s.release_ms, self.rate);
        let feed_forward_slope = 1.0 - 1.0 / s.ratio.max(1.0);
        let reduction = match s.style {
            Style::Clean => {
                // Smooth decoupled peak detector (the paper's recommendation): hold the peak reduction,
                // let it fall at Release, then smooth the rise with Attack. Holds a tone's level between peaks.
                let target = knee_reduction_db(amplitude_db(peak(key)), s.threshold_db, feed_forward_slope, CLEAN_KNEE_DB);
                self.slow_db = target.max(target + (self.slow_db - target) * release);
                self.fast_db = self.slow_db + (self.fast_db - self.slow_db) * attack;
                self.fast_db
            }
            Style::Opto => {
                let rectified = peak(key);
                let c = coefficient(OPTO_DETECTOR_MS, self.rate);
                self.opto_level = rectified + (self.opto_level - rectified) * c;
                let target = knee_reduction_db(amplitude_db(self.opto_level), s.threshold_db, feed_forward_slope, OPTO_KNEE_DB);
                self.two_stage(target, attack, release, OPTO_TAIL_MS)
            }
            Style::VariMu => {
                let ratio = s.ratio.max(1.0) * (1.0 + (self.fast_db + self.slow_db) * VARI_MU_RATIO_GROWTH_PER_DB);
                let target = knee_reduction_db(amplitude_db(peak(key)), s.threshold_db, 1.0 - 1.0 / ratio, VARI_MU_KNEE_DB);
                self.two_stage(target, attack, release, VARI_MU_TAIL_MS)
            }
            Style::Fet => self.fet(input, sidechain.map(|_| key), s, attack, release),
        };
        let wet_gain = db_to_gain(-reduction);
        let mut wet = scale(input, wet_gain);
        self.last_output_peak = peak(wet);
        if s.style == Style::Fet {
            wet = self.colour(wet, reduction);
        }
        let makeup = s.makeup_db + self.auto_makeup(input, wet, s.auto_makeup);
        let wet = scale(wet, db_to_gain(makeup));
        let mix = s.mix.clamp(0.0, 1.0);
        let output = [0, 1].map(|c| input[c] * (1.0 - mix) + wet[c] * mix);
        (output, reduction)
    }

    /// Two smoothed halves of the reduction: one recovers at Release, the other over a tail that
    /// grows with how long the compressor has been working.
    fn two_stage(&mut self, target: f64, attack: f64, release: f64, tail_ms: (f64, f64)) -> f64 {
        let memory = self.memory.next(target > COMPRESSING_DB);
        let tail = coefficient(tail_ms.0 + (tail_ms.1 - tail_ms.0) * memory, self.rate);
        self.fast_db = smooth(self.fast_db, target * FAST_SHARE, attack, release);
        self.slow_db = smooth(self.slow_db, target * (1.0 - FAST_SHARE), attack, tail);
        self.fast_db + self.slow_db
    }

    /// Feedback detection (the gain is set from the output it produces), solved for the current sample
    /// so the loop stays stable at any attack: gr = (a·gr₁ + (1−a)·S·(x − T)) / (1 + (1−a)·S), S = R − 1.
    /// With an external sidechain there is no output to listen to, so it detects the key feed-forward.
    fn fet(&mut self, input: Frame, external_key: Option<Frame>, s: &CompressorSettings, attack: f64, release: f64) -> f64 {
        let memory = self.memory.next(self.fast_db > COMPRESSING_DB);
        let release = release.powf(1.0 / (FET_FAST_RELEASE_SHARE + (1.0 - FET_FAST_RELEASE_SHARE) * memory));
        let previous = self.fast_db;
        self.fast_db = if let Some(key) = external_key {
            let target = knee_reduction_db(amplitude_db(peak(key)), s.threshold_db, 1.0 - 1.0 / s.ratio.max(1.0), 0.0);
            smooth(previous, target, attack, release)
        } else {
            let slope = s.ratio.max(1.0) - 1.0;
            let level = peak(input);
            self.fet_peak = level.max(level + (self.fet_peak - level) * release);
            let overshoot = amplitude_db(self.fet_peak) - s.threshold_db;
            let solve = |a: f64| ((a * previous + (1.0 - a) * slope * overshoot) / (1.0 + (1.0 - a) * slope)).max(0.0);
            let attacked = solve(attack);
            if attacked > previous { attacked } else { solve(release).max(previous * release) }
        };
        self.fast_db
    }

    /// Small second harmonic that grows with the gain reduction, then DC removed.
    fn colour(&mut self, frame: Frame, reduction_db: f64) -> Frame {
        let amount = FET_COLOUR_PER_DB * reduction_db;
        [0, 1].map(|c| self.colour_dc[c].process(frame[c] + amount * frame[c] * frame[c]))
    }

    /// Gain that brings the compressed signal back to the input's power, followed over 3 s.
    fn auto_makeup(&mut self, input: Frame, wet: Frame, enabled: bool) -> f64 {
        if amplitude_db(peak(input)) > AUTO_MAKEUP_FLOOR_DB {
            let power = |f: Frame| 0.5 * (f[0] * f[0] + f[1] * f[1]);
            let c = self.auto_makeup_coefficient;
            self.input_power = power(input) + (self.input_power - power(input)) * c;
            self.output_power = power(wet) + (self.output_power - power(wet)) * c;
        }
        if !enabled || self.input_power <= 0.0 {
            return 0.0;
        }
        (10.0 * ((self.input_power + 1e-30) / (self.output_power + 1e-30)).log10()).clamp(0.0, AUTO_MAKEUP_MAX_DB)
    }
}

/// Branching smoothing of a gain reduction in dB (attack while it grows).
fn smooth(state: f64, target: f64, attack: f64, release: f64) -> f64 {
    let c = if target > state { attack } else { release };
    target + (state - target) * c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::test_signals::{RATE, rms_db, sine};

    fn render(settings: &CompressorSettings, input: &[Frame]) -> (Vec<Frame>, f64) {
        let mut compressor = Compressor::new(RATE);
        let mut reduction = 0.0;
        let output = input
            .iter()
            .map(|f| {
                let (out, gr) = compressor.process(*f, None, settings);
                reduction = gr;
                out
            })
            .collect();
        (output, reduction)
    }

    fn manual(style: Style) -> CompressorSettings {
        CompressorSettings { style, auto_makeup: false, ratio: 4.0, ..Default::default() }
    }

    /// A 1 kHz tone held long enough to settle lands on the static curve: threshold −20, ratio 4,
    /// tone peak 10 dB over the threshold (beyond every knee) → 7.5 dB of reduction. The opto cell
    /// reads the average of the rectified tone, 2/π of its peak (−3.9 dB).
    #[test]
    fn every_style_settles_on_the_static_curve() {
        let average_of_rectified_db = 20.0 * (2.0 / std::f64::consts::PI).log10();
        for (style, level_offset_db) in [(Style::Clean, 0.0), (Style::Opto, average_of_rectified_db), (Style::Fet, 0.0)] {
            let (output, reduction) = render(&manual(style), &sine(1_000.0, db_to_gain(-10.0), 12.0));
            let measured = -10.0 - 3.01 - rms_db(&output[output.len() - 4_800..]);
            let expected = 0.75 * (10.0 + level_offset_db);
            assert!((measured - expected).abs() < 0.15, "{style:?}: {measured:.2} dB, want {expected:.2} (detector {reduction:.2})");
        }
    }

    #[test]
    fn attack_is_faster_than_release() {
        let settings = CompressorSettings { attack_ms: 1.0, release_ms: 500.0, ..manual(Style::Clean) };
        let mut compressor = Compressor::new(RATE);
        let ten_ms = (0.01 * RATE) as usize;
        let attacked = (0..ten_ms).map(|_| compressor.process([0.9; 2], None, &settings).1).last().unwrap();
        let released = (0..ten_ms).map(|_| compressor.process([0.0; 2], None, &settings).1).last().unwrap();
        assert!(attacked > 0.99 * 14.4, "attack reached {attacked:.2} dB");
        assert!(released > 0.9 * attacked, "release fell to {released:.2} dB in 10 ms");
    }

    /// Reduction left 1 s after a loud burst stops: longer compression leaves more (program dependence).
    fn left_after(style: Style, burst_seconds: f64) -> f64 {
        let settings = CompressorSettings { release_ms: 60.0, ..manual(style) };
        let mut compressor = Compressor::new(RATE);
        for frame in sine(1_000.0, 0.5, burst_seconds) {
            compressor.process(frame, None, &settings);
        }
        (0..RATE as usize).map(|_| compressor.process([0.0; 2], None, &settings).1).last().unwrap()
    }

    #[test]
    fn two_stage_styles_release_slower_after_long_compression() {
        for style in [Style::Opto, Style::VariMu] {
            let (short, long) = (left_after(style, 0.2), left_after(style, 6.0));
            assert!(long > short + 0.5, "{style:?}: short {short:.2} dB, long {long:.2} dB");
        }
    }

    #[test]
    fn fet_releases_faster_after_short_peaks() {
        let settings = CompressorSettings { release_ms: 200.0, ..manual(Style::Fet) };
        let after = |seconds: f64| {
            let mut compressor = Compressor::new(RATE);
            for frame in sine(1_000.0, 0.5, seconds) {
                compressor.process(frame, None, &settings);
            }
            (0..(0.2 * RATE) as usize).map(|_| compressor.process([0.0; 2], None, &settings).1).last().unwrap()
        };
        assert!(after(6.0) > after(0.1) + 0.5);
    }

    /// Slope of the settled curve (output dB per input dB) just over the threshold and far over it.
    #[test]
    fn vari_mu_ratio_rises_with_gain_reduction() {
        let settings = CompressorSettings { ratio: 1.5, ..manual(Style::VariMu) };
        let output_db = |input_db: f64| {
            let (output, _) = render(&settings, &sine(1_000.0, db_to_gain(input_db), 14.0));
            rms_db(&output[output.len() - 4_800..])
        };
        let gentle = 4.0 / (output_db(-6.0) - output_db(-10.0));
        let firm = 4.0 / (output_db(0.0) - output_db(-4.0));
        assert!(firm > gentle + 0.5, "ratio {gentle:.2}:1 near the threshold, {firm:.2}:1 deep");
    }

    fn multitone(style: Style, threshold_db: f64) -> f64 {
        let settings = CompressorSettings { threshold_db, release_ms: 500.0, ..manual(style) };
        let mut compressor = Compressor::new(polish_dsp::distortion::SAMPLE_RATE as f64);
        polish_dsp::distortion::multitone_percent(|f| {
            let (out, _) = compressor.process([f[0] as f64, f[1] as f64], None, &settings);
            [out[0] as f32, out[1] as f32]
        })
    }

    /// The multitone peaks near −4 dBFS, so a −17 dB threshold at 4:1 gives ≈ 9 dB of reduction.
    #[test]
    fn fet_colours_only_while_compressing() {
        let idle = multitone(Style::Fet, 0.0);
        let (fet, clean) = (multitone(Style::Fet, -17.0), multitone(Style::Clean, -17.0));
        assert!(idle < 0.05, "idle {idle:.3} %");
        assert!((1.0..3.0).contains(&fet) && fet > clean + 0.5, "FET {fet:.2} %, Clean {clean:.2} %");
    }

    /// Harmonics (2nd–10th) of a 50 Hz note relative to the note, percent.
    fn thd_percent(frames: &[Frame]) -> f64 {
        let goertzel = |hz: f64| {
            let (mut re, mut im) = (0.0, 0.0);
            for (n, f) in frames.iter().enumerate() {
                let phase = std::f64::consts::TAU * hz * n as f64 / RATE;
                re += f[0] * phase.cos();
                im += f[0] * phase.sin();
            }
            (re * re + im * im).sqrt()
        };
        let harmonics: f64 = (2..=10).map(|k| goertzel(50.0 * k as f64).powi(2)).sum();
        100.0 * harmonics.sqrt() / goertzel(50.0)
    }

    /// Clean keeps a bass note undistorted: 50 Hz, ≈ 6 dB of reduction, 150 ms release (RESEARCH.md).
    #[test]
    fn clean_keeps_bass_undistorted() {
        let settings = CompressorSettings { threshold_db: -14.0, ratio: 4.0, ..manual(Style::Clean) };
        let (output, reduction) = render(&settings, &sine(50.0, 0.5, 3.0));
        let thd = thd_percent(&output[RATE as usize..]);
        assert!(reduction > 5.0 && thd < 1.0, "{reduction:.1} dB GR, THD {thd:.2} %");
    }

    #[test]
    fn auto_makeup_returns_a_steady_tone_to_its_level() {
        for style in [Style::Clean, Style::Opto, Style::VariMu, Style::Fet] {
            let settings = CompressorSettings { style, ratio: 4.0, ..Default::default() };
            let input = sine(1_000.0, 0.5, 20.0);
            let (output, _) = render(&settings, &input);
            let tail = input.len() - 9_600..;
            let change = rms_db(&output[tail.clone()]) - rms_db(&input[tail]);
            assert!(change.abs() < 0.5, "{style:?}: {change:+.2} dB");
        }
    }

    #[test]
    fn external_sidechain_ducks_and_mix_zero_is_dry() {
        let settings = CompressorSettings { external: true, ..manual(Style::Clean) };
        let mut compressor = Compressor::new(RATE);
        let quiet = [0.01; 2];
        let ducked = (0..4_800).map(|_| compressor.process(quiet, Some([0.9; 2]), &settings).0[0]).last().unwrap();
        assert!(ducked < 0.01 * db_to_gain(-10.0), "loud key: {ducked}");

        let dry = CompressorSettings { mix: 0.0, ..manual(Style::Fet) };
        let mut compressor = Compressor::new(RATE);
        for frame in sine(100.0, 0.9, 0.5) {
            assert_eq!(compressor.process(frame, None, &dry).0, frame);
        }
    }

    #[test]
    fn sidechain_high_pass_ignores_low_bass() {
        let settings = CompressorSettings { sidechain_hz: 150.0, ..manual(Style::Clean) };
        let (_, filtered) = render(&settings, &sine(40.0, 0.5, 1.0));
        let (_, unfiltered) = render(&manual(Style::Clean), &sine(40.0, 0.5, 1.0));
        assert!(unfiltered > 6.0 && filtered < unfiltered - 4.0, "with HP {filtered:.2} dB, without {unfiltered:.2} dB");
    }
}

