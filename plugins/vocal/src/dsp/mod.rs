//! Polish Vocal's signal path. Design and sources: RESEARCH.md; chain: FAMILY_PLAN.md "Polish Vocal".
//!
//! Input gain → noise reduction → gate → breath control → pitch correction → EQ (dynamic air) → compressor → COMPRESS
//! macro → de-esser → saturation → doubler → delay send ∥ reverb send (both ducked by the voice) →
//! output. Stereo in, stereo out; detectors are linked across channels. The only latency is the
//! noise-reduction frame, pitch correction's fixed delay and the oversampler; RECORDING leaves all out.

pub mod dynamics;
pub mod noise;
pub mod pitch;
pub use polish_dsp::reverb;
pub mod space;
pub mod tone;

use dynamics::{BreathControl, CompressMacro, Compressor, Gate};
use polish_dsp::deesser::DeEsser;
use nice_plug::prelude::Enum;
use noise::NoiseReducer;
use pitch::PitchCorrector;
pub use pitch::{Key, PitchSettings, Scale, Style};
use polish_dsp::units::db_to_gain;
use space::{Delay, Doubler, Ducker};
use tone::{Equalizer, Saturation};

/// Echo and reverb dip half of their full 10 / 6 dB while the voice sings (RESEARCH.md "Ducking").
pub const DEFAULT_DUCK: f64 = 0.5;

/// The Pitch chip's activity bar is full (12) at a whole semitone of correction.
const PITCH_ACTIVITY_PER_SEMITONE: f64 = 12.0;

/// Host tempo when the host sends none.
pub const DEFAULT_TEMPO_BPM: f64 = 120.0;

/// Latency at `rate`: the noise-reduction frame, pitch correction's delay and the oversampler when
/// mixing, none when recording (all three are left out). Constant within each mode; the plugin reports it to the host on every switch.
pub fn latency_samples(rate: f64, recording: bool) -> usize {
    if recording { 0 } else { noise::frame_size(rate) + pitch::latency_samples(rate) + polish_dsp::oversampling::LATENCY_SAMPLES }
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoiseMode {
    /// Tracks the noise floor by itself (minimum statistics).
    Adaptive,
    /// Uses the profile learned with LEARN (falls back to Adaptive until one exists).
    Learned,
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaturationStyle {
    Tube,
    Tape,
    /// Phone line (`polish_dsp::lofi::Telephone`).
    Telephone,
    /// Fuzz into a bit crusher (`polish_dsp::lofi::Crush`).
    #[name = "Fuzz/crush"]
    Crush,
}

/// The singer's range. Choosing one in the GUI moves the high-pass, body, presence and de-esser
/// frequencies (RESEARCH.md "Voice register"); the DSP itself never reads it.
#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Register {
    Male,
    Neutral,
    Female,
}

/// Frequencies a register sets, Hz.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegisterFrequencies {
    pub high_pass_hz: f64,
    pub body_hz: f64,
    pub presence_hz: f64,
    pub deesser_hz: f64,
}

impl Register {
    /// High-pass from This Is The Voice (= 0.7 × a low F0 of 93 / 129 / 171 Hz, our rule); body and
    /// presence are our 300 Hz / 3 kHz scaled by their ratios (Sundberg: the singer's formant rises
    /// with voice type); de-esser splits 1–1.5 kHz under the /s/ peaks (6.4 kHz men, 9 kHz women).
    pub fn frequencies(self) -> RegisterFrequencies {
        let (high_pass_hz, body_hz, presence_hz, deesser_hz) = match self {
            Register::Male => (65.0, 250.0, 2_700.0, 5_000.0),
            Register::Neutral => (90.0, 300.0, 3_000.0, 6_000.0),
            Register::Female => (120.0, 370.0, 3_300.0, 7_500.0),
        };
        RegisterFrequencies { high_pass_hz, body_hz, presence_hz, deesser_hz }
    }
}

/// Delay times as note values.
#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    #[name = "1/2"]
    Half,
    #[name = "1/4 dotted"]
    QuarterDotted,
    #[name = "1/4"]
    Quarter,
    #[name = "1/8 dotted"]
    EighthDotted,
    #[name = "1/8"]
    Eighth,
    #[name = "1/8 triplet"]
    EighthTriplet,
    #[name = "1/16"]
    Sixteenth,
}

impl Note {
    pub fn beats(self) -> f64 {
        match self {
            Note::Half => 2.0,
            Note::QuarterDotted => 1.5,
            Note::Quarter => 1.0,
            Note::EighthDotted => 0.75,
            Note::Eighth => 0.5,
            Note::EighthTriplet => 1.0 / 3.0,
            Note::Sixteenth => 0.25,
        }
    }
}

