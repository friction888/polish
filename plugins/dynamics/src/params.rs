use crate::assistant::Source;
use crate::dsp::gate::{KEY_HIGH_PASS_OFF_HZ, KEY_LOW_PASS_OFF_HZ};
use crate::dsp::shaper::MAX_AMOUNT_DB;
use crate::dsp::{CompressorSettings, GateSettings, Settings, ShaperSettings, Style};
use atomic_float::AtomicF32;
use nice_plug::prelude::*;
use polish_ui::params::decibels;
use polish_ui::editor::set;
use polish_ui::history::Snapshots;
use std::sync::{Arc, RwLock};

const DEFAULT_UI_SCALE: f32 = 1.0;
/// Times and frequencies use a skewed knob so the short end gets most of the travel.
const LOG_SKEW: f32 = -2.0;

/// Where a detector listens.
#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Internal,
    Sidechain,
}

#[derive(Params)]
pub struct DynamicsParams {
    #[id = "gate_on"]
    pub gate_on: BoolParam,
    #[id = "gate_thr"]
    pub gate_threshold_db: FloatParam,
    #[id = "gate_range"]
    pub gate_range_db: FloatParam,
    #[id = "gate_att"]
    pub gate_attack_ms: FloatParam,
    #[id = "gate_hold"]
    pub gate_hold_ms: FloatParam,
    #[id = "gate_rel"]
    pub gate_release_ms: FloatParam,
    #[id = "gate_hp"]
    pub gate_key_high_pass_hz: FloatParam,
    #[id = "gate_lp"]
    pub gate_key_low_pass_hz: FloatParam,
    #[id = "gate_key"]
    pub gate_key: EnumParam<Key>,

    #[id = "tr_on"]
    pub shaper_on: BoolParam,
    #[id = "tr_att"]
    pub shaper_attack_db: FloatParam,
    #[id = "tr_sus"]
    pub shaper_sustain_db: FloatParam,
    #[id = "tr_out"]
    pub shaper_output_db: FloatParam,

    #[id = "comp_on"]
    pub compressor_on: BoolParam,
    #[id = "style"]
    pub style: EnumParam<Style>,
    #[id = "thr"]
    pub threshold_db: FloatParam,
    #[id = "ratio"]
    pub ratio: FloatParam,
    #[id = "att"]
    pub attack_ms: FloatParam,
    #[id = "rel"]
    pub release_ms: FloatParam,
    #[id = "makeup"]
    pub makeup_db: FloatParam,
    #[id = "auto_mk"]
    pub auto_makeup: BoolParam,
    #[id = "mix"]
    pub mix: FloatParam,
    #[id = "comp_key"]
    pub compressor_key: EnumParam<Key>,
    #[id = "sc_hp"]
    pub sidechain_high_pass_hz: FloatParam,

    #[id = "out"]
    pub output_db: FloatParam,
    /// What the assistant aims the compressor at.
    #[id = "source"]
    pub source: EnumParam<Source>,

    /// A/B/C/D slots, saved with the project.
    #[persist = "snapshots"]
    pub snapshots: Arc<RwLock<Snapshots>>,
    /// UI zoom, saved with the project because host scaling is unreliable on Linux.
    #[persist = "ui-scale"]
    pub ui_scale: Arc<AtomicF32>,
}


fn milliseconds(name: &str, default: f64, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default as f32, FloatRange::Skewed { min, max, factor: FloatRange::skew_factor(LOG_SKEW) })
        .with_unit(" ms")
        .with_value_to_string(Arc::new(|ms| if ms < 10.0 { format!("{ms:.2}") } else { format!("{ms:.0}") }))
}

fn hertz(name: &str, default: f64, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default as f32, FloatRange::Skewed { min, max, factor: FloatRange::skew_factor(LOG_SKEW) })
        .with_value_to_string(formatters::v2s_f32_hz_then_khz(0))
        .with_string_to_value(formatters::s2v_f32_hz_then_khz())
}

