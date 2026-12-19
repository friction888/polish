//! Parameters for the Phase 2 character modules (Vintage EQ, Vintage Comp, Impact, Low-end focus,
//! Bass control, Tape, Vintage Limiter). Every module has its own On switch and is off by default.

use crate::dynamics_params::DYNAMICS_BAND_NAMES;
use nice_plug::prelude::*;
use polish_dsp::character::{
    BassControlSettings, CharacterSettings, ImpactSettings, LowEndFocusSettings, TapeSettings, TapeSpeed,
    VintageCompSettings, VintageEqSettings, VintageLimiterSettings, VintageTiming, vintage_eq,
};
use polish_dsp::crossover::BAND_COUNT;

fn decibels(name: &str, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min, max }).with_step_size(0.1).with_unit(" dB")
}

fn percent(name: &str, default: f32, min: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min, max: 100.0 }).with_step_size(1.0).with_unit(" %")
}

fn hertz(name: &str, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Skewed { min, max, factor: FloatRange::skew_factor(-1.0) })
        .with_step_size(1.0)
        .with_unit(" Hz")
}

#[derive(Enum, PartialEq, Eq, Clone, Copy, Debug)]
pub enum LowFrequency {
    #[name = "20 Hz"]
    Hz20,
    #[name = "30 Hz"]
    Hz30,
    #[name = "60 Hz"]
    Hz60,
    #[name = "100 Hz"]
    Hz100,
}

#[derive(Enum, PartialEq, Eq, Clone, Copy, Debug)]
pub enum HighBoostFrequency {
    #[name = "3k"]
    K3,
    #[name = "4k"]
    K4,
    #[name = "5k"]
    K5,
    #[name = "8k"]
    K8,
    #[name = "10k"]
    K10,
    #[name = "12k"]
    K12,
    #[name = "16k"]
    K16,
}

#[derive(Enum, PartialEq, Eq, Clone, Copy, Debug)]
pub enum HighAttenFrequency {
    #[name = "5k"]
    K5,
    #[name = "10k"]
    K10,
    #[name = "20k"]
    K20,
}

#[derive(Params)]
pub struct VintageEqParams {
    #[id = "veq_on"]
    pub enabled: BoolParam,
    #[id = "veq_low_freq"]
    pub low_frequency: EnumParam<LowFrequency>,
    #[id = "veq_low_boost"]
    pub low_boost: FloatParam,
    #[id = "veq_low_atten"]
    pub low_atten: FloatParam,
    #[id = "veq_high_freq"]
    pub high_boost_frequency: EnumParam<HighBoostFrequency>,
    #[id = "veq_high_boost"]
    pub high_boost: FloatParam,
    #[id = "veq_high_bw"]
    pub high_bandwidth: FloatParam,
    #[id = "veq_atten_freq"]
    pub high_atten_frequency: EnumParam<HighAttenFrequency>,
    #[id = "veq_high_atten"]
    pub high_atten: FloatParam,
}

impl Default for VintageEqParams {
    fn default() -> Self {
        Self {
            enabled: BoolParam::new("Vintage EQ On", false),
            low_frequency: EnumParam::new("Vintage EQ Low Frequency", LowFrequency::Hz30),
            low_boost: decibels("Vintage EQ Low Boost", 0.0, 0.0, vintage_eq::MAX_LOW_BOOST_DB),
            low_atten: decibels("Vintage EQ Low Atten", 0.0, 0.0, vintage_eq::MAX_LOW_ATTEN_DB),
            high_boost_frequency: EnumParam::new("Vintage EQ High Frequency", HighBoostFrequency::K10),
            high_boost: decibels("Vintage EQ High Boost", 0.0, 0.0, vintage_eq::MAX_HIGH_BOOST_DB),
            high_bandwidth: FloatParam::new("Vintage EQ Bandwidth", 0.7, FloatRange::Linear { min: 0.3, max: 3.0 })
                .with_step_size(0.01),
            high_atten_frequency: EnumParam::new("Vintage EQ Atten Frequency", HighAttenFrequency::K20),
            high_atten: decibels("Vintage EQ High Atten", 0.0, 0.0, vintage_eq::MAX_HIGH_ATTEN_DB),
        }
    }
}

impl VintageEqParams {
    fn settings(&self) -> VintageEqSettings {
        VintageEqSettings {
            low_frequency_hz: vintage_eq::LOW_FREQUENCIES_HZ[self.low_frequency.value() as usize],
            low_boost_db: self.low_boost.value(),
            low_atten_db: self.low_atten.value(),
            high_boost_frequency_hz: vintage_eq::HIGH_BOOST_FREQUENCIES_HZ[self.high_boost_frequency.value() as usize],
            high_boost_db: self.high_boost.value(),
            high_bandwidth_q: self.high_bandwidth.value(),
            high_atten_frequency_hz: vintage_eq::HIGH_ATTEN_FREQUENCIES_HZ[self.high_atten_frequency.value() as usize],
            high_atten_db: self.high_atten.value(),
        }
    }
}

