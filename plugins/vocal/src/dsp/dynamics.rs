//! Level-driven modules: gate, breath control and compressor (the de-esser is `polish_dsp::deesser`). Stereo-linked: every detector
//! listens to both channels and applies one gain. Numbers: RESEARCH.md "Modules".

use polish_dsp::units::one_pole;
use super::{CompressorSettings, GateSettings};
use polish_dsp::compressor::{self as core, GainReductionFollower};
use polish_dsp::filters::Filter;
use polish_dsp::units::db_to_gain;

const SILENCE_DB: f64 = -150.0;

fn power_db(power: f64) -> f64 {
    (10.0 * power.log10()).max(SILENCE_DB)
}

fn mean_power(frame: [f64; 2]) -> f64 {
    0.5 * (frame[0] * frame[0] + frame[1] * frame[1])
}

/// One-pole coefficient for a time constant.
fn coefficient(ms: f64, rate: f64) -> f64 {
    one_pole(ms.max(0.01), rate)
}

/// Smooths a gain in dB with different times up (toward 0 dB) and down.
#[derive(Default)]
struct GainSmoother {
    db: f64,
    up: f64,
    down: f64,
}

impl GainSmoother {
    fn new(up_ms: f64, down_ms: f64, rate: f64) -> Self {
        Self { db: 0.0, up: coefficient(up_ms, rate), down: coefficient(down_ms, rate) }
    }

    fn next(&mut self, target_db: f64) -> f64 {
        let c = if target_db > self.db { self.up } else { self.down };
        self.db = target_db + (self.db - target_db) * c;
        self.db
    }
}

fn apply(frame: [f64; 2], gain_db: f64) -> [f64; 2] {
    let gain = db_to_gain(gain_db);
    [frame[0] * gain, frame[1] * gain]
}

const GATE_RMS_MS: f64 = 5.0;
const GATE_ATTACK_MS: f64 = 1.0;
const GATE_HOLD_MS: f64 = 60.0;
const GATE_RELEASE_MS: f64 = 150.0;
/// Closes this far under the threshold, so a level hovering at the threshold doesn't chatter.
const GATE_HYSTERESIS_DB: f64 = 4.0;

/// Downward expander with a range (floor) instead of full muting.
pub struct Gate {
    power: f64,
    rms: f64,
    open: bool,
    hold_samples: usize,
    held: usize,
    gain: GainSmoother,
}

impl Gate {
    pub fn new(rate: f64) -> Self {
        Self {
            power: 0.0,
            rms: coefficient(GATE_RMS_MS, rate),
            open: false,
            hold_samples: (GATE_HOLD_MS * 1e-3 * rate) as usize,
            held: 0,
            gain: GainSmoother::new(GATE_ATTACK_MS, GATE_RELEASE_MS, rate),
        }
    }

    /// Returns the frame and the current reduction (positive dB).
    pub fn process(&mut self, frame: [f64; 2], settings: &GateSettings) -> ([f64; 2], f64) {
        self.power = mean_power(frame) + (self.power - mean_power(frame)) * self.rms;
        let level = power_db(self.power);
        if level > settings.threshold_db {
            self.open = true;
            self.held = 0;
        } else if level < settings.threshold_db - GATE_HYSTERESIS_DB && self.open {
            self.held += 1;
            if self.held > self.hold_samples {
                self.open = false;
            }
        }
        let gain_db = self.gain.next(if self.open { 0.0 } else { -settings.range_db });
        (apply(frame, gain_db), -gain_db)
    }
}

/// A sound counts as unvoiced (breath, hiss) above this many zero crossings per second: breath noise
/// centres near 1.6–1.7 kHz (Nakano 2008) ≈ 3–4 k crossings/s, vowels sit at 0.4–1.6 k/s.
const UNVOICED_CROSSINGS_PER_SECOND: f64 = 2_500.0;
/// …and as a breath when it is also this much quieter than the singing around it.
const BREATH_BELOW_VOICE_DB: f64 = 15.0;
const BREATH_DETECTOR_MS: f64 = 20.0;
/// The voice reference falls this fast after the last sung note.
const VOICE_REFERENCE_FALL_DB_PER_S: f64 = 3.0;
/// Turns down over 30 ms, comes back within 5 ms when the voice starts.
const BREATH_DOWN_MS: f64 = 30.0;
const BREATH_UP_MS: f64 = 5.0;
/// Removes DC and rumble before counting zero crossings.
const DETECTOR_HIGH_PASS_HZ: f64 = 60.0;