impl Default for DynamicsParams {
    fn default() -> Self {
        let gate = GateSettings::default();
        let shaper = ShaperSettings::default();
        let comp = CompressorSettings::default();
        Self {
            gate_on: BoolParam::new("Gate", gate.enabled),
            gate_threshold_db: decibels("Gate threshold", gate.threshold_db, -90.0, 0.0),
            gate_range_db: decibels("Gate range", gate.range_db, 0.0, 80.0),
            gate_attack_ms: milliseconds("Gate attack", gate.attack_ms, 0.05, 50.0),
            gate_hold_ms: milliseconds("Gate hold", gate.hold_ms, 0.0, 500.0),
            gate_release_ms: milliseconds("Gate release", gate.release_ms, 5.0, 2_000.0),
            gate_key_high_pass_hz: hertz("Key high-pass", gate.key_high_pass_hz, KEY_HIGH_PASS_OFF_HZ as f32, 2_000.0),
            gate_key_low_pass_hz: hertz("Key low-pass", gate.key_low_pass_hz, 1_000.0, KEY_LOW_PASS_OFF_HZ as f32),
            gate_key: EnumParam::new("Gate key", Key::Internal),

            shaper_on: BoolParam::new("Transient", shaper.enabled),
            shaper_attack_db: decibels("Attack", shaper.attack_db, -MAX_AMOUNT_DB as f32, MAX_AMOUNT_DB as f32),
            shaper_sustain_db: decibels("Sustain", shaper.sustain_db, -MAX_AMOUNT_DB as f32, MAX_AMOUNT_DB as f32),
            shaper_output_db: decibels("Transient output", shaper.output_db, -12.0, 12.0),

            compressor_on: BoolParam::new("Compressor", comp.enabled),
            style: EnumParam::new("Style", comp.style),
            threshold_db: decibels("Threshold", comp.threshold_db, -60.0, 0.0),
            ratio: FloatParam::new("Ratio", comp.ratio as f32, FloatRange::Skewed { min: 1.0, max: 20.0, factor: FloatRange::skew_factor(LOG_SKEW) })
                .with_step_size(0.1)
                .with_value_to_string(Arc::new(|ratio| format!("{ratio:.1}:1"))),
            attack_ms: milliseconds("Comp attack", comp.attack_ms, 0.02, 200.0),
            release_ms: milliseconds("Comp release", comp.release_ms, 20.0, 3_000.0),
            makeup_db: decibels("Makeup", comp.makeup_db, -12.0, 24.0),
            auto_makeup: BoolParam::new("Auto makeup", comp.auto_makeup),
            mix: FloatParam::new("Mix", comp.mix as f32, FloatRange::Linear { min: 0.0, max: 1.0 })
                .with_unit(" %")
                .with_value_to_string(formatters::v2s_f32_percentage(0))
                .with_string_to_value(formatters::s2v_f32_percentage()),
            compressor_key: EnumParam::new("Comp key", Key::Internal),
            sidechain_high_pass_hz: hertz("SC high-pass", comp.sidechain_hz, 20.0, 500.0),

            output_db: decibels("Output", 0.0, -24.0, 24.0),
            source: EnumParam::new("Source", Source::Drums),
            snapshots: Arc::default(),
            ui_scale: Arc::new(AtomicF32::new(DEFAULT_UI_SCALE)),
        }
    }
}

