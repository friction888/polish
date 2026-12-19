use nice_plug::prelude::*;
use polish_dsp::compressor::CompressorSettings;
use polish_dsp::crossover::{self, DEFAULT_CROSSOVERS_HZ};
use polish_dsp::dynamic_eq::{self, DynamicBandSettings};

pub const DYNAMICS_BAND_NAMES: [&str; crossover::BAND_COUNT] = ["Low", "Low-Mid", "High-Mid", "High"];
/// Dynamic EQ starts on the usual problem areas: boom, mud, harshness, sibilance.
const DYNAMIC_EQ_DEFAULT_HZ: [f32; dynamic_eq::BAND_COUNT] = [100.0, 300.0, 3_000.0, 7_000.0];
const MAKEUP_SMOOTHING_MS: f32 = 30.0;

fn frequency_param(name: String, default_hz: f32) -> FloatParam {
    FloatParam::new(
        name,
        default_hz,
        FloatRange::Skewed {
            min: 20.0,
            max: 20_000.0,
            factor: FloatRange::skew_factor(-2.0),
        },
    )
    .with_value_to_string(formatters::v2s_f32_hz_then_khz(1))
    .with_string_to_value(formatters::s2v_f32_hz_then_khz())
}

fn threshold_param(name: String) -> FloatParam {
    FloatParam::new(name, 0.0, FloatRange::Linear { min: -60.0, max: 0.0 })
        .with_step_size(0.1)
        .with_unit(" dB")
}

fn ratio_param(name: String, default: f32) -> FloatParam {
    FloatParam::new(
        name,
        default,
        FloatRange::Skewed {
            min: 1.0,
            max: 20.0,
            factor: FloatRange::skew_factor(-1.5),
        },
    )
    .with_step_size(0.1)
    .with_unit(":1")
}

fn time_param(name: String, default_ms: f32, min_ms: f32, max_ms: f32) -> FloatParam {
    FloatParam::new(
        name,
        default_ms,
        FloatRange::Skewed {
            min: min_ms,
            max: max_ms,
            factor: FloatRange::skew_factor(-2.0),
        },
    )
    .with_step_size(0.1)
    .with_unit(" ms")
}

#[derive(Params)]
pub struct CompressorBandParams {
    #[id = "mb_thresh"]
    pub threshold: FloatParam,
    #[id = "mb_ratio"]
    pub ratio: FloatParam,
    #[id = "mb_attack"]
    pub attack: FloatParam,
    #[id = "mb_release"]
    pub release: FloatParam,
    #[id = "mb_makeup"]
    pub makeup: FloatParam,
}

impl CompressorBandParams {
    fn new(index: usize) -> Self {
        let name = DYNAMICS_BAND_NAMES[index];
        Self {
            threshold: threshold_param(format!("Dynamics {name} Threshold")),
            ratio: ratio_param(format!("Dynamics {name} Ratio"), 2.0),
            attack: time_param(format!("Dynamics {name} Attack"), 10.0, 0.1, 300.0),
            release: time_param(format!("Dynamics {name} Release"), 150.0, 5.0, 3_000.0),
            makeup: FloatParam::new(
                format!("Dynamics {name} Makeup"),
                0.0,
                FloatRange::Linear { min: -12.0, max: 12.0 },
            )
            .with_smoother(SmoothingStyle::Linear(MAKEUP_SMOOTHING_MS))
            .with_step_size(0.1)
            .with_unit(" dB"),
        }
    }

    /// This block's settings; only the makeup moves within a block (see [`Self::next_makeup_db`]).
    pub fn block_settings(&self) -> CompressorSettings {
        CompressorSettings {
            threshold_db: self.threshold.value(),
            ratio: self.ratio.value(),
            attack_ms: self.attack.value(),
            release_ms: self.release.value(),
            makeup_db: self.makeup.value(),
        }
    }

    /// Advances the makeup smoother by one sample; call once per sample on the audio thread.
    pub fn next_makeup_db(&self) -> f32 {
        self.makeup.smoothed.next()
    }
}