/// Turns breaths between phrases down (not off): quiet and unvoiced = breath.
pub struct BreathControl {
    rate: f64,
    high_pass: Filter,
    previous_sign: bool,
    crossings: f64,
    power: f64,
    smoothing: f64,
    voice_db: f64,
    fall_per_sample: f64,
    gain: GainSmoother,
}

impl BreathControl {
    pub fn new(rate: f64) -> Self {
        Self {
            rate,
            high_pass: Filter::high_pass(DETECTOR_HIGH_PASS_HZ, std::f64::consts::FRAC_1_SQRT_2, rate),
            previous_sign: false,
            crossings: 0.0,
            power: 0.0,
            smoothing: coefficient(BREATH_DETECTOR_MS, rate),
            voice_db: SILENCE_DB,
            fall_per_sample: VOICE_REFERENCE_FALL_DB_PER_S / rate,
            gain: GainSmoother::new(BREATH_UP_MS, BREATH_DOWN_MS, rate),
        }
    }

    pub fn process(&mut self, frame: [f64; 2], amount_db: f64) -> ([f64; 2], f64) {
        let mono = self.high_pass.process(0.5 * (frame[0] + frame[1]));
        let sign = mono >= 0.0;
        let crossed = if sign != self.previous_sign { self.rate } else { 0.0 };
        self.previous_sign = sign;
        let c = self.smoothing;
        self.crossings = crossed + (self.crossings - crossed) * c;
        self.power = mono * mono + (self.power - mono * mono) * c;
        let level = power_db(self.power);
        let unvoiced = self.crossings > UNVOICED_CROSSINGS_PER_SECOND;
        self.voice_db -= self.fall_per_sample;
        if !unvoiced {
            self.voice_db = self.voice_db.max(level);
        }
        let breath = unvoiced && level < self.voice_db - BREATH_BELOW_VOICE_DB;
        let gain_db = self.gain.next(if breath { -amount_db } else { 0.0 });
        (apply(frame, gain_db), -gain_db)
    }
}

/// `polish_dsp::compressor` on a stereo-linked peak detector.
pub struct Compressor {
    rate: f32,
    follower: GainReductionFollower,
}

impl Compressor {
    pub fn new(rate: f64) -> Self {
        Self { rate: rate as f32, follower: GainReductionFollower::default() }
    }

    pub fn process(&mut self, frame: [f64; 2], s: &CompressorSettings) -> ([f64; 2], f64) {
        let settings = core::CompressorSettings {
            threshold_db: s.threshold_db as f32,
            ratio: s.ratio as f32,
            attack_ms: s.attack_ms as f32,
            release_ms: s.release_ms as f32,
            makeup_db: s.makeup_db as f32,
        };
        let peak = frame[0].abs().max(frame[1].abs());
        let reduction = self.follower.next(core::level_db(peak), &settings, self.rate) as f64;
        (apply(frame, s.makeup_db - reduction), reduction)
    }
}

// COMPRESS macro (RESEARCH.md "COMPRESS macro"): thresholds assume the voice near −18 dBFS RMS (Auto
// Level puts it there), tuned on the standard test voice (`print_compress_macro`).
/// Parallel (New York) copy: squashed hard, added under the voice; lifts quiet phrases most.
const PARALLEL: core::CompressorSettings =
    core::CompressorSettings { threshold_db: -40.0, ratio: 10.0, attack_ms: 1.0, release_ms: 100.0, makeup_db: 0.0 };
const PARALLEL_MAKEUP_DB: f64 = 12.0;
/// Firmer serial stage: ratio rises from 1:1 to `SERIAL_MAX_RATIO` with the square of the macro, so
/// the first half stays gentle.
const SERIAL_THRESHOLD_DB: f32 = -20.0;
const SERIAL_MAX_RATIO: f64 = 5.0;
const SERIAL_ATTACK_MS: f32 = 5.0;
const SERIAL_RELEASE_MS: f32 = 80.0;
/// Static makeup at 0 / 50 / 100 %, measured so the test voice's average level moves < 2 dB.
const MAKEUP_DB: [f64; 3] = [0.0, 3.1, 4.7];
/// Peak limiter: the output never passes −2 dBFS. No look-ahead: the gain drops on the very sample
/// that would go over and recovers over 50 ms.
pub const LIMIT_DB: f64 = -2.0;
const LIMIT_RELEASE_MS: f64 = 50.0;

/// One knob from gentle to firm: parallel compression + serial compression + a peak limiter.
pub struct CompressMacro {
    rate: f32,
    parallel: GainReductionFollower,
    serial: GainReductionFollower,
    limiter_gain: f64,
    limiter_release: f64,
}

