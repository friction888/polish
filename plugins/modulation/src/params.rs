use crate::dsp::comb::MAX_FEEDBACK as COMB_MAX_FEEDBACK;
use crate::dsp::phaser::MAX_FEEDBACK as PHASER_MAX_FEEDBACK;
use crate::dsp::{ChorusSettings, FlangerSettings, PhaserSettings, Settings, Stages};
use atomic_float::AtomicF32;
use nice_plug::prelude::*;
use polish_ui::params::percent;
use polish_ui::editor::set;
use polish_ui::history::Snapshots;
use std::sync::{Arc, RwLock};

const DEFAULT_UI_SCALE: f32 = 1.0;
/// Rates, times and frequencies use a skewed knob so the low end gets most of the travel.
const LOG_SKEW: f32 = -2.0;
const MAX_SPREAD_DEGREES: f32 = 180.0;

#[derive(Params)]
pub struct ModulationParams {
    #[id = "ph_on"]
    pub phaser_on: BoolParam,
    #[id = "ph_rate"]
    pub phaser_rate_hz: FloatParam,
    #[id = "ph_centre"]
    pub phaser_centre_hz: FloatParam,
    #[id = "ph_depth"]
    pub phaser_depth_octaves: FloatParam,
    #[id = "ph_fb"]
    pub phaser_feedback: FloatParam,
    #[id = "ph_stages"]
    pub phaser_stages: EnumParam<Stages>,
    #[id = "ph_spread"]
    pub phaser_spread: FloatParam,
    #[id = "ph_mix"]
    pub phaser_mix: FloatParam,

    #[id = "fl_on"]
    pub flanger_on: BoolParam,
    #[id = "fl_rate"]
    pub flanger_rate_hz: FloatParam,
    #[id = "fl_delay"]
    pub flanger_delay_ms: FloatParam,
    #[id = "fl_depth"]
    pub flanger_depth_ms: FloatParam,
    #[id = "fl_fb"]
    pub flanger_feedback: FloatParam,
    #[id = "fl_spread"]
    pub flanger_spread: FloatParam,
    #[id = "fl_mix"]
    pub flanger_mix: FloatParam,

    #[id = "ch_on"]
    pub chorus_on: BoolParam,
    #[id = "ch_rate"]
    pub chorus_rate_hz: FloatParam,
    #[id = "ch_delay"]
    pub chorus_delay_ms: FloatParam,
    #[id = "ch_depth"]
    pub chorus_depth_ms: FloatParam,
    #[id = "ch_spread"]
    pub chorus_spread: FloatParam,
    #[id = "ch_mix"]
    pub chorus_mix: FloatParam,

    #[id = "out"]
    pub output_db: FloatParam,

    /// A/B/C/D slots, saved with the project.
    #[persist = "snapshots"]
    pub snapshots: Arc<RwLock<Snapshots>>,
    /// UI zoom, saved with the project because host scaling is unreliable on Linux.
    #[persist = "ui-scale"]
    pub ui_scale: Arc<AtomicF32>,
}

fn skewed(name: &str, default: f64, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default as f32, FloatRange::Skewed { min, max, factor: FloatRange::skew_factor(LOG_SKEW) })
}

fn rate(name: &str, default: f64, max: f32) -> FloatParam {
    skewed(name, default, 0.05, max).with_unit(" Hz").with_value_to_string(Arc::new(|hz| format!("{hz:.2}")))
}

fn milliseconds(name: &str, default: f64, min: f32, max: f32) -> FloatParam {
    skewed(name, default, min, max).with_unit(" ms").with_value_to_string(Arc::new(|ms| format!("{ms:.2}")))
}


fn spread(name: &str, default: f64) -> FloatParam {
    FloatParam::new(name, default as f32, FloatRange::Linear { min: 0.0, max: MAX_SPREAD_DEGREES }).with_step_size(1.0).with_unit("°")
}

impl Default for ModulationParams {
    fn default() -> Self {
        let phaser = PhaserSettings::default();
        let flanger = FlangerSettings::default();
        let chorus = ChorusSettings::default();
        Self {
            phaser_on: BoolParam::new("Phaser", phaser.enabled),
            phaser_rate_hz: rate("Phaser rate", phaser.rate_hz, 10.0),
            phaser_centre_hz: skewed("Phaser centre", phaser.centre_hz, 100.0, 4_000.0)
                .with_value_to_string(formatters::v2s_f32_hz_then_khz(0))
                .with_string_to_value(formatters::s2v_f32_hz_then_khz()),
            phaser_depth_octaves: FloatParam::new("Phaser depth", phaser.depth_octaves as f32, FloatRange::Linear { min: 0.0, max: 5.0 })
                .with_step_size(0.05)
                .with_unit(" oct"),
            phaser_feedback: percent("Phaser feedback", phaser.feedback, 0.0, PHASER_MAX_FEEDBACK as f32),
            phaser_stages: EnumParam::new("Phaser stages", phaser.stages),
            phaser_spread: spread("Phaser spread", phaser.spread_degrees),
            phaser_mix: percent("Phaser mix", phaser.mix, 0.0, 1.0),

            flanger_on: BoolParam::new("Flanger", flanger.enabled),
            flanger_rate_hz: rate("Flanger rate", flanger.rate_hz, 5.0),
            flanger_delay_ms: milliseconds("Flanger delay", flanger.delay_ms, 0.1, 5.0),
            flanger_depth_ms: milliseconds("Flanger depth", flanger.depth_ms, 0.0, 9.0),
            flanger_feedback: percent("Flanger feedback", flanger.feedback, -COMB_MAX_FEEDBACK as f32, COMB_MAX_FEEDBACK as f32),
            flanger_spread: spread("Flanger spread", flanger.spread_degrees),
            flanger_mix: percent("Flanger mix", flanger.mix, 0.0, 1.0),

            chorus_on: BoolParam::new("Chorus", chorus.enabled),
            chorus_rate_hz: rate("Chorus rate", chorus.rate_hz, 10.0),
            chorus_delay_ms: milliseconds("Chorus delay", chorus.delay_ms, 3.0, 30.0),
            chorus_depth_ms: milliseconds("Chorus depth", chorus.depth_ms, 0.0, 8.0),
            chorus_spread: spread("Chorus spread", chorus.spread_degrees),
            chorus_mix: percent("Chorus mix", chorus.mix, 0.0, 1.0),

            output_db: FloatParam::new("Output", 0.0, FloatRange::Linear { min: -12.0, max: 12.0 }).with_step_size(0.1).with_unit(" dB"),
            snapshots: Arc::default(),
            ui_scale: Arc::new(AtomicF32::new(DEFAULT_UI_SCALE)),
        }
    }
}

