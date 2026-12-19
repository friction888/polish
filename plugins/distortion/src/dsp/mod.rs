//! Polish Distortion's signal path. Design and sources: RESEARCH.md; chain: FAMILY_PLAN.md.
//!
//! Input → [vocal: de-esser] → [bass: LR4 split, low band delayed] → oversample → circuit → amp →
//! downsample → [bass: + clean low × blend] → cabinet → trim (level match) → level → mix with dry.

pub mod amp;
pub mod cabinet;
pub mod measure;
pub 
use amp::Amp;
use cabinet::ImpulseResponse;
use circuits::Circuit;
use polish_dsp::deesser::DeEsser;
use polish_dsp::filters::{Cascade, Delay, Filter, lr4_high, lr4_low};
use polish_dsp::units::db_to_gain;
use nice_plug::prelude::Enum;
use polish_dsp::oversampling::{self, HalfbandOversampler, Oversampler};

/// Host latency in both qualities, so changing quality never changes it. Kept at the 71 samples of the
/// original two 95-tap stages; both paths now pad up to it.
pub const LATENCY_SAMPLES: usize = 71;
/// The 4× path's inner stage (2× → 4×) only has to keep 0–24 kHz and reject 72–96 kHz (at a 48 kHz host
/// rate), a far wider transition than the first stage's, so 31 taps reach the same ~100 dB.
const INNER_BRANCH: usize = 16;
/// Inner round trip plus one 2×-rate sample of delay, in base-rate samples.
const INNER_LATENCY: usize = HalfbandOversampler::<INNER_BRANCH>::LATENCY.div_ceil(2);
const HIGH_PAD: usize = LATENCY_SAMPLES - oversampling::LATENCY_SAMPLES - INNER_LATENCY;
/// At and above this host rate High runs at 2×: the circuit already runs at ≥ 176.4 kHz, the internal
/// rate High reaches at 4× from 44.1 kHz.
const HIGH_AT_2X_FROM_HZ: f64 = 88_200.0;
/// Vocal de-esser split: sibilance sits at 4–10 kHz (male 3–6, female 6–8 kHz).
const DEESS_SPLIT_HZ: f64 = 5_000.0;
/// De-ess reduction at full amount; the common split-band setting is −6 dB (amount 0.5).
const DEESS_MAX_RANGE_DB: f64 = 12.0;
const STANDARD_PAD: usize = LATENCY_SAMPLES - oversampling::LATENCY_SAMPLES;
/// Removes the DC that asymmetric curves leave behind.
const DC_BLOCKER_HZ: f64 = 10.0;
const SCRATCH_FRAMES: usize = 1024;

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Guitar,
    Bass,
    Vocal,
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuitarModel {
    Chief,
    Mice,
    #[name = "Yellow Drive"]
    YellowDrive,
    #[name = "Tube Louder"]
    TubeLouder,
    #[name = "Big Quilt"]
    BigQuilt,
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum BassModel {
    #[name = "Grit Box"]
    GritBox,
    Obsidian,
    #[name = "Big Pillow"]
    BigPillow,
    Cramped,
    #[name = "Mice Bass"]
    MiceBass,
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum VocalMode {
    #[name = "Warm tube"]
    WarmTube,
    Tape,
    Telephone,
    #[name = "Fuzz/crush"]
    FuzzCrush,
}

pub use polish_dsp::circuits::{self, Model};

/// Which source a circuit belongs to (the model list lives in polish-dsp).
pub trait ModelSource {
    fn source(self) -> Source;
}

impl ModelSource for Model {
    fn source(self) -> Source {
        match self {
            Self::Chief | Self::Mice | Self::YellowDrive | Self::TubeLouder | Self::BigQuilt => Source::Guitar,
            Self::GritBox | Self::Obsidian | Self::BigPillow | Self::Cramped | Self::MiceBass => Source::Bass,
            Self::WarmTube | Self::Tape | Self::Telephone | Self::FuzzCrush => Source::Vocal,
        }
    }
}

impl From<GuitarModel> for Model {
    fn from(model: GuitarModel) -> Self {
        match model {
            GuitarModel::Chief => Self::Chief,
            GuitarModel::Mice => Self::Mice,
            GuitarModel::YellowDrive => Self::YellowDrive,
            GuitarModel::TubeLouder => Self::TubeLouder,
            GuitarModel::BigQuilt => Self::BigQuilt,
        }
    }
}

impl From<BassModel> for Model {
    fn from(model: BassModel) -> Self {
        match model {
            BassModel::GritBox => Self::GritBox,
            BassModel::Obsidian => Self::Obsidian,
            BassModel::BigPillow => Self::BigPillow,
            BassModel::Cramped => Self::Cramped,
            BassModel::MiceBass => Self::MiceBass,
        }
    }
}

impl From<VocalMode> for Model {
    fn from(mode: VocalMode) -> Self {
        match mode {
            VocalMode::WarmTube => Self::WarmTube,
            VocalMode::Tape => Self::Tape,
            VocalMode::Telephone => Self::Telephone,
            VocalMode::FuzzCrush => Self::FuzzCrush,
        }
    }
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Voicing {
    Clean,
    Crunch,
    Lead,
    Bass,
}

/// No cabinet, the user's IR, or one entry of `cabinet::CABINETS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cabinet {
    Off,
    YourIr,
    BuiltIn(usize),
}

impl Cabinet {
    pub const OPEN_1X12: Self = Self::BuiltIn(0);
    pub const CLOSED_4X12: Self = Self::BuiltIn(1);
    pub const BASS_8X10: Self = Self::BuiltIn(2);
    /// Parameter values: 0 Off, 1 Your IR, then the table in order (append-only, so saved projects keep
    /// their cabinet).
    const FIRST_BUILT_IN: i32 = 2;

    pub fn count() -> i32 {
        Self::FIRST_BUILT_IN + cabinet::CABINETS.len() as i32
    }

    pub fn index(self) -> i32 {
        match self {
            Self::Off => 0,
            Self::YourIr => 1,
            Self::BuiltIn(table) => Self::FIRST_BUILT_IN + table as i32,
        }
    }

    pub fn from_index(index: i32) -> Self {
        match index {
            0 => Self::Off,
            1 => Self::YourIr,
            _ => Self::BuiltIn(((index - Self::FIRST_BUILT_IN) as usize).min(cabinet::CABINETS.len() - 1)),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::YourIr => "Your IR",
            Self::BuiltIn(table) => cabinet::CABINETS[table].name,
        }
    }
}

/// Standard runs at 2×, High at 4×; offline renders always use High.
#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    Standard,
    High,
}

impl Quality {
    /// The quality that actually runs at `rate`: High needs no 4× at high host rates.
    fn at_rate(self, rate: f64) -> Self {
        if rate >= HIGH_AT_2X_FROM_HZ { Self::Standard } else { self }
    }

    fn factor(self) -> f64 {
        match self {
            Self::Standard => 2.0,
            Self::High => 4.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AmpSettings {
    pub enabled: bool,
    pub voicing: Voicing,
    /// Knobs 0–1; noon is neutral.
    pub gain: f64,
    pub bass: f64,
    pub mid: f64,
    pub treble: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub input_db: f64,
    pub model: Model,
    /// 0–1, the circuit's gain pot.
    pub drive: f64,
    /// 0–1, the circuit's tone control.
    pub tone: f64,
    pub level_db: f64,
    /// 0–1 dry/wet.
    pub mix: f64,
    /// Bass only: 0–1 level of the clean low band.
    pub blend: f64,
    pub crossover_hz: f64,
    /// Vocal only: 0–1 de-esser amount.
    pub deess: f64,
    pub amp: AmpSettings,
    pub cabinet: Cabinet,
    pub quality: Quality,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            input_db: 0.0,
            model: Model::TubeLouder,
            drive: 0.5,
            tone: 0.5,
            level_db: 0.0,
            mix: 1.0,
            blend: 1.0,
            crossover_hz: 150.0,
            deess: 0.5,
            amp: AmpSettings { enabled: true, voicing: Voicing::Clean, gain: 0.5, bass: 0.5, mid: 0.5, treble: 0.5 },
            cabinet: Cabinet::CLOSED_4X12,
            quality: Quality::High,
        }
    }
}

/// One base-rate sample through 2× or 4× processing, with the same 71-sample delay either way.
#[derive(Default)]
struct Oversampling {
    first: Oversampler,
    second: HalfbandOversampler<INNER_BRANCH>,
    /// One 2×-rate sample of delay, so the 4× path lands on a whole base-rate sample.
    half_step: f64,
    standard_pad: Delay<STANDARD_PAD>,
    high_pad: Delay<HIGH_PAD>,
}

impl Oversampling {
    fn process(&mut self, x: f64, quality: Quality, mut process: impl FnMut(f64) -> f64) -> f64 {
        let up = self.first.upsample(x);
        match quality {
            Quality::Standard => {
                let y = self.first.downsample(up.map(&mut process));
                self.standard_pad.process(y)
            }
            Quality::High => {
                let down = up.map(|sample| {
                    let delayed = std::mem::replace(&mut self.half_step, sample);
                    let inner = self.second.upsample(delayed);
                    self.second.downsample(inner.map(&mut process))
                });
                let y = self.first.downsample(down);
                self.high_pad.process(y)
            }
        }
    }
}

struct Channel {
    deesser: DeEsser,
    split_low: Cascade<2>,
    split_high: Cascade<2>,
    low_delay: Delay<LATENCY_SAMPLES>,
    dry_delay: Delay<LATENCY_SAMPLES>,
    oversampling: Oversampling,
    circuit: Circuit,
    amp: Amp,
    dc_blocker: Filter,
    cabinet: Cascade<{ cabinet::STAGES }>,
}

impl Channel {
    fn new(model: Model) -> Self {
        Self {
            deesser: DeEsser::default(),
            split_low: Cascade::default(),
            split_high: Cascade::default(),
            low_delay: Delay::default(),
            dry_delay: Delay::default(),
            oversampling: Oversampling::default(),
            circuit: Circuit::new(model),
            amp: Amp::default(),
            dc_blocker: Filter::default(),
            cabinet: Cascade::default(),
        }
    }

    /// Returns (wet before the user's IR, dry delayed to line up with it).
    fn process(&mut self, x: f64, input_gain: f64, settings: &Settings) -> (f64, f64) {
        let dry = self.dry_delay.process(x);
        let mut signal = input_gain * x;
        let source = settings.model.source();
        if source == Source::Vocal {
            // The filters always run so switching de-essing on doesn't click; at 0 the vocal stays untouched.
            let deessed = self.deesser.process([signal, signal], settings.deess * DEESS_MAX_RANGE_DB).0[0];
            if settings.deess > 0.0 {
                signal = deessed;
            }
        }
        let (into_circuit, clean_low) = if source == Source::Bass {
            let low = self.low_delay.process(self.split_low.process(signal));
            (self.split_high.process(signal), settings.blend * low)
        } else {
            (signal, 0.0)
        };
        let Self { oversampling, circuit, amp, .. } = self;
        let distorted = oversampling.process(into_circuit, settings.quality, |u| amp.process(circuit.process(u)));
        let wet = self.cabinet.process(self.dc_blocker.process(distorted) + clean_low);
        (wet, dry)
    }
}

/// Output gains that level-match the current settings (see `measure::trim`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Trim {
    /// Brings the processed (wet) signal to the input's loudness.
    pub wet_db: f64,
    /// Corrects the dry/wet sum, which comes out quieter when the wet part is decorrelated.
    pub mix_db: f64,
}

impl Trim {
    pub const NONE: Self = Self { wet_db: 0.0, mix_db: 0.0 };
}

/// Linear ramp across a block, so gain changes don't click.
#[derive(Clone, Copy)]
struct Ramp {
    current: f64,
}

impl Ramp {
    fn step(&mut self, target: f64, index: usize, length: usize) -> f64 {
        let value = self.current + (target - self.current) * (index + 1) as f64 / length as f64;
        if index + 1 == length {
            self.current = target;
        }
        value
    }
}

/// Whole stereo engine.
pub struct Engine {
    rate: f64,
    channels: [Channel; 2],
    configured: Option<Settings>,
    cabinet_makeup: f64,
    impulse: Option<ImpulseResponse>,
    /// Level-match trim, set from outside (see `measure::trim`).
    trim: Trim,
    input_gain: Ramp,
    wet_gain: Ramp,
    output_gain: Ramp,
    mix: Ramp,
    wet: [Vec<f32>; 2],
    dry: [Vec<f32>; 2],
}

impl Engine {
    pub fn new(rate: f64) -> Self {
        let model = Settings::default().model;
        Self {
            rate,
            channels: [Channel::new(model), Channel::new(model)],
            configured: None,
            cabinet_makeup: 1.0,
            impulse: None,
            trim: Trim::NONE,
            input_gain: Ramp { current: 1.0 },
            wet_gain: Ramp { current: 1.0 },
            output_gain: Ramp { current: 1.0 },
            mix: Ramp { current: 1.0 },
            wet: [vec![0.0; SCRATCH_FRAMES], vec![0.0; SCRATCH_FRAMES]],
            dry: [vec![0.0; SCRATCH_FRAMES], vec![0.0; SCRATCH_FRAMES]],
        }
    }

    pub fn set_trim(&mut self, trim: Trim) {
        self.trim = trim;
    }

    /// Swaps in a new IR and returns the old one, so the caller can free it off the audio thread.
    pub fn replace_impulse(&mut self, impulse: Option<ImpulseResponse>) -> Option<ImpulseResponse> {
        std::mem::replace(&mut self.impulse, impulse)
    }

    pub fn impulse(&self) -> Option<&ImpulseResponse> {
        self.impulse.as_ref()
    }

    fn configure(&mut self, settings: &Settings) {
        if self.configured.as_ref() == Some(settings) {
            return;
        }
        let model_changed = self.configured.is_none_or(|old| old.model != settings.model);
        let oversampled_rate = self.rate * settings.quality.factor();
        let (cabinet, makeup) = cabinet::design(settings.cabinet, self.rate);
        for channel in &mut self.channels {
            if model_changed {
                channel.circuit = Circuit::new(settings.model);
            }
            channel.circuit.configure(settings.drive, settings.tone, oversampled_rate);
            channel.amp.configure(&settings.amp, oversampled_rate);
            channel.deesser.configure(self.rate, DEESS_SPLIT_HZ);
            channel.split_low.retune(lr4_low(settings.crossover_hz, self.rate));
            channel.split_high.retune(lr4_high(settings.crossover_hz, self.rate));
            channel.dc_blocker.retune(Filter::high_pass_1(DC_BLOCKER_HZ, self.rate));
            channel.cabinet.retune(cabinet);
        }
        self.cabinet_makeup = makeup;
        self.configured = Some(*settings);
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], settings: &Settings) {
        let settings = &Settings { quality: settings.quality.at_rate(self.rate), ..*settings };
        self.configure(settings);
        let use_impulse = settings.cabinet == Cabinet::YourIr;
        for (left, right) in left.chunks_mut(SCRATCH_FRAMES).zip(right.chunks_mut(SCRATCH_FRAMES)) {
            let length = left.len();
            for index in 0..length {
                let input_gain = self.input_gain.step(db_to_gain(settings.input_db), index, length);
                for (channel_index, sample) in [left[index], right[index]].into_iter().enumerate() {
                    let (wet, dry) = self.channels[channel_index].process(sample as f64, input_gain, settings);
                    self.wet[channel_index][index] = (wet * self.cabinet_makeup) as f32;
                    self.dry[channel_index][index] = dry as f32;
                }
            }
            if use_impulse && let Some(impulse) = self.impulse.as_mut() {
                for (convolver, wet) in impulse.convolvers.iter_mut().zip(&mut self.wet) {
                    let block = &mut wet[..length];
                    let input: [f32; SCRATCH_FRAMES] = std::array::from_fn(|i| block.get(i).copied().unwrap_or(0.0));
                    convolver.process(&input[..length], block).expect("matching lengths");
                }
            }
            let wet_gain_target = db_to_gain(self.trim.wet_db);
            let output_gain_target = db_to_gain(settings.level_db + self.trim.mix_db);
            for index in 0..length {
                let wet_gain = self.wet_gain.step(wet_gain_target, index, length);
                let output_gain = self.output_gain.step(output_gain_target, index, length);
                let mix = self.mix.step(settings.mix, index, length);
                for (channel_index, sample) in [&mut left[index], &mut right[index]].into_iter().enumerate() {
                    let wet = self.wet[channel_index][index] as f64 * wet_gain;
                    let dry = self.dry[channel_index][index] as f64;
                    *sample = ((dry * (1.0 - mix) + wet * mix) * output_gain) as f32;
                }
            }
        }
    }

    /// One frame, for measurements (the IR path works on blocks, but frames of one are fine).
    pub fn process_frame(&mut self, frame: [f32; 2], settings: &Settings) -> [f32; 2] {
        let (mut left, mut right) = ([frame[0]], [frame[1]]);
        self.process(&mut left, &mut right, settings);
        [left[0], right[0]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    fn clean_settings(quality: Quality) -> Settings {
        Settings {
            model: Model::WarmTube,
            drive: 0.0,
            deess: 0.0,
            amp: AmpSettings { enabled: false, ..Settings::default().amp },
            cabinet: Cabinet::Off,
            quality,
            ..Settings::default()
        }
    }

    #[test]
    fn latency_is_71_samples_in_both_qualities() {
        for rate in [RATE, 96_000.0] {
            for quality in [Quality::Standard, Quality::High] {
                let mut engine = Engine::new(rate);
                let settings = clean_settings(quality);
                let out: Vec<f32> = (0..300).map(|n| engine.process_frame([if n == 0 { 1e-3 } else { 0.0 }; 2], &settings)[0]).collect();
                let peak = out.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap().0;
                assert_eq!(peak, LATENCY_SAMPLES, "{quality:?} at {rate} Hz");
            }
        }
    }

    #[test]
    fn inner_stage_keeps_the_audio_band_and_rejects_its_images() {
        let inner = HalfbandOversampler::<INNER_BRANCH>::default();
        // As fractions of the 4× rate: 0–24 kHz and 72–96 kHz at a 48 kHz host rate.
        let passband = (0..=100).map(|i| inner.response_db(0.125 * i as f64 / 100.0).abs()).fold(0.0, f64::max);
        let stopband = (0..=100).map(|i| inner.response_db(0.375 + 0.125 * i as f64 / 100.0)).fold(f64::MIN, f64::max);
        assert!(passband < 0.001 && stopband < -99.0, "passband ±{passband} dB, stopband {stopband} dB");
    }

    #[test]
    fn high_runs_at_2x_from_88_2_khz() {
        assert_eq!(Quality::High.at_rate(48_000.0), Quality::High);
        assert_eq!(Quality::High.at_rate(88_200.0), Quality::Standard);
    }

    #[test]
    fn dry_mix_is_the_delayed_input() {
        let mut engine = Engine::new(RATE);
        let settings = Settings { mix: 0.0, ..Settings::default() };
        let input: Vec<f32> = (0..2_000).map(|n| (n as f32 * 0.05).sin() * 0.3).collect();
        // Let the mix ramp settle on the first block.
        engine.process_frame([0.0; 2], &settings);
        let out: Vec<f32> = input.iter().map(|&x| engine.process_frame([x, x], &settings)[0]).collect();
        for n in LATENCY_SAMPLES..out.len() {
            assert!((out[n] - input[n - LATENCY_SAMPLES]).abs() < 1e-6, "sample {n}");
        }
    }

    #[test]
    fn bass_blend_adds_the_clean_low_band() {
        // Same drive with blend on and off: the difference is the clean, delayed low band — the 50 Hz
        // note at full level with no harmonics, however hard the high band is driven.
        let run = |blend: f64| {
            let mut engine = Engine::new(RATE);
            let settings = Settings {
                model: Model::Obsidian,
                drive: 1.0,
                blend,
                amp: AmpSettings { enabled: false, ..Settings::default().amp },
                cabinet: Cabinet::Off,
                ..Settings::default()
            };
            (0..RATE as usize)
                .map(|n| engine.process_frame([0.3 * (std::f64::consts::TAU * 50.0 * n as f64 / RATE).sin() as f32; 2], &settings)[0])
                .collect::<Vec<f32>>()
        };
        let difference: Vec<f32> = run(1.0).iter().zip(run(0.0)).map(|(a, b)| a - b).skip(24_000).collect();
        let fundamental = measure::tone_amplitude(&difference, 50.0, RATE);
        assert!((fundamental - 0.3).abs() < 0.02, "{fundamental:.3}");
        assert!(measure::tone_amplitude(&difference, 150.0, RATE) < 1e-3);
    }
}