impl CompressMacro {
    pub fn new(rate: f64) -> Self {
        Self {
            rate: rate as f32,
            parallel: GainReductionFollower::default(),
            serial: GainReductionFollower::default(),
            limiter_gain: 1.0,
            limiter_release: coefficient(LIMIT_RELEASE_MS, rate),
        }
    }

    fn makeup_db(amount: f64) -> f64 {
        let position = amount.clamp(0.0, 1.0) * (MAKEUP_DB.len() - 1) as f64;
        let index = (position as usize).min(MAKEUP_DB.len() - 2);
        let t = position - index as f64;
        MAKEUP_DB[index] + (MAKEUP_DB[index + 1] - MAKEUP_DB[index]) * t
    }

    /// Returns the frame and the total gain change it made, as positive dB of reduction.
    pub fn process(&mut self, frame: [f64; 2], amount: f64) -> ([f64; 2], f64) {
        let amount = amount.clamp(0.0, 1.0);
        let peak = frame[0].abs().max(frame[1].abs());
        let parallel_reduction = self.parallel.next(core::level_db(peak), &PARALLEL, self.rate) as f64;
        let parallel_gain = 1.0 + amount * db_to_gain(PARALLEL_MAKEUP_DB - parallel_reduction);
        let summed = peak * parallel_gain;
        let serial = core::CompressorSettings {
            threshold_db: SERIAL_THRESHOLD_DB,
            ratio: (1.0 + (SERIAL_MAX_RATIO - 1.0) * amount * amount) as f32,
            attack_ms: SERIAL_ATTACK_MS,
            release_ms: SERIAL_RELEASE_MS,
            makeup_db: 0.0,
        };
        let serial_reduction = self.serial.next(core::level_db(summed), &serial, self.rate) as f64;
        let gain = parallel_gain * db_to_gain(Self::makeup_db(amount) - serial_reduction);
        let ceiling = db_to_gain(LIMIT_DB);
        let wanted = if peak * gain > ceiling { ceiling / (peak * gain) } else { 1.0 };
        self.limiter_gain = if wanted < self.limiter_gain { wanted } else { wanted + (self.limiter_gain - wanted) * self.limiter_release };
        let total = gain * self.limiter_gain;
        ([frame[0] * total, frame[1] * total], (-20.0 * total.log10()).max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_signal::*;
    use super::*;
    use polish_dsp::filters::Cascade;

    fn run<F: FnMut([f64; 2]) -> [f64; 2]>(signal: impl Fn(usize) -> f64, samples: usize, mut process: F) -> Vec<f64> {
        (0..samples).map(|n| process([signal(n), signal(n)])[0]).collect()
    }

    #[test]
    fn gate_turns_silence_down_by_its_range_and_passes_the_voice() {
        let settings = GateSettings { on: true, threshold_db: -50.0, range_db: 12.0 };
        let mut gate = Gate::new(RATE);
        let half = RATE as usize;
        // A voice at −20 dBFS for 1 s, then room noise at −70 dBFS.
        let mut noise = Noise::default();
        let signal: Vec<f64> = (0..2 * half).map(|n| if n < half { sine(300.0, 0.1, n) } else { 0.000_3 * noise.next() }).collect();
        let out = run(|n| signal[n], 2 * half, |f| gate.process(f, &settings).0);
        let voice_change = rms_db(&out[half / 2..half]) - rms_db(&signal[half / 2..half]);
        let room_change = rms_db(&out[3 * half / 2..]) - rms_db(&signal[3 * half / 2..]);
        println!("gate: voice {voice_change:+.2} dB, room {room_change:+.1} dB at range 12 dB");
        assert!(voice_change.abs() < 0.1);
        assert!((room_change + 12.0).abs() < 0.5);
    }

    #[test]
    fn breath_control_lowers_a_quiet_breath_and_leaves_the_vowel() {
        let amount = 8.0;
        let mut breath = BreathControl::new(RATE);
        // Vowel: 200 Hz with harmonics at −14 dBFS for 1 s; then a breath: noise band-passed around
        // 1.6 kHz, ≈ 30 dB quieter, for 0.4 s; then the vowel again.
        let (vowel_end, breath_end, total) = (RATE as usize, (1.4 * RATE) as usize, (2.4 * RATE) as usize);
        let mut noise = Noise::default();
        let mut band = Cascade::<2> { stages: [Filter::high_pass(800.0, 0.7, RATE), Filter::low_pass(3_000.0, 0.7, RATE)] };
        let signal: Vec<f64> = (0..total)
            .map(|n| {
                let breath_noise = band.process(noise.next()) * 0.03;
                if (vowel_end..breath_end).contains(&n) {
                    breath_noise
                } else {
                    (1..=4).map(|h| sine(200.0 * h as f64, 0.15 / h as f64, n)).sum()
                }
            })
            .collect();
        let out = run(|n| signal[n], total, |f| breath.process(f, amount).0);
        let breath_window = vowel_end + (0.1 * RATE) as usize..breath_end;
        let breath_change = rms_db(&out[breath_window.clone()]) - rms_db(&signal[breath_window.clone()]);
        let breath_level = rms_db(&signal[breath_window]) - rms_db(&signal[..vowel_end]);
        let vowel_window = breath_end + (0.05 * RATE) as usize..total;
        let vowel_change = rms_db(&out[vowel_window.clone()]) - rms_db(&signal[vowel_window]);
        println!("breath control: breath at {breath_level:.1} dB under the vowel lowered {breath_change:.1} dB (Amount {amount} dB), vowel {vowel_change:+.2} dB");
        assert!(breath_change < -(amount - 1.0), "breath changed {breath_change:.1} dB");
        assert!(vowel_change.abs() < 0.2, "vowel changed {vowel_change:.2} dB");
    }

    #[test]
    fn compressor_reduces_above_the_threshold() {
        let settings = CompressorSettings { on: true, threshold_db: -20.0, ratio: 4.0, attack_ms: 5.0, release_ms: 80.0, makeup_db: 0.0, macro_amount: 0.0 };
        let mut compressor = Compressor::new(RATE);
        let mut reduction = 0.0;
        // A 0 dBFS square wave (steady peak level): 20 dB over → 15 dB reduction at 4:1.
        for n in 0..RATE as usize {
            let square = if (n / 48) % 2 == 0 { 1.0 } else { -1.0 };
            reduction = compressor.process([square; 2], &settings).1;
        }
        println!("compressor: 20 dB over at 4:1 → {reduction:.1} dB reduction");
        assert!((reduction - 15.0).abs() < 0.5, "{reduction:.2} dB");
    }

    #[test]
    fn deesser_cuts_sibilance_bursts_and_leaves_the_voice() {
        let range = 6.0;
        let mut deesser = polish_dsp::deesser::DeEsser::new(RATE, super::super::Settings::default().deesser.frequency_hz);
        // 300 Hz vowel at −10 dBFS; every 400 ms an 80 ms "s": noise above 5 kHz at −16 dBFS RMS
        // over the vowel dropped to −26 dBFS (the vowel stops while the consonant sounds).
        let period = (0.4 * RATE) as usize;
        let burst = |n: usize| n % period < (0.08 * RATE) as usize;
        let mut noise = Noise::default();
        let mut hiss = Cascade::<2> { stages: [Filter::high_pass(5_000.0, 0.7, RATE); 2] };
        // Unfiltered uniform noise is −4.8 dBFS RMS; the 5 kHz high-pass keeps ≈ 79 % of its power.
        let hiss_gain = 10f64.powf((-16.0 + 4.8 + 1.0) / 20.0);
        let total = 2 * RATE as usize;
        let (mut burst_in, mut burst_out, mut vowel_in, mut vowel_out) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for n in 0..total {
            let s = hiss.process(noise.next()) * hiss_gain;
            let x = if burst(n) { sine(300.0, 0.05, n) + s } else { sine(300.0, 0.316, n) };
            let y = deesser.process([x, x], range).0[0];
            if n < total / 4 {
                continue;
            }
            // Inside a burst once the 1 ms attack has settled; the vowel once the 60 ms release has.
            if burst(n) && n % period > (0.005 * RATE) as usize {
                burst_in.push(x);
                burst_out.push(y);
            } else if !burst(n) && n % period > (0.2 * RATE) as usize {
                vowel_in.push(x);
                vowel_out.push(y);
            }
        }
        let sibilance_change = rms_db(&burst_out) - rms_db(&burst_in);
        let voice_change = tone_db(&vowel_out, 300.0) - tone_db(&vowel_in, 300.0);
        println!("de-esser: \"s\" bursts {sibilance_change:+.1} dB (range {range} dB), 300 Hz vowel {voice_change:+.2} dB");
        assert!(sibilance_change < -3.0, "sibilance changed {sibilance_change:.1} dB");
        assert!(voice_change.abs() < 0.3, "voice changed {voice_change:.2} dB");
    }
}