impl DynamicsParams {
    pub fn settings(&self) -> Settings {
        let float = |param: &FloatParam| param.value() as f64;
        Settings {
            gate: GateSettings {
                enabled: self.gate_on.value(),
                threshold_db: float(&self.gate_threshold_db),
                range_db: float(&self.gate_range_db),
                attack_ms: float(&self.gate_attack_ms),
                hold_ms: float(&self.gate_hold_ms),
                release_ms: float(&self.gate_release_ms),
                key_high_pass_hz: float(&self.gate_key_high_pass_hz),
                key_low_pass_hz: float(&self.gate_key_low_pass_hz),
                external: self.gate_key.value() == Key::Sidechain,
            },
            shaper: ShaperSettings {
                enabled: self.shaper_on.value(),
                attack_db: float(&self.shaper_attack_db),
                sustain_db: float(&self.shaper_sustain_db),
                output_db: float(&self.shaper_output_db),
            },
            compressor: CompressorSettings {
                enabled: self.compressor_on.value(),
                style: self.style.value(),
                threshold_db: float(&self.threshold_db),
                ratio: float(&self.ratio),
                attack_ms: float(&self.attack_ms),
                release_ms: float(&self.release_ms),
                makeup_db: float(&self.makeup_db),
                auto_makeup: self.auto_makeup.value(),
                mix: float(&self.mix),
                external: self.compressor_key.value() == Key::Sidechain,
                sidechain_hz: float(&self.sidechain_high_pass_hz),
            },
            output_db: float(&self.output_db),
        }
    }

    /// Sets every parameter `settings()` reads, as one host gesture each.
    pub fn apply(&self, setter: &ParamSetter, s: &Settings) {
        let float = |param: &FloatParam, value: f64| set(setter, param, value as f32);
        let key = |external: bool| if external { Key::Sidechain } else { Key::Internal };
        set(setter, &self.gate_on, s.gate.enabled);
        float(&self.gate_threshold_db, s.gate.threshold_db);
        float(&self.gate_range_db, s.gate.range_db);
        float(&self.gate_attack_ms, s.gate.attack_ms);
        float(&self.gate_hold_ms, s.gate.hold_ms);
        float(&self.gate_release_ms, s.gate.release_ms);
        float(&self.gate_key_high_pass_hz, s.gate.key_high_pass_hz);
        float(&self.gate_key_low_pass_hz, s.gate.key_low_pass_hz);
        set(setter, &self.gate_key, key(s.gate.external));
        set(setter, &self.shaper_on, s.shaper.enabled);
        float(&self.shaper_attack_db, s.shaper.attack_db);
        float(&self.shaper_sustain_db, s.shaper.sustain_db);
        float(&self.shaper_output_db, s.shaper.output_db);
        let c = &s.compressor;
        set(setter, &self.compressor_on, c.enabled);
        set(setter, &self.style, c.style);
        float(&self.threshold_db, c.threshold_db);
        float(&self.ratio, c.ratio);
        float(&self.attack_ms, c.attack_ms);
        float(&self.release_ms, c.release_ms);
        float(&self.makeup_db, c.makeup_db);
        set(setter, &self.auto_makeup, c.auto_makeup);
        float(&self.mix, c.mix);
        set(setter, &self.compressor_key, key(c.external));
        float(&self.sidechain_high_pass_hz, c.sidechain_hz);
        float(&self.output_db, s.output_db);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polish_ui::testing::{DirectGui, assert_settings_match};

    #[test]
    fn presets_set_every_parameter() {
        for preset in crate::presets::BUILT_IN {
            let params = DynamicsParams::default();
            params.apply(&ParamSetter::new(&DirectGui), &preset.settings);
            assert_settings_match(preset.name, &params.settings(), &preset.settings);
        }
    }

    #[test]
    fn extreme_settings_keep_the_output_finite() {
        use polish_ui::testing::{STRESS_CASES, STRESS_RATES, STRESS_SECONDS, assert_stress_frame, set_stress_case, stress_frame};
        for case in 0..STRESS_CASES {
            let params = DynamicsParams::default();
            set_stress_case(&params, case);
            let settings = params.settings();
            for rate in STRESS_RATES {
                let mut engine = crate::dsp::Engine::new(rate);
                for index in 0..(STRESS_SECONDS * rate) as usize {
                    let input = stress_frame(index, rate);
                    let output = engine.process(input, Some(input), &settings).0;
                    assert_stress_frame("dynamics", case, rate, index, output);
                }
            }
        }
    }
}