pub use reverb::Space;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoiseSettings {
    pub on: bool,
    pub amount_db: f64,
    pub mode: NoiseMode,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GateSettings {
    pub on: bool,
    pub threshold_db: f64,
    pub range_db: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BreathSettings {
    pub on: bool,
    pub amount_db: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqSettings {
    pub on: bool,
    pub high_pass_hz: f64,
    pub body_hz: f64,
    pub body_db: f64,
    pub presence_hz: f64,
    pub presence_db: f64,
    pub air_hz: f64,
    pub air_db: f64,
    /// The air shelf backs off while the de-esser is working.
    pub dynamic_air: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompressorSettings {
    pub on: bool,
    pub threshold_db: f64,
    pub ratio: f64,
    pub attack_ms: f64,
    pub release_ms: f64,
    pub makeup_db: f64,
    /// COMPRESS macro, 0…1: parallel + firmer serial compression + a peak limiter, after the
    /// detailed compressor. 0 leaves it out.
    pub macro_amount: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeEsserSettings {
    pub on: bool,
    pub frequency_hz: f64,
    pub range_db: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SaturationSettings {
    pub on: bool,
    pub style: SaturationStyle,
    /// 0…1 → −18…+6 dB into the curve.
    pub drive: f64,
    pub mix: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DoublerSettings {
    pub on: bool,
    /// Level of the two voices, 0…1 (1 = as loud as the lead).
    pub amount: f64,
    pub width: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DelaySettings {
    pub on: bool,
    pub note: Note,
    pub feedback: f64,
    /// Send level of the echoes, dB.
    pub level_db: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReverbSettings {
    pub on: bool,
    pub space: Space,
    pub decay_s: f64,
    pub pre_delay_ms: f64,
    /// Send level of the reverb, dB.
    pub level_db: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub noise: NoiseSettings,
    pub gate: GateSettings,
    pub breath: BreathSettings,
    pub pitch: PitchSettings,
    pub eq: EqSettings,
    pub compressor: CompressorSettings,
    pub deesser: DeEsserSettings,
    pub saturation: SaturationSettings,
    pub doubler: DoublerSettings,
    pub delay: DelaySettings,
    pub reverb: ReverbSettings,
    pub output_db: f64,
    /// Gain before everything (Auto Level sets it), dB.
    pub input_db: f64,
    /// Delay and reverb dip while the voice sings, 0…1.
    pub duck: f64,
    /// Which singer's range the frequencies were set for (GUI and assistant only).
    pub register: Register,
    /// Near-zero latency for singing through the plugin while tracking: noise reduction off, saturation
    /// without oversampling.
    pub recording: bool,
}

/// Defaults from RESEARCH.md "Parameters".
impl Default for Settings {
    fn default() -> Self {
        Self {
            noise: NoiseSettings { on: false, amount_db: 12.0, mode: NoiseMode::Adaptive },
            gate: GateSettings { on: false, threshold_db: -55.0, range_db: 12.0 },
            breath: BreathSettings { on: false, amount_db: 8.0 },
            pitch: PitchSettings::default(),
            eq: EqSettings {
                on: true,
                high_pass_hz: 80.0,
                body_hz: 300.0,
                body_db: 0.0,
                presence_hz: 3_000.0,
                presence_db: 0.0,
                air_hz: 10_000.0,
                air_db: 0.0,
                dynamic_air: true,
            },
            compressor: CompressorSettings { on: true, threshold_db: -24.0, ratio: 3.0, attack_ms: 5.0, release_ms: 80.0, makeup_db: 6.0, macro_amount: 0.0 },
            deesser: DeEsserSettings { on: true, frequency_hz: 6_000.0, range_db: 6.0 },
            saturation: SaturationSettings { on: false, style: SaturationStyle::Tube, drive: 0.3, mix: 1.0 },
            doubler: DoublerSettings { on: false, amount: 0.5, width: 1.0 },
            delay: DelaySettings { on: false, note: Note::Quarter, feedback: 0.25, level_db: -18.0 },
            reverb: ReverbSettings { on: true, space: Space::Plate, decay_s: 1.6, pre_delay_ms: 30.0, level_db: -6.0 },
            output_db: 0.0,
            input_db: 0.0,
            duck: DEFAULT_DUCK,
            register: Register::Neutral,
            recording: false,
        }
    }
}

/// Modules in signal order, as the GUI's strip shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Module {
    Noise,
    Gate,
    Breath,
    Pitch,
    Eq,
    Compressor,
    DeEsser,
    Saturation,
    Doubler,
    Delay,
    Reverb,
}

pub const MODULES: [Module; 11] = [
    Module::Noise,
    Module::Gate,
    Module::Breath,
    Module::Pitch,
    Module::Eq,
    Module::Compressor,
    Module::DeEsser,
    Module::Saturation,
    Module::Doubler,
    Module::Delay,
    Module::Reverb,
];

impl Module {
    pub fn index(self) -> usize {
        MODULES.iter().position(|&module| module == self).unwrap_or(0)
    }
}

/// How hard each gain-changing module worked during the last block: largest reduction in dB.
pub type Activity = [f32; MODULES.len()];

pub struct Chain {
    rate: f64,
    noise: NoiseReducer,
    gate: Gate,
    breath: BreathControl,
    pitch: PitchCorrector,
    eq: Equalizer,
    compressor: Compressor,
    compress_macro: CompressMacro,
    deesser: DeEsser,
    /// The de-esser's reduction one sample ago, for the dynamic air shelf (no look-ahead).
    deess_reduction_db: f64,
    ducker: Ducker,
    saturation: Saturation,
    doubler: Doubler,
    delay: Delay,
    reverb: reverb::Engine,
    activity: Activity,
    /// `input_db` and its gain, recomputed only when it changes.
    input_gain: (f64, f64),
}

impl Chain {
    pub fn new(rate: f64) -> Self {
        Self {
            rate,
            noise: NoiseReducer::new(rate),
            gate: Gate::new(rate),
            breath: BreathControl::new(rate),
            pitch: PitchCorrector::new(rate),
            eq: Equalizer::new(rate),
            compressor: Compressor::new(rate),
            compress_macro: CompressMacro::new(rate),
            deesser: DeEsser::new(rate, Settings::default().deesser.frequency_hz),
            deess_reduction_db: 0.0,
            ducker: Ducker::new(rate),
            saturation: Saturation::new(rate),
            doubler: Doubler::new(rate),
            delay: Delay::new(rate),
            reverb: reverb::Engine::new(rate),
            activity: Activity::default(),
            input_gain: (0.0, 1.0),
        }
    }

    pub fn noise(&mut self) -> &mut NoiseReducer {
        &mut self.noise
    }

    /// Sung and corrected pitch since the last call, for the GUI's graph.
    pub fn pitch_trace(&mut self) -> &mut Vec<pitch::TracePoint> {
        self.pitch.trace()
    }

    /// Activity since the last call.
    pub fn take_activity(&mut self) -> Activity {
        std::mem::take(&mut self.activity)
    }

    /// Call once per block before `process_frame`.
    pub fn configure(&mut self, settings: &Settings, tempo_bpm: f64) {
        self.eq.configure(&settings.eq);
        self.deesser.configure(self.rate, settings.deesser.frequency_hz);
        self.delay.set_time(settings.delay.note.beats() * 60.0 / tempo_bpm.max(1.0));
        self.reverb.settings = reverb::Settings {
            space: settings.reverb.space,
            pre_delay_ms: settings.reverb.pre_delay_ms,
            decay_s: settings.reverb.decay_s,
            mix: 1.0,
            ..reverb::Settings::VOCAL
        };
    }

    pub fn process_frame(&mut self, frame: [f64; 2], s: &Settings) -> [f64; 2] {
        let note = |activity: &mut Activity, module: Module, reduction_db: f64| {
            let slot = &mut activity[module.index()];
            *slot = slot.max(reduction_db as f32);
        };
        // While mixing, the noise reducer and the oversampler always run so the latency stays fixed;
        // Recording leaves both out.
        // ponytail: their buffers keep stale audio across a switch (one short glitch, while the host
        // restarts for the new latency anyway); clear them on the switch if that is ever heard.
        if self.input_gain.0 != s.input_db {
            self.input_gain = (s.input_db, db_to_gain(s.input_db));
        }
        let input_gain = self.input_gain.1;
        let frame = [frame[0] * input_gain, frame[1] * input_gain];
        let mut x = frame;
        if !s.recording {
            let (y, reduction) = self.noise.process(frame, s.noise.on.then_some(&s.noise));
            x = y;
            note(&mut self.activity, Module::Noise, reduction);
        }
        if s.gate.on {
            let (y, reduction) = self.gate.process(x, &s.gate);
            x = y;
            note(&mut self.activity, Module::Gate, reduction);
        }
        if s.breath.on {
            let (y, reduction) = self.breath.process(x, s.breath.amount_db);
            x = y;
            note(&mut self.activity, Module::Breath, reduction);
        }
        // Like the noise reducer, the corrector always runs while mixing so the latency stays fixed.
        if !s.recording {
            x = self.pitch.process(x, s.pitch.on.then_some(&s.pitch));
            if s.pitch.on {
                note(&mut self.activity, Module::Pitch, self.pitch.correction_semitones().abs() * PITCH_ACTIVITY_PER_SEMITONE);
            }
        }
        if s.eq.on {
            let air_share = if s.eq.dynamic_air && s.deesser.on { tone::air_share(self.deess_reduction_db) } else { 1.0 };
            x = self.eq.process(x, air_share);
        }
        if s.compressor.on {
            let (y, reduction) = self.compressor.process(x, &s.compressor);
            x = y;
            note(&mut self.activity, Module::Compressor, reduction);
        }
        if s.compressor.on && s.compressor.macro_amount > 0.0 {
            let (y, reduction) = self.compress_macro.process(x, s.compressor.macro_amount);
            x = y;
            note(&mut self.activity, Module::Compressor, reduction);
        }
        if s.deesser.on {
            let (y, reduction) = self.deesser.process(x, s.deesser.range_db);
            x = y;
            self.deess_reduction_db = reduction;
            note(&mut self.activity, Module::DeEsser, reduction);
        }
        x = match (s.recording, s.saturation.on) {
            (true, true) => self.saturation.process_direct(x, &s.saturation),
            (true, false) => x,
            (false, on) => self.saturation.process(x, on.then_some(&s.saturation)),
        };
        let (echo_duck_db, reverb_duck_db) = self.ducker.process(x, s.duck);
        if s.doubler.on {
            x = self.doubler.process(x, &s.doubler);
        }
        let mut out = x;
        if s.delay.on {
            let echo = self.delay.process(x, s.delay.feedback);
            let gain = db_to_gain(s.delay.level_db - echo_duck_db);
            out = [out[0] + echo[0] * gain, out[1] + echo[1] * gain];
        }
        if s.reverb.on {
            let wet = self.reverb.process_frame(x);
            let gain = db_to_gain(s.reverb.level_db - reverb_duck_db);
            out = [out[0] + wet[0] * gain, out[1] + wet[1] * gain];
        }
        let gain = db_to_gain(s.output_db);
        [out[0] * gain, out[1] * gain]
    }
}

/// Test helpers shared by the module tests.
#[cfg(test)]
pub mod test_signal {
    use polish_dsp::filters::{Cascade, Filter};
    use std::f64::consts::TAU;
    use std::ops::Range;

    pub const RATE: f64 = 48_000.0;

    pub fn sine(hz: f64, amplitude: f64, n: usize) -> f64 {
        amplitude * (TAU * hz * n as f64 / RATE).sin()
    }

    /// Uniform white noise, −1…1, from a fixed seed.
    pub struct Noise(u32);

    impl Default for Noise {
        fn default() -> Self {
            Self(0x1234_5678)
        }
    }

    impl Noise {
        #[allow(clippy::should_implement_trait)] // an endless generator, not an iterator
        pub fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (self.0 as f64 / u32::MAX as f64) * 2.0 - 1.0
        }
    }

    pub fn rms_db(samples: &[f64]) -> f64 {
        10.0 * (samples.iter().map(|x| x * x).sum::<f64>() / samples.len().max(1) as f64 + 1e-30).log10()
    }

    /// Phrase length and the gap after it.
    pub const PHRASE_S: f64 = 2.0;
    pub const GAP_S: f64 = 0.5;
    /// Loud phrases sit at −18 dBFS RMS (EBU R68 alignment), quiet ones 18 dB lower.
    pub const LOUD_RMS_DB: f64 = -18.0;
    pub const QUIET_BELOW_DB: f64 = 18.0;
    /// A sharp "s" (noise above 5 kHz, as loud as the phrase it sits in) every 0.75 s for 60 ms.
    pub const S_EVERY_S: f64 = 0.75;
    pub const S_LENGTH_S: f64 = 0.06;
    /// Mains-like rumble under everything.
    pub const RUMBLE_HZ: f64 = 45.0;
    pub const RUMBLE_RMS_DB: f64 = -40.0;
    /// Vowel formants (F1, F2) for /a/, /i/, /u/ (Peterson & Barney, adult male), one per 0.5 s.
    const VOWELS: [(f64, f64); 3] = [(730.0, 1_090.0), (270.0, 2_290.0), (300.0, 870.0)];
    const VOWEL_S: f64 = 0.5;
    const FORMANT_WIDTH_HZ: f64 = 120.0;
    const SPECTRAL_FLOOR: f64 = 0.08;
    /// Pitch glides 140 → 200 Hz over each phrase with a 5 Hz, ±1.5 % vibrato.
    const PITCH_HZ: (f64, f64) = (140.0, 200.0);
    const VIBRATO: (f64, f64) = (5.0, 0.015);
    const HIGHEST_HARMONIC_HZ: f64 = 5_000.0;

    /// The standard synthetic test voice (mono) and where its parts are.
    pub struct TestVoice {
        pub samples: Vec<f64>,
        pub loud: Vec<Range<usize>>,
        pub quiet: Vec<Range<usize>>,
        pub sibilants: Vec<Range<usize>>,
    }

    impl TestVoice {
        /// Samples of `ranges` with every "s" left out (the voiced part only).
        pub fn voiced(&self, signal: &[f64], ranges: &[Range<usize>]) -> Vec<f64> {
            ranges.iter().flat_map(|range| range.clone()).filter(|&n| !self.sibilants.iter().any(|s| s.contains(&n))).map(|n| signal[n]).collect()
        }

        pub fn sibilant(&self, signal: &[f64]) -> Vec<f64> {
            self.sibilants.iter().flat_map(|range| range.clone()).filter(|&n| n < signal.len()).map(|n| signal[n]).collect()
        }
    }

    fn formant_gain(hz: f64, vowel: (f64, f64)) -> f64 {
        let peak = |centre: f64| 1.0 / (1.0 + ((hz - centre) / FORMANT_WIDTH_HZ).powi(2));
        SPECTRAL_FLOOR + peak(vowel.0) + 0.7 * peak(vowel.1)
    }

    /// Phrases alternating loud and 18 dB quieter, moving pitch and vowels, an "s" every 0.75 s and a
    /// 45 Hz rumble (Polish Vocal part 1.5, after This Is The Voice's test signal).
    pub fn test_voice(seconds: f64) -> TestVoice {
        let total = (seconds * RATE) as usize;
        let period = ((PHRASE_S + GAP_S) * RATE) as usize;
        let phrase = (PHRASE_S * RATE) as usize;
        let mut voiced = vec![0.0; total];
        let mut phase = 0.0;
        for (n, sample) in voiced.iter_mut().enumerate() {
            let at = n % period;
            if at >= phrase {
                continue;
            }
            let t = at as f64 / RATE;
            let vibrato = 1.0 + VIBRATO.1 * (TAU * VIBRATO.0 * t).sin();
            let f0 = (PITCH_HZ.0 + (PITCH_HZ.1 - PITCH_HZ.0) * t / PHRASE_S) * vibrato;
            phase = (phase + TAU * f0 / RATE) % (TAU * 1_000.0);
            let position = n as f64 / RATE / VOWEL_S;
            let (index, blend) = (position as usize % VOWELS.len(), position.fract());
            let (from, to) = (VOWELS[index], VOWELS[(index + 1) % VOWELS.len()]);
            let vowel = (from.0 + (to.0 - from.0) * blend, from.1 + (to.1 - from.1) * blend);
            let harmonics = (HIGHEST_HARMONIC_HZ / f0) as usize;
            *sample = (1..=harmonics).map(|h| formant_gain(h as f64 * f0, vowel) / h as f64 * (h as f64 * phase).sin()).sum();
            // 10 ms fades at the phrase edges.
            let fade = (t / 0.01).min((PHRASE_S - t) / 0.01).min(1.0);
            *sample *= fade;
        }
        let (mut loud, mut quiet) = (Vec::new(), Vec::new());
        for (index, start) in (0..total).step_by(period).enumerate() {
            let range = start..(start + phrase).min(total);
            if index % 2 == 0 { loud.push(range) } else { quiet.push(range) }
        }
        let loud_rms = (loud.iter().flat_map(|r| r.clone()).map(|n| voiced[n] * voiced[n]).sum::<f64>() / loud.iter().map(|r| r.len()).sum::<usize>() as f64).sqrt();
        let loud_gain = 10f64.powf(LOUD_RMS_DB / 20.0) / loud_rms;
        let quiet_gain = loud_gain * 10f64.powf(-QUIET_BELOW_DB / 20.0);
        let level_at = |n: usize| if (n / period).is_multiple_of(2) { loud_gain } else { quiet_gain };
        let mut noise = Noise::default();
        let mut hiss = Cascade::<2> { stages: [Filter::high_pass(5_000.0, std::f64::consts::FRAC_1_SQRT_2, RATE); 2] };
        // Uniform noise is −4.8 dBFS RMS; the 5 kHz high-pass keeps ≈ 79 % of its power (−1 dB).
        let hiss_to_phrase = 10f64.powf((LOUD_RMS_DB + 4.8 + 1.0) / 20.0) / loud_gain;
        let s_period = (S_EVERY_S * RATE) as usize;
        let s_length = (S_LENGTH_S * RATE) as usize;
        let sibilants: Vec<Range<usize>> = (s_period / 2..total).step_by(s_period).map(|start| start..(start + s_length).min(total)).collect();
        let rumble = 10f64.powf(RUMBLE_RMS_DB / 20.0) * std::f64::consts::SQRT_2;
        let samples = (0..total)
            .map(|n| {
                let hiss_sample = hiss.process(noise.next());
                // The "s" is a consonant: the vowel stops while it sounds.
                let edge = sibilants.iter().find(|range| range.contains(&n)).map_or(0.0, |range| {
                    ((n - range.start).min(range.end - 1 - n) as f64 / (0.005 * RATE)).min(1.0)
                });
                (voiced[n] * (1.0 - edge) + hiss_sample * hiss_to_phrase * edge) * level_at(n) + sine(RUMBLE_HZ, rumble, n)
            })
            .collect();
        TestVoice { samples, loud, quiet, sibilants }
    }

    /// Amplitude of the `hz` component (single-bin DFT), dB.
    pub fn tone_db(samples: &[f64], hz: f64) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (n, x) in samples.iter().enumerate() {
            let phase = TAU * hz * n as f64 / RATE;
            re += x * phase.cos();
            im += x * phase.sin();
        }
        20.0 * (2.0 * (re * re + im * im).sqrt() / samples.len() as f64).log10()
    }
}

#[cfg(test)]
mod tests {
    use super::test_signal::*;
    use super::*;

    fn everything_on() -> Settings {
        let mut s = Settings::default();
        s.noise.on = true;
        s.gate.on = true;
        s.breath.on = true;
        s.pitch.on = true;
        s.saturation.on = true;
        s.doubler.on = true;
        s.delay.on = true;
        s.delay.feedback = 0.9;
        s
    }

    #[test]
    fn whole_chain_stays_finite_and_bounded() {
        let settings = everything_on();
        let mut chain = Chain::new(RATE);
        chain.configure(&settings, DEFAULT_TEMPO_BPM);
        let mut noise = Noise::default();
        let mut peak: f64 = 0.0;
        for n in 0..(20.0 * RATE) as usize {
            let x = if n < (8.0 * RATE) as usize { 0.5 * noise.next() + sine(220.0, 0.4, n) } else { 0.0 };
            let y = chain.process_frame([x, x], &settings);
            assert!(y[0].is_finite() && y[1].is_finite());
            peak = peak.max(y[0].abs()).max(y[1].abs());
        }
        assert!(peak < 8.0, "peak {peak}");
    }

    /// An impulse through the chain with every gain stage off: where it comes out, and the DC gain.
    fn impulse_peak(recording: bool) -> (usize, f64) {
        let mut settings = Settings { recording, ..Settings::default() };
        settings.eq.on = false;
        settings.compressor.on = false;
        settings.deesser.on = false;
        settings.reverb.on = false;
        let mut chain = Chain::new(RATE);
        chain.configure(&settings, DEFAULT_TEMPO_BPM);
        let length = latency_samples(RATE, false) + 200;
        let response: Vec<f64> = (0..length).map(|n| chain.process_frame(if n == 0 { [1.0, 1.0] } else { [0.0; 2] }, &settings)[0]).collect();
        let peak = (0..response.len()).max_by(|&a, &b| response[a].abs().total_cmp(&response[b].abs())).unwrap();
        (peak, response.iter().sum())
    }

    #[test]
    fn mixing_latency_matches_the_report() {
        let (peak, dc_gain) = impulse_peak(false);
        assert_eq!(peak, latency_samples(RATE, false), "impulse peak at {peak}");
        assert!((dc_gain - 1.0).abs() < 0.01, "passes at unity: {dc_gain}");
        assert_eq!(latency_samples(RATE, false), 2918);
    }

    #[test]
    fn recording_latency_is_zero_and_matches_the_report() {
        let (peak, dc_gain) = impulse_peak(true);
        assert_eq!(peak, latency_samples(RATE, true), "impulse peak at {peak}");
        assert_eq!(peak, 0);
        assert!((dc_gain - 1.0).abs() < 1e-9, "passes at unity: {dc_gain}");
        // Saturation still works without the oversampler.
        let mut settings = Settings { recording: true, ..Settings::default() };
        settings.saturation.on = true;
        settings.saturation.drive = 1.0;
        let mut chain = Chain::new(RATE);
        chain.configure(&settings, DEFAULT_TEMPO_BPM);
        let first = chain.process_frame([0.9, 0.9], &settings)[0];
        assert!(first.is_finite() && first > 0.0);
    }

    /// Only the parts a test names: everything else off, RECORDING on so the output lines up with
    /// the input sample for sample (no latency).
    pub(crate) fn bare() -> Settings {
        let mut s = Settings { recording: true, duck: 0.0, ..Settings::default() };
        s.eq.on = false;
        s.compressor.on = false;
        s.deesser.on = false;
        s.reverb.on = false;
        s
    }

    /// The test voice through the chain with `settings`, left channel.
    pub(crate) fn render(voice: &TestVoice, settings: &Settings) -> Vec<f64> {
        let mut chain = Chain::new(RATE);
        chain.configure(settings, DEFAULT_TEMPO_BPM);
        voice.samples.iter().map(|&x| chain.process_frame([x, x], settings)[0]).collect()
    }

    fn compress_only(amount: f64) -> Settings {
        let mut s = bare();
        s.compressor = CompressorSettings { on: true, ratio: 1.0, makeup_db: 0.0, macro_amount: amount, ..s.compressor };
        s
    }

    /// The input gain Auto Level would set for this voice (COMPRESS is tuned for an Auto-Levelled voice).
    pub(crate) fn auto_level_db(voice: &TestVoice) -> f64 {
        let mut listener = crate::assistant::LevelListener::new(RATE);
        let interleaved: Vec<f32> = voice.samples.iter().flat_map(|&x| [x as f32; 2]).collect();
        listener.add(&interleaved);
        crate::assistant::LEVEL_TARGET_DB - listener.level_db()
    }

    /// (loud − quiet gap, average level change, highest peak) of the voice through COMPRESS, with the
    /// voice `offset_db` away from its Auto Level.
    fn compress_result(voice: &TestVoice, amount: f64, offset_db: f64) -> (f64, f64, f64) {
        let input_db = auto_level_db(voice) + offset_db;
        let out = render(voice, &Settings { input_db, ..compress_only(amount) });
        let reference = render(voice, &Settings { input_db, ..compress_only(0.0) });
        let gap = rms_db(&voice.voiced(&out, &voice.loud)) - rms_db(&voice.voiced(&out, &voice.quiet));
        let phrases: Vec<_> = voice.loud.iter().chain(&voice.quiet).cloned().collect();
        let level = rms_db(&voice.voiced(&out, &phrases)) - rms_db(&voice.voiced(&reference, &phrases));
        let peak = 20.0 * out.iter().fold(0.0f64, |p, x| p.max(x.abs())).log10();
        (gap, level, peak)
    }

    /// The defaults keep a voice at the level it came in (within 1 dB): the makeup matches the
    /// compressor's reduction on the −18 dBFS RMS test voice (REAPER regression 2026-11-25).
    #[test]
    fn defaults_keep_the_voice_level() {
        let voice = test_voice(10.0);
        let out = render(&voice, &Settings::default());
        let phrases: Vec<_> = voice.loud.iter().chain(&voice.quiet).cloned().collect();
        let change = rms_db(&voice.voiced(&out, &phrases)) - rms_db(&voice.voiced(&voice.samples, &phrases));
        assert!(change.abs() < 1.0, "level moved {change:.2} dB");
    }

    #[test]
    fn compress_macro_narrows_the_gap_keeps_the_level_and_caps_peaks() {
        let voice = test_voice(10.0);
        let (input_gap, _, _) = compress_result(&voice, 0.0, 0.0);
        let (half_gap, half_level, half_peak) = compress_result(&voice, 0.5, 0.0);
        let (full_gap, full_level, full_peak) = compress_result(&voice, 1.0, 0.0);
        println!(
            "COMPRESS: gap {input_gap:.1} → {half_gap:.1} dB (50 %) → {full_gap:.1} dB (100 %); level {half_level:+.1} / {full_level:+.1} dB; peaks {half_peak:.1} / {full_peak:.1} dBFS"
        );
        // The 45 Hz rumble sits under the quiet phrases, so their gap reads a little under 18 dB.
        assert!((input_gap - QUIET_BELOW_DB).abs() < 1.5, "test voice gap {input_gap:.1}");
        assert!(half_gap < 0.75 * input_gap && full_gap < 0.45 * input_gap, "gaps {half_gap:.1} / {full_gap:.1}");
        assert!(half_level.abs() < 2.0 && full_level.abs() < 2.0, "level {half_level:.1} / {full_level:.1}");
        assert!(half_peak <= dynamics::LIMIT_DB + 1e-9 && full_peak <= dynamics::LIMIT_DB + 1e-9);
        // 12 dB too hot: the limiter holds every sample at −2 dBFS.
        let hot = render(&voice, &Settings { input_db: 12.0, ..compress_only(1.0) });
        let hot_peak = 20.0 * hot.iter().fold(0.0f64, |p, x| p.max(x.abs())).log10();
        println!("COMPRESS 100 % with the voice 12 dB too hot: peak {hot_peak:.2} dBFS");
        assert!(hot_peak <= dynamics::LIMIT_DB + 1e-9, "{hot_peak:.2}");
    }

    /// For RESEARCH.md and the Auto Level hint: COMPRESS 50 / 100 % with the voice off −18 dBFS RMS.
    /// `cargo test -p polish-vocal --release -- --ignored --nocapture print_compress_off_level`.
    #[test]
    #[ignore]
    fn print_compress_off_level() {
        let voice = test_voice(10.0);
        println!("test voice Auto Level: {:+.1} dB", auto_level_db(&voice));
        for offset in [-12.0, -9.0, -6.0, -4.0, -3.0, 0.0, 3.0, 4.0, 6.0, 9.0, 12.0] {
            let mut line = format!("voice {offset:+.0} dB from −18 dBFS:");
            for amount in [0.5, 1.0] {
                let (gap, level, _) = compress_result(&voice, amount, offset);
                line += &format!("  {:.0} %: gap {gap:.1} dB, level {level:+.1} dB", amount * 100.0);
            }
            println!("{line}");
        }
    }

    #[test]
    fn ducking_lowers_the_echoes_while_singing_and_not_between_phrases() {
        let mut s = bare();
        s.delay = DelaySettings { on: true, note: Note::Sixteenth, feedback: 0.0, level_db: 0.0 };
        // The high-pass keeps the 45 Hz rumble (−40 dBFS) from reading as a voice between phrases.
        s.eq.on = true;
        let voice = test_voice(5.0);
        let dry = render(&voice, &Settings { delay: DelaySettings { on: false, ..s.delay }, ..s });
        let echo = |duck: f64| -> Vec<f64> {
            let out = render(&voice, &Settings { duck, ..s });
            out.iter().zip(&dry).map(|(y, x)| y - x).collect()
        };
        let (open, ducked) = (echo(0.0), echo(1.0));
        // Inside the first phrase after the presence has risen, and late in the gap after it.
        let singing = (0.5 * RATE) as usize..(1.8 * RATE) as usize;
        let gap = ((PHRASE_S + GAP_S - 0.05) * RATE) as usize - 2_400..((PHRASE_S + GAP_S - 0.05) * RATE) as usize;
        let while_singing = rms_db(&ducked[singing.clone()]) - rms_db(&open[singing]);
        // The 1/16 echo (125 ms) of the phrase's end has died away by then; compare the follower instead.
        let mut ducker = Ducker::new(RATE);
        let mut after = (0.0, 0.0);
        let mut high_pass = tone::Equalizer::new(RATE);
        high_pass.configure(&s.eq);
        for &x in &voice.samples[..gap.end] {
            after = ducker.process(high_pass.process([x, x], 1.0), 1.0);
        }
        println!("ducking: echoes {while_singing:+.1} dB while singing (full: −{} dB); {:.1} dB left near the end of the gap", space::DUCK_ECHO_DB, after.0);
        assert!((while_singing + space::DUCK_ECHO_DB).abs() < 1.0, "{while_singing:.1} dB");
        // Recovery: from the end of the first phrase, how long until less than 0.5 dB of dip is left.
        let mut ducker = Ducker::new(RATE);
        let mut high_pass = tone::Equalizer::new(RATE);
        high_pass.configure(&s.eq);
        let phrase_end = (PHRASE_S * RATE) as usize;
        let mut recovered_at = None;
        for (n, &x) in voice.samples[..gap.end].iter().enumerate() {
            let (dip, _) = ducker.process(high_pass.process([x, x], 1.0), 1.0);
            if n >= phrase_end && dip < RECOVERED_DB && recovered_at.is_none() {
                recovered_at = Some((n - phrase_end) as f64 / RATE);
            }
        }
        let recovered_s = recovered_at.expect("recovers within the gap");
        println!("ducking: {:.1} dB left 0.45 s into the gap; back within 0.5 dB {:.2} s after the phrase", after.0, recovered_s);
        assert!(recovered_s < 0.45, "recovered after {recovered_s:.2} s");
    }

    #[test]
    fn dynamic_air_backs_off_on_the_s_and_stays_on_vowels() {
        let mut s = bare();
        s.eq = EqSettings { on: true, high_pass_hz: 20.0, air_db: 6.0, ..s.eq };
        s.deesser.on = true;
        let voice = test_voice(5.0);
        let static_air = render(&voice, &Settings { eq: EqSettings { dynamic_air: false, ..s.eq }, ..s });
        let dynamic = render(&voice, &s);
        let on_s = rms_db(&voice.sibilant(&dynamic)) - rms_db(&voice.sibilant(&static_air));
        let on_vowels = rms_db(&voice.voiced(&dynamic, &voice.loud)) - rms_db(&voice.voiced(&static_air, &voice.loud));
        println!("dynamic air: \"s\" {on_s:+.1} dB against a static +6 dB air shelf, vowels {on_vowels:+.2} dB");
        assert!(on_s < -1.5, "{on_s:.1} dB");
        assert!(on_vowels.abs() < 0.3, "{on_vowels:.2} dB");
    }

    #[test]
    fn high_pass_removes_the_rumble_of_the_test_voice() {
        let voice = test_voice(5.0);
        let mut s = bare();
        s.eq.on = true;
        s.eq.high_pass_hz = Register::Male.frequencies().high_pass_hz;
        let out = render(&voice, &s);
        let half = voice.samples.len() / 2;
        let rumble = tone_db(&out[half..], RUMBLE_HZ) - tone_db(&voice.samples[half..], RUMBLE_HZ);
        println!("high-pass {} Hz on the test voice: 45 Hz rumble {rumble:+.1} dB", s.eq.high_pass_hz);
        assert!(rumble < -9.0, "{rumble:.1}");
    }

    #[test]
    fn deesser_cuts_the_test_voices_s_and_leaves_the_vowels() {
        let voice = test_voice(5.0);
        let mut s = bare();
        s.deesser.on = true;
        let out = render(&voice, &s);
        let on_s = rms_db(&voice.sibilant(&out)) - rms_db(&voice.sibilant(&voice.samples));
        let vowels = rms_db(&voice.voiced(&out, &voice.loud)) - rms_db(&voice.voiced(&voice.samples, &voice.loud));
        println!("de-esser on the test voice: \"s\" {on_s:+.1} dB, vowels {vowels:+.2} dB");
        // Part of the "s" lies between 5 and 6 kHz, under the default split, and is left alone.
        assert!(on_s < -2.5 && vowels.abs() < 0.5, "s {on_s:.1}, vowels {vowels:.2}");
    }

    /// The level-matched bypass plays the dry input delayed by the reported latency; with pitch
    /// correction on, an in-tune voice must come out at that moment within half a period (PSOLA re-uses
    /// or skips whole periods, so each note may sit up to ±½ period off: ±2.3 ms at A3) and as loud.
    #[test]
    fn pitch_correction_keeps_the_voice_aligned_with_the_bypass() {
        let mut settings = bare();
        settings.recording = false;
        settings.pitch.on = true;
        // A3 with a few harmonics, in tune: nothing to correct.
        let input: Vec<f64> = (0..(1.5 * RATE) as usize).map(|n| (1..=6).map(|h| sine(220.0 * h as f64, 0.1 / h as f64, n)).sum()).collect();
        let mut chain = Chain::new(RATE);
        chain.configure(&settings, DEFAULT_TEMPO_BPM);
        let out: Vec<f64> = input.iter().map(|&x| chain.process_frame([x, x], &settings)[0]).collect();
        let latency = latency_samples(RATE, false);
        let window = (0.8 * RATE) as usize..(1.4 * RATE) as usize;
        let lag_match = |lag: i64| -> f64 { window.clone().map(|n| out[n] * input[(n as i64 - latency as i64 - lag) as usize]).sum() };
        let half_period = (0.5 * RATE / 220.0) as i64;
        // A periodic tone matches itself every period, so only a half period either side means anything.
        let best = (-half_period..=half_period).max_by(|&a, &b| lag_match(a).total_cmp(&lag_match(b))).unwrap();
        let level = rms_db(&out[window.clone()]) - rms_db(&input[window.start - latency..window.end - latency]);
        println!("pitch on, in-tune voice: lines up with the bypass at {best:+} samples, level {level:+.2} dB");
        assert!(best.abs() < half_period, "output shifted {best} samples against the delayed dry signal");
        assert!(level.abs() < 0.5, "{level:+.2} dB");
    }

    const HEARD: f64 = 1e-3;
    const RECOVERED_DB: f64 = 0.5;
    const MIXING_EARLY_SAMPLES: usize = 4;
    const MIXING_LATE_SAMPLES: usize = 24;

    /// Nothing new may look ahead: with each new module on, the first sound comes out exactly where
    /// it does with everything off (sample 0 in RECORDING, the oversampler's first tap when mixing).
    #[test]
    fn new_modules_add_no_latency() {
        let first_sound = |settings: &Settings| {
            let mut chain = Chain::new(RATE);
            chain.configure(settings, DEFAULT_TEMPO_BPM);
            // A 1 kHz cosine from its peak: inside the phone band, and something to hold for a
            // sample-and-hold. Heard = above −60 dBFS (the lo-fi modes quantise tiny values to 0).
            (0..latency_samples(RATE, false) + 100).position(|n| {
                let x = 0.5 * (std::f64::consts::TAU * 1_000.0 * n as f64 / RATE).cos();
                chain.process_frame([x; 2], settings)[0].abs() > HEARD
            })
        };
        let with = |recording: bool, edit: &dyn Fn(&mut Settings)| {
            let mut s = Settings { recording, ..bare() };
            edit(&mut s);
            s
        };
        type ModuleEdit<'a> = (&'a str, &'a dyn Fn(&mut Settings));
        let modules: [ModuleEdit; 7] = [
            ("compress", &|s| s.compressor = CompressorSettings { on: true, macro_amount: 1.0, ..s.compressor }),
            ("duck", &|s| {
                s.duck = 1.0;
                s.delay.on = true;
            }),
            ("dynamic air", &|s| {
                s.eq = EqSettings { on: true, air_db: 6.0, ..s.eq };
                s.deesser.on = true;
            }),
            ("input gain", &|s| s.input_db = 6.0),
            ("telephone", &|s| s.saturation = SaturationSettings { on: true, style: SaturationStyle::Telephone, drive: 0.5, mix: 1.0 }),
            ("fuzz/crush", &|s| s.saturation = SaturationSettings { on: true, style: SaturationStyle::Crush, drive: 0.5, mix: 1.0 }),
            ("register", &|s| {
                let f = Register::Female.frequencies();
                s.eq = EqSettings { on: true, high_pass_hz: f.high_pass_hz, body_hz: f.body_hz, presence_hz: f.presence_hz, ..s.eq };
            }),
        ];
        for recording in [true, false] {
            let baseline = first_sound(&with(recording, &|_| {})).unwrap();
            // Mixing: the oversampler's step response passes −60 dBFS a little before the reported latency.
            assert!(if recording { baseline == 0 } else { baseline <= latency_samples(RATE, false) }, "baseline {baseline}");
            for (name, edit) in &modules {
                let edited = with(recording, edit);
                let first = first_sound(&edited).unwrap_or(usize::MAX);
                // With saturation off the oversampler's place is a plain delay, which has no pre-ringing;
                // saturation styles are compared with saturation on at 0 % mix (the oversampler alone).
                let baseline = if edited.saturation.on {
                    first_sound(&with(recording, &|s| s.saturation = SaturationSettings { mix: 0.0, ..edited.saturation })).unwrap()
                } else {
                    baseline
                };
                // RECORDING is exact: every module answers on sample 0. While mixing the tone rises
                // through the oversampler's filter, so a gain change (makeup, input gain) moves the
                // −60 dBFS crossing a few samples, and Telephone's 300–3400 Hz band plus its 8-bit
                // quantiser add their rise (measured 17 samples at 48 kHz, 0.35 ms). Any buffer of a
                // module's own would add whole blocks (≥ 64 samples).
                let (early, late) = if recording { (0, 0) } else { (MIXING_EARLY_SAMPLES, MIXING_LATE_SAMPLES) };
                assert!(first + early >= baseline && first <= baseline + late, "{name}, recording {recording}: first sound at {first}, baseline {baseline}");
            }
        }
    }


    /// Renders the standard test voice before/after each control into `target/vocal-measurements/`
    /// (raw little-endian f32, 48 kHz mono); `tools/vocal_measurements.py` draws the PNGs into
    /// `plugins/vocal/measurements/`.
    /// `cargo test -p polish-vocal --release -- --ignored render_measurements`.
    #[test]
    #[ignore]
    fn render_measurements() {
        let out_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/vocal-measurements");
        std::fs::create_dir_all(&out_dir).unwrap();
        let voice = test_voice(10.0);
        // COMPRESS is shown on the Auto-Levelled voice, as it is meant to be used.
        let levelled = auto_level_db(&voice);
        let mut noisy = voice.samples.clone();
        let mut hiss = Noise::default();
        noisy.iter_mut().for_each(|x| *x += 0.003 * hiss.next());
        let write = |name: &str, samples: &[f64]| {
            let bytes: Vec<u8> = samples.iter().flat_map(|&x| (x as f32).to_le_bytes()).collect();
            std::fs::write(out_dir.join(format!("{name}.f32")), bytes).unwrap();
        };
        let with = |edit: &dyn Fn(&mut Settings)| {
            let mut s = bare();
            edit(&mut s);
            s
        };
        let cases: Vec<(&str, &[f64], Settings, Settings)> = vec![
            ("noise_reduction", &noisy, bare(), with(&|s| {
                s.recording = false;
                s.noise.on = true;
            })),
            ("gate", &voice.samples, bare(), with(&|s| s.gate = GateSettings { on: true, threshold_db: -45.0, range_db: 12.0 })),
            ("high_pass", &voice.samples, bare(), with(&|s| s.eq.on = true)),
            ("de_esser", &voice.samples, bare(), with(&|s| s.deesser.on = true)),
            ("dynamic_air", &voice.samples, with(&|s| {
                s.eq = EqSettings { on: true, air_db: 6.0, dynamic_air: false, ..s.eq };
                s.deesser.on = true;
            }), with(&|s| {
                s.eq = EqSettings { on: true, air_db: 6.0, ..s.eq };
                s.deesser.on = true;
            })),
            ("compress_50", &voice.samples, Settings { input_db: levelled, ..bare() }, Settings { input_db: levelled, ..compress_only(0.5) }),
            ("compress_100", &voice.samples, Settings { input_db: levelled, ..bare() }, Settings { input_db: levelled, ..compress_only(1.0) }),
            ("duck", &voice.samples, with(&|s| {
                s.eq.on = true;
                s.delay = DelaySettings { on: true, note: Note::Eighth, feedback: 0.3, level_db: 0.0 };
            }), with(&|s| {
                s.eq.on = true;
                s.delay = DelaySettings { on: true, note: Note::Eighth, feedback: 0.3, level_db: 0.0 };
                s.duck = 1.0;
            })),
            ("saturate_telephone", &voice.samples, bare(), with(&|s| s.saturation = SaturationSettings { on: true, style: SaturationStyle::Telephone, drive: 0.5, mix: 1.0 })),
            ("saturate_crush", &voice.samples, bare(), with(&|s| s.saturation = SaturationSettings { on: true, style: SaturationStyle::Crush, drive: 0.5, mix: 1.0 })),
        ];
        for (name, input, before, after) in cases {
            let render_input = |settings: &Settings| -> Vec<f64> {
                let mut chain = Chain::new(RATE);
                chain.configure(settings, DEFAULT_TEMPO_BPM);
                let latency = latency_samples(RATE, settings.recording);
                let mut out: Vec<f64> = input.iter().chain(std::iter::repeat_n(&0.0, latency)).map(|&x| chain.process_frame([x, x], settings)[0]).collect();
                out.drain(..latency);
                out
            };
            write(&format!("{name}.before"), &render_input(&before));
            write(&format!("{name}.after"), &render_input(&after));
        }
    }

}