#[derive(Params)]
pub struct VintageCompParams {
    #[id = "vcomp_on"]
    pub enabled: BoolParam,
    #[id = "vcomp_reduction"]
    pub peak_reduction: FloatParam,
    #[id = "vcomp_gain"]
    pub gain: FloatParam,
    #[id = "vcomp_limit"]
    pub limit: BoolParam,
    #[id = "vcomp_mix"]
    pub mix: FloatParam,
}

impl Default for VintageCompParams {
    fn default() -> Self {
        Self {
            enabled: BoolParam::new("Vintage Comp On", false),
            peak_reduction: FloatParam::new("Vintage Comp Peak Reduction", 0.0, FloatRange::Linear { min: 0.0, max: 100.0 })
                .with_step_size(0.1),
            gain: decibels("Vintage Comp Gain", 0.0, -12.0, 12.0),
            limit: BoolParam::new("Vintage Comp Limit", false),
            mix: percent("Vintage Comp Mix", 100.0, 0.0),
        }
    }
}

#[derive(Params)]
pub struct ImpactBandParams {
    #[id = "imp_amount"]
    pub amount: FloatParam,
}

#[derive(Params)]
pub struct ImpactParams {
    #[id = "imp_on"]
    pub enabled: BoolParam,
    #[nested(array, group = "Impact Band")]
    pub bands: [ImpactBandParams; BAND_COUNT],
}

impl Default for ImpactParams {
    fn default() -> Self {
        Self {
            enabled: BoolParam::new("Impact On", false),
            bands: std::array::from_fn(|index| ImpactBandParams {
                amount: percent(&format!("Impact {}", DYNAMICS_BAND_NAMES[index]), 0.0, -100.0),
            }),
        }
    }
}

#[derive(Params)]
pub struct LowEndFocusParams {
    #[id = "lef_on"]
    pub enabled: BoolParam,
    #[id = "lef_cutoff"]
    pub cutoff: FloatParam,
    #[id = "lef_contrast"]
    pub contrast: FloatParam,
    #[id = "lef_gain"]
    pub gain: FloatParam,
}

impl Default for LowEndFocusParams {
    fn default() -> Self {
        Self {
            enabled: BoolParam::new("Low-end Focus On", false),
            cutoff: hertz("Low-end Focus Cutoff", 150.0, 40.0, 300.0),
            contrast: percent("Low-end Focus Contrast", 0.0, -100.0),
            gain: decibels("Low-end Focus Gain", 0.0, -6.0, 6.0),
        }
    }
}

#[derive(Params)]
pub struct BassControlParams {
    #[id = "bass_on"]
    pub enabled: BoolParam,
    #[id = "bass_freq"]
    pub frequency: FloatParam,
    #[id = "bass_shelf"]
    pub shelf: FloatParam,
    #[id = "bass_tighten"]
    pub tighten: FloatParam,
    #[id = "bass_harm"]
    pub harmonics: FloatParam,
    #[id = "bass_harm_src"]
    pub harmonics_source: FloatParam,
}

impl Default for BassControlParams {
    fn default() -> Self {
        Self {
            enabled: BoolParam::new("Bass Control On", false),
            frequency: hertz("Bass Control Frequency", 100.0, 40.0, 250.0),
            shelf: decibels("Bass Control Shelf", 0.0, -6.0, 6.0),
            tighten: percent("Bass Control Tighten", 0.0, 0.0),
            harmonics: percent("Bass Control Harmonics", 0.0, 0.0),
            harmonics_source: hertz("Bass Control Harmonics Source", 60.0, 30.0, 120.0),
        }
    }
}

#[derive(Enum, PartialEq, Eq, Clone, Copy, Debug)]
pub enum TapeSpeedParam {
    #[name = "7.5 ips"]
    Ips7_5,
    #[name = "15 ips"]
    Ips15,
    #[name = "30 ips"]
    Ips30,
}

#[derive(Params)]
pub struct TapeParams {
    #[id = "tape_on"]
    pub enabled: BoolParam,
    #[id = "tape_drive"]
    pub drive: FloatParam,
    #[id = "tape_speed"]
    pub speed: EnumParam<TapeSpeedParam>,
    #[id = "tape_color"]
    pub color: FloatParam,
    #[id = "tape_mix"]
    pub mix: FloatParam,
}

impl Default for TapeParams {
    fn default() -> Self {
        Self {
            enabled: BoolParam::new("Tape On", false),
            drive: decibels("Tape Drive", 3.0, 0.0, 18.0),
            speed: EnumParam::new("Tape Speed", TapeSpeedParam::Ips15),
            color: percent("Tape Color", 50.0, 0.0),
            mix: percent("Tape Mix", 100.0, 0.0),
        }
    }
}