impl ModulationParams {
    pub fn settings(&self) -> Settings {
        let float = |param: &FloatParam| param.value() as f64;
        Settings {
            phaser: PhaserSettings {
                enabled: self.phaser_on.value(),
                rate_hz: float(&self.phaser_rate_hz),
                centre_hz: float(&self.phaser_centre_hz),
                depth_octaves: float(&self.phaser_depth_octaves),
                feedback: float(&self.phaser_feedback),
                stages: self.phaser_stages.value(),
                spread_degrees: float(&self.phaser_spread),
                mix: float(&self.phaser_mix),
            },
            flanger: FlangerSettings {
                enabled: self.flanger_on.value(),
                rate_hz: float(&self.flanger_rate_hz),
                delay_ms: float(&self.flanger_delay_ms),
                depth_ms: float(&self.flanger_depth_ms),
                feedback: float(&self.flanger_feedback),
                spread_degrees: float(&self.flanger_spread),
                mix: float(&self.flanger_mix),
            },
            chorus: ChorusSettings {
                enabled: self.chorus_on.value(),
                rate_hz: float(&self.chorus_rate_hz),
                delay_ms: float(&self.chorus_delay_ms),
                depth_ms: float(&self.chorus_depth_ms),
                spread_degrees: float(&self.chorus_spread),
                mix: float(&self.chorus_mix),
            },
            output_db: float(&self.output_db),
        }
    }

    /// Sets every parameter `settings()` reads, as one host gesture each.
    pub fn apply(&self, setter: &ParamSetter, settings: &Settings) {
        let float = |param: &FloatParam, value: f64| set(setter, param, value as f32);
        let (p, f, c) = (&settings.phaser, &settings.flanger, &settings.chorus);
        set(setter, &self.phaser_on, p.enabled);
        float(&self.phaser_rate_hz, p.rate_hz);
        float(&self.phaser_centre_hz, p.centre_hz);
        float(&self.phaser_depth_octaves, p.depth_octaves);
        float(&self.phaser_feedback, p.feedback);
        set(setter, &self.phaser_stages, p.stages);
        float(&self.phaser_spread, p.spread_degrees);
        float(&self.phaser_mix, p.mix);
        set(setter, &self.flanger_on, f.enabled);
        float(&self.flanger_rate_hz, f.rate_hz);
        float(&self.flanger_delay_ms, f.delay_ms);
        float(&self.flanger_depth_ms, f.depth_ms);
        float(&self.flanger_feedback, f.feedback);
        float(&self.flanger_spread, f.spread_degrees);
        float(&self.flanger_mix, f.mix);
        set(setter, &self.chorus_on, c.enabled);
        float(&self.chorus_rate_hz, c.rate_hz);
        float(&self.chorus_delay_ms, c.delay_ms);
        float(&self.chorus_depth_ms, c.depth_ms);
        float(&self.chorus_spread, c.spread_degrees);
        float(&self.chorus_mix, c.mix);
        float(&self.output_db, settings.output_db);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polish_ui::testing::{DirectGui, assert_settings_match};

    #[test]
    fn presets_set_every_parameter() {
        for preset in crate::presets::BUILT_IN {
            let params = ModulationParams::default();
            params.apply(&ParamSetter::new(&DirectGui), &preset.settings);
            assert_settings_match(preset.name, &params.settings(), &preset.settings);
        }
    }

    #[test]
    fn extreme_settings_keep_the_output_finite() {
        use polish_ui::testing::{STRESS_CASES, STRESS_RATES, STRESS_SECONDS, assert_stress_frame, set_stress_case, stress_frame};
        for case in 0..STRESS_CASES {
            let params = ModulationParams::default();
            set_stress_case(&params, case);
            let settings = params.settings();
            for rate in STRESS_RATES {
                let mut engine = crate::dsp::Engine::new(rate);
                for index in 0..(STRESS_SECONDS * rate) as usize {
                    let input = stress_frame(index, rate);
                    let output = engine.process(input, &settings);
                    assert_stress_frame("modulation", case, rate, index, output);
                }
            }
        }
    }
}
