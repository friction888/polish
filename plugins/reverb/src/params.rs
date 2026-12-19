use crate::dsp::{DECAY_MAX_S, DECAY_MIN_S, PRE_DELAY_MAX_MS, Settings, Space};
use atomic_float::AtomicF32;
use nice_plug::prelude::*;
use polish_ui::params::percent;
use polish_ui::editor::set;
use polish_ui::history::Snapshots;
use std::sync::{Arc, RwLock};

const DEFAULT_UI_SCALE: f32 = 1.0;
const LOW_CUT_MIN_HZ: f32 = 20.0;
const LOW_CUT_MAX_HZ: f32 = 1_000.0;
const HIGH_CUT_MIN_HZ: f32 = 1_000.0;
const HIGH_CUT_MAX_HZ: f32 = 20_000.0;
/// Puts the middle of a knob near the geometric middle of its range.
const LOG_SKEW: f32 = -1.0;
/// Puts Pre-delay's middle near 60 ms, where the useful values sit.
const PRE_DELAY_SKEW: f32 = -0.7;

#[derive(Params)]
pub struct ReverbParams {
    #[id = "space"]
    pub space: EnumParam<Space>,
    #[id = "predelay"]
    pub pre_delay_ms: FloatParam,
    #[id = "decay"]
    pub decay_s: FloatParam,
    #[id = "damping"]
    pub damping: FloatParam,
    #[id = "size"]
    pub size: FloatParam,
    #[id = "lowcut"]
    pub low_cut_hz: FloatParam,
    #[id = "highcut"]
    pub high_cut_hz: FloatParam,
    #[id = "width"]
    pub width: FloatParam,
    #[id = "mix"]
    pub mix: FloatParam,

    /// A/B/C/D slots, saved with the project.
    #[persist = "snapshots"]
    pub snapshots: Arc<RwLock<Snapshots>>,
    /// UI zoom, saved with the project because host scaling is unreliable on Linux.
    #[persist = "ui-scale"]
    pub ui_scale: Arc<AtomicF32>,
}


fn frequency(name: &str, default: f64, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default as f32, FloatRange::Skewed { min, max, factor: FloatRange::skew_factor(LOG_SKEW) })
        .with_value_to_string(formatters::v2s_f32_hz_then_khz(1))
        .with_string_to_value(formatters::s2v_f32_hz_then_khz())
}

impl Default for ReverbParams {
    fn default() -> Self {
        let defaults = Settings::default();
        Self {
            space: EnumParam::new("Space", defaults.space),
            pre_delay_ms: FloatParam::new(
                "Pre-delay",
                defaults.pre_delay_ms as f32,
                FloatRange::Skewed { min: 0.0, max: PRE_DELAY_MAX_MS as f32, factor: FloatRange::skew_factor(PRE_DELAY_SKEW) },
            )
            .with_step_size(1.0)
            .with_unit(" ms"),
            decay_s: FloatParam::new(
                "Decay",
                defaults.decay_s as f32,
                FloatRange::Skewed { min: DECAY_MIN_S as f32, max: DECAY_MAX_S as f32, factor: FloatRange::skew_factor(LOG_SKEW) },
            )
            .with_step_size(0.01)
            .with_unit(" s"),
            damping: percent("Damping", defaults.damping, 0.0, 1.0),
            size: percent("Size", defaults.size, 0.0, 1.0),
            low_cut_hz: frequency("Low cut", defaults.low_cut_hz, LOW_CUT_MIN_HZ, LOW_CUT_MAX_HZ),
            high_cut_hz: frequency("High cut", defaults.high_cut_hz, HIGH_CUT_MIN_HZ, HIGH_CUT_MAX_HZ),
            width: percent("Width", defaults.width, 0.0, 1.0),
            mix: percent("Mix", defaults.mix, 0.0, 1.0),
            snapshots: Arc::default(),
            ui_scale: Arc::new(AtomicF32::new(DEFAULT_UI_SCALE)),
        }
    }
}

impl ReverbParams {
    pub fn settings(&self) -> Settings {
        Settings {
            space: self.space.value(),
            pre_delay_ms: self.pre_delay_ms.value() as f64,
            decay_s: self.decay_s.value() as f64,
            damping: self.damping.value() as f64,
            size: self.size.value() as f64,
            low_cut_hz: self.low_cut_hz.value() as f64,
            high_cut_hz: self.high_cut_hz.value() as f64,
            width: self.width.value() as f64,
            mix: self.mix.value() as f64,
        }
    }

    /// Sets every parameter `settings()` reads, as one host gesture each.
    pub fn apply(&self, setter: &ParamSetter, settings: &Settings) {
        set(setter, &self.space, settings.space);
        let float = |param: &FloatParam, value: f64| set(setter, param, value as f32);
        float(&self.pre_delay_ms, settings.pre_delay_ms);
        float(&self.decay_s, settings.decay_s);
        float(&self.damping, settings.damping);
        float(&self.size, settings.size);
        float(&self.low_cut_hz, settings.low_cut_hz);
        float(&self.high_cut_hz, settings.high_cut_hz);
        float(&self.width, settings.width);
        float(&self.mix, settings.mix);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::BUILT_IN;
    use polish_ui::testing::{DirectGui, assert_settings_match};

    #[test]
    fn presets_set_every_parameter() {
        for preset in BUILT_IN {
            let params = ReverbParams::default();
            params.apply(&ParamSetter::new(&DirectGui), &preset.settings);
            assert_settings_match(preset.name, &params.settings(), &preset.settings);
        }
    }

    #[test]
    fn extreme_settings_keep_the_output_finite() {
        use polish_ui::testing::{STRESS_CASES, STRESS_RATES, STRESS_SECONDS, assert_stress_frame, set_stress_case, stress_frame};
        for case in 0..STRESS_CASES {
            let params = ReverbParams::default();
            set_stress_case(&params, case);
            let settings = params.settings();
            for rate in STRESS_RATES {
                let mut engine = crate::dsp::Engine::new(rate);
                for index in 0..(STRESS_SECONDS * rate) as usize {
                    let input = stress_frame(index, rate);
                    let output = {
                        let (mut left, mut right) = ([input[0] as f32], [input[1] as f32]);
                        engine.process(&mut left, &mut right, &settings);
                        [left[0] as f64, right[0] as f64]
                    };
                    assert_stress_frame("reverb", case, rate, index, output);
                }
            }
        }
    }
}