#[derive(Enum, PartialEq, Eq, Clone, Copy, Debug)]
pub enum TimingParam {
    Fast,
    Medium,
    Slow,
    Auto,
}

#[derive(Params)]
pub struct VintageLimiterParams {
    #[id = "vlim_on"]
    pub enabled: BoolParam,
    #[id = "vlim_input"]
    pub input: FloatParam,
    #[id = "vlim_threshold"]
    pub threshold: FloatParam,
    #[id = "vlim_timing"]
    pub timing: EnumParam<TimingParam>,
    #[id = "vlim_tube"]
    pub tube: FloatParam,
    #[id = "vlim_output"]
    pub output: FloatParam,
}

impl Default for VintageLimiterParams {
    fn default() -> Self {
        Self {
            enabled: BoolParam::new("Vintage Limiter On", false),
            input: decibels("Vintage Limiter Input", 0.0, -12.0, 18.0),
            threshold: decibels("Vintage Limiter Threshold", -6.0, -30.0, 0.0),
            timing: EnumParam::new("Vintage Limiter Timing", TimingParam::Medium),
            tube: percent("Vintage Limiter Tube", 30.0, 0.0),
            output: decibels("Vintage Limiter Output", 0.0, -12.0, 12.0),
        }
    }
}

#[derive(Params, Default)]
pub struct CharacterParams {
    #[nested(group = "Vintage EQ")]
    pub vintage_eq: VintageEqParams,
    #[nested(group = "Vintage Comp")]
    pub vintage_comp: VintageCompParams,
    #[nested(group = "Impact")]
    pub impact: ImpactParams,
    #[nested(group = "Low-end Focus")]
    pub low_end_focus: LowEndFocusParams,
    #[nested(group = "Bass Control")]
    pub bass_control: BassControlParams,
    #[nested(group = "Tape")]
    pub tape: TapeParams,
    #[nested(group = "Vintage Limiter")]
    pub vintage_limiter: VintageLimiterParams,
}

impl CharacterParams {
    /// Current values as DSP settings; modules switched off are `None`.
    pub fn settings(&self) -> CharacterSettings {
        let on = |param: &BoolParam| param.value();
        let vintage_comp = &self.vintage_comp;
        let low_end = &self.low_end_focus;
        let bass = &self.bass_control;
        let tape = &self.tape;
        let limiter = &self.vintage_limiter;
        CharacterSettings {
            vintage_eq: on(&self.vintage_eq.enabled).then(|| self.vintage_eq.settings()),
            vintage_comp: on(&vintage_comp.enabled).then(|| VintageCompSettings {
                peak_reduction: vintage_comp.peak_reduction.value(),
                gain_db: vintage_comp.gain.value(),
                limit: vintage_comp.limit.value(),
                mix: vintage_comp.mix.value() / 100.0,
            }),
            impact: on(&self.impact.enabled).then(|| ImpactSettings {
                amounts: self.impact.bands.each_ref().map(|band| band.amount.value() / 100.0),
            }),
            low_end_focus: on(&low_end.enabled).then(|| LowEndFocusSettings {
                cutoff_hz: low_end.cutoff.value(),
                contrast: low_end.contrast.value() / 100.0,
                gain_db: low_end.gain.value(),
            }),
            bass_control: on(&bass.enabled).then(|| BassControlSettings {
                frequency_hz: bass.frequency.value(),
                shelf_db: bass.shelf.value(),
                tighten: bass.tighten.value() / 100.0,
                harmonics: bass.harmonics.value() / 100.0,
                harmonics_source_hz: bass.harmonics_source.value(),
            }),
            tape: on(&tape.enabled).then(|| TapeSettings {
                drive_db: tape.drive.value(),
                speed: match tape.speed.value() {
                    TapeSpeedParam::Ips7_5 => TapeSpeed::Ips7_5,
                    TapeSpeedParam::Ips15 => TapeSpeed::Ips15,
                    TapeSpeedParam::Ips30 => TapeSpeed::Ips30,
                },
                color: tape.color.value() / 100.0,
                mix: tape.mix.value() / 100.0,
            }),
            vintage_limiter: on(&limiter.enabled).then(|| VintageLimiterSettings {
                input_db: limiter.input.value(),
                threshold_db: limiter.threshold.value(),
                timing: match limiter.timing.value() {
                    TimingParam::Fast => VintageTiming::Fast,
                    TimingParam::Medium => VintageTiming::Medium,
                    TimingParam::Slow => VintageTiming::Slow,
                    TimingParam::Auto => VintageTiming::Auto,
                },
                tube: limiter.tube.value() / 100.0,
                output_db: limiter.output.value(),
            }),
        }
    }
}