#[derive(Params)]
pub struct DynamicsParams {
    #[id = "dyn_on"]
    pub enabled: BoolParam,
    #[id = "dyn_x1"]
    pub low_crossover: FloatParam,
    #[id = "dyn_x2"]
    pub mid_crossover: FloatParam,
    #[id = "dyn_x3"]
    pub high_crossover: FloatParam,
    #[nested(array, group = "Dynamics Band")]
    pub bands: [CompressorBandParams; crossover::BAND_COUNT],
}

impl Default for DynamicsParams {
    fn default() -> Self {
        let [low, mid, high] = DEFAULT_CROSSOVERS_HZ;
        Self {
            enabled: BoolParam::new("Dynamics On", false),
            low_crossover: frequency_param("Dynamics Low Crossover".into(), low),
            mid_crossover: frequency_param("Dynamics Mid Crossover".into(), mid),
            high_crossover: frequency_param("Dynamics High Crossover".into(), high),
            bands: std::array::from_fn(CompressorBandParams::new),
        }
    }
}

impl DynamicsParams {
    /// Crossovers in ascending order, whatever order the user dragged them into.
    pub fn crossovers_hz(&self) -> [f32; crossover::CROSSOVER_COUNT] {
        let mut crossovers = [
            self.low_crossover.value(),
            self.mid_crossover.value(),
            self.high_crossover.value(),
        ];
        crossovers.sort_by(f32::total_cmp);
        crossovers
    }
}

#[derive(Params)]
pub struct DynamicEqBandParams {
    #[id = "deq_on"]
    pub enabled: BoolParam,
    #[id = "deq_freq"]
    pub frequency: FloatParam,
    #[id = "deq_q"]
    pub q: FloatParam,
    #[id = "deq_thresh"]
    pub threshold: FloatParam,
    #[id = "deq_ratio"]
    pub ratio: FloatParam,
    #[id = "deq_range"]
    pub range: FloatParam,
    #[id = "deq_attack"]
    pub attack: FloatParam,
    #[id = "deq_release"]
    pub release: FloatParam,
}

impl DynamicEqBandParams {
    fn new(index: usize) -> Self {
        let number = index + 1;
        Self {
            enabled: BoolParam::new(format!("Dynamic EQ {number} On"), false),
            frequency: frequency_param(format!("Dynamic EQ {number} Frequency"), DYNAMIC_EQ_DEFAULT_HZ[index]),
            q: FloatParam::new(
                format!("Dynamic EQ {number} Q"),
                1.5,
                FloatRange::Skewed {
                    min: 0.3,
                    max: 10.0,
                    factor: FloatRange::skew_factor(-1.0),
                },
            )
            .with_step_size(0.01),
            threshold: threshold_param(format!("Dynamic EQ {number} Threshold")),
            ratio: ratio_param(format!("Dynamic EQ {number} Ratio"), 2.0),
            range: FloatParam::new(
                format!("Dynamic EQ {number} Range"),
                6.0,
                FloatRange::Linear { min: 0.0, max: 12.0 },
            )
            .with_step_size(0.1)
            .with_unit(" dB"),
            attack: time_param(format!("Dynamic EQ {number} Attack"), 5.0, 0.1, 300.0),
            release: time_param(format!("Dynamic EQ {number} Release"), 100.0, 5.0, 3_000.0),
        }
    }

    pub fn settings(&self) -> DynamicBandSettings {
        DynamicBandSettings {
            enabled: self.enabled.value(),
            frequency_hz: self.frequency.value(),
            q: self.q.value(),
            threshold_db: self.threshold.value(),
            ratio: self.ratio.value(),
            attack_ms: self.attack.value(),
            release_ms: self.release.value(),
            range_db: self.range.value(),
        }
    }
}

pub fn default_dynamic_eq_bands() -> [DynamicEqBandParams; dynamic_eq::BAND_COUNT] {
    std::array::from_fn(DynamicEqBandParams::new)
}
