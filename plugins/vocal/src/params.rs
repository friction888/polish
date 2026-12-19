use crate::dsp::{self, Key, Note, NoiseMode, Register, SaturationStyle, Scale, Settings, Space, Style};
use atomic_float::AtomicF32;
use nice_plug::prelude::*;
use polish_ui::params::{decibels, percent};
use polish_ui::editor::set;
use polish_ui::history::Snapshots;
use std::sync::{Arc, RwLock};

const DEFAULT_UI_SCALE: f32 = 1.0;
/// Puts the middle of a frequency knob near the geometric middle of its range.
const LOG_SKEW: f32 = -1.0;

/// What the assistant does once it has listened.
#[derive(Enum, PartialEq, Eq, Clone, Copy, Debug)]
pub enum AssistantMode {
    /// Show the changes and wait for APPLY.
    Suggest,
    /// Make the changes as soon as it has listened (one undo step).
    Apply,
}

#[derive(Params)]
pub struct VocalParams {
    #[id = "nr-on"]
    pub noise_on: BoolParam,
    #[id = "nr-amount"]
    pub noise_amount_db: FloatParam,
    #[id = "nr-mode"]
    pub noise_mode: EnumParam<NoiseMode>,

    #[id = "gate-on"]
    pub gate_on: BoolParam,
    #[id = "gate-thr"]
    pub gate_threshold_db: FloatParam,
    #[id = "gate-range"]
    pub gate_range_db: FloatParam,

    #[id = "breath-on"]
    pub breath_on: BoolParam,
    #[id = "breath-amount"]
    pub breath_amount_db: FloatParam,

    #[id = "pitch-on"]
    pub pitch_on: BoolParam,
    #[id = "pitch-key"]
    pub pitch_key: EnumParam<Key>,
    #[id = "pitch-scale"]
    pub pitch_scale: EnumParam<Scale>,
    #[id = "pitch-style"]
    pub pitch_style: EnumParam<Style>,
    #[id = "pitch-speed"]
    pub pitch_speed_ms: FloatParam,

    #[id = "eq-on"]
    pub eq_on: BoolParam,
    #[id = "eq-hp"]
    pub high_pass_hz: FloatParam,
    #[id = "eq-body-f"]
    pub body_hz: FloatParam,
    #[id = "eq-body-g"]
    pub body_db: FloatParam,
    #[id = "eq-pres-f"]
    pub presence_hz: FloatParam,
    #[id = "eq-pres-g"]
    pub presence_db: FloatParam,
    #[id = "eq-air-f"]
    pub air_hz: FloatParam,
    #[id = "eq-air-g"]
    pub air_db: FloatParam,
    #[id = "eq-air-dyn"]
    pub dynamic_air: BoolParam,

    #[id = "comp-on"]
    pub compressor_on: BoolParam,
    #[id = "comp-thr"]
    pub threshold_db: FloatParam,
    #[id = "comp-ratio"]
    pub ratio: FloatParam,
    #[id = "comp-attack"]
    pub attack_ms: FloatParam,
    #[id = "comp-release"]
    pub release_ms: FloatParam,
    #[id = "comp-makeup"]
    pub makeup_db: FloatParam,
    #[id = "comp-macro"]
    pub compress: FloatParam,

    #[id = "deess-on"]
    pub deesser_on: BoolParam,
    #[id = "deess-freq"]
    pub deesser_hz: FloatParam,
    #[id = "deess-range"]
    pub deesser_range_db: FloatParam,

    #[id = "sat-on"]
    pub saturation_on: BoolParam,
    #[id = "sat-style"]
    pub saturation_style: EnumParam<SaturationStyle>,
    #[id = "sat-drive"]
    pub drive: FloatParam,
    #[id = "sat-mix"]
    pub saturation_mix: FloatParam,

    #[id = "dbl-on"]
    pub doubler_on: BoolParam,
    #[id = "dbl-amount"]
    pub doubler_amount: FloatParam,
    #[id = "dbl-width"]
    pub doubler_width: FloatParam,

    #[id = "dly-on"]
    pub delay_on: BoolParam,
    #[id = "dly-note"]
    pub delay_note: EnumParam<Note>,
    #[id = "dly-fb"]
    pub delay_feedback: FloatParam,
    #[id = "dly-level"]
    pub delay_level_db: FloatParam,

    #[id = "rev-on"]
    pub reverb_on: BoolParam,
    #[id = "rev-space"]
    pub reverb_space: EnumParam<Space>,
    #[id = "rev-decay"]
    pub reverb_decay_s: FloatParam,
    #[id = "rev-predelay"]
    pub reverb_pre_delay_ms: FloatParam,
    #[id = "rev-level"]
    pub reverb_level_db: FloatParam,

    #[id = "output"]
    pub output_db: FloatParam,
    #[id = "input"]
    pub input_db: FloatParam,
    #[id = "duck"]
    pub duck: FloatParam,
    #[id = "register"]
    pub register: EnumParam<Register>,
    #[id = "assistant"]
    pub assistant_mode: EnumParam<AssistantMode>,
    /// Near-zero latency for tracking. Presets and the assistant leave it alone.
    #[id = "recording"]
    pub recording: BoolParam,

    /// A/B/C/D slots, saved with the project.
    #[persist = "snapshots"]
    pub snapshots: Arc<RwLock<Snapshots>>,
    /// UI zoom, saved with the project because host scaling is unreliable on Linux.
    #[persist = "ui-scale"]
    pub ui_scale: Arc<AtomicF32>,
    /// Noise profile learned with LEARN (power per FFT bin), saved with the project.
    #[persist = "noise-profile"]
    pub noise_profile: Arc<RwLock<Vec<f64>>>,
}

fn switch(name: &str, on: bool) -> BoolParam {
    BoolParam::new(name, on)
}



fn frequency(name: &str, default: f64, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default as f32, FloatRange::Skewed { min, max, factor: FloatRange::skew_factor(LOG_SKEW) })
        .with_value_to_string(formatters::v2s_f32_hz_then_khz(1))
        .with_string_to_value(formatters::s2v_f32_hz_then_khz())
}

fn time(name: &str, default: f64, min: f32, max: f32, unit: &'static str) -> FloatParam {
    FloatParam::new(name, default as f32, FloatRange::Skewed { min, max, factor: FloatRange::skew_factor(LOG_SKEW) })
        .with_step_size(0.1)
        .with_unit(unit)
}

impl Default for VocalParams {
    fn default() -> Self {
        let d = Settings::default();
        Self {
            noise_on: switch("Noise reduction", d.noise.on),
            noise_amount_db: decibels("Noise amount", d.noise.amount_db, 0.0, 24.0),
            noise_mode: EnumParam::new("Noise profile", d.noise.mode),
            gate_on: switch("Gate", d.gate.on),
            gate_threshold_db: decibels("Gate threshold", d.gate.threshold_db, -90.0, -20.0),
            gate_range_db: decibels("Gate range", d.gate.range_db, 0.0, 40.0),
            breath_on: switch("Breath control", d.breath.on),
            breath_amount_db: decibels("Breath amount", d.breath.amount_db, 0.0, 24.0),
            pitch_on: switch("Pitch correction", d.pitch.on),
            pitch_key: EnumParam::new("Key", d.pitch.key),
            pitch_scale: EnumParam::new("Scale", d.pitch.scale),
            pitch_style: EnumParam::new("Pitch style", d.pitch.style),
            pitch_speed_ms: time("Pitch speed", d.pitch.speed_ms, 0.0, 200.0, " ms").with_step_size(1.0),
            eq_on: switch("EQ", d.eq.on),
            high_pass_hz: frequency("High-pass", d.eq.high_pass_hz, 20.0, 300.0),
            body_hz: frequency("Body frequency", d.eq.body_hz, 100.0, 1_000.0),
            body_db: decibels("Body", d.eq.body_db, -12.0, 12.0),
            presence_hz: frequency("Presence frequency", d.eq.presence_hz, 1_000.0, 8_000.0),
            presence_db: decibels("Presence", d.eq.presence_db, -12.0, 12.0),
            air_hz: frequency("Air frequency", d.eq.air_hz, 5_000.0, 16_000.0),
            air_db: decibels("Air", d.eq.air_db, -12.0, 12.0),
            dynamic_air: switch("Dynamic air", d.eq.dynamic_air),
            compressor_on: switch("Compressor", d.compressor.on),
            threshold_db: decibels("Threshold", d.compressor.threshold_db, -60.0, 0.0),
            ratio: FloatParam::new("Ratio", d.compressor.ratio as f32, FloatRange::Skewed { min: 1.0, max: 10.0, factor: FloatRange::skew_factor(LOG_SKEW) })
                .with_step_size(0.1)
                .with_unit(":1"),
            attack_ms: time("Attack", d.compressor.attack_ms, 0.1, 50.0, " ms"),
            release_ms: time("Release", d.compressor.release_ms, 20.0, 500.0, " ms"),
            makeup_db: decibels("Makeup", d.compressor.makeup_db, 0.0, 24.0),
            compress: percent("Compress", d.compressor.macro_amount, 0.0, 1.0),
            deesser_on: switch("De-esser", d.deesser.on),
            deesser_hz: frequency("De-ess frequency", d.deesser.frequency_hz, 3_000.0, 10_000.0),
            deesser_range_db: decibels("De-ess range", d.deesser.range_db, 0.0, 12.0),
            saturation_on: switch("Saturation", d.saturation.on),
            saturation_style: EnumParam::new("Saturation style", d.saturation.style),
            drive: percent("Drive", d.saturation.drive, 0.0, 1.0),
            saturation_mix: percent("Saturation mix", d.saturation.mix, 0.0, 1.0),
            doubler_on: switch("Doubler", d.doubler.on),
            doubler_amount: percent("Doubler amount", d.doubler.amount, 0.0, 1.0),
            doubler_width: percent("Doubler width", d.doubler.width, 0.0, 1.0),
            delay_on: switch("Delay", d.delay.on),
            delay_note: EnumParam::new("Delay time", d.delay.note),
            delay_feedback: FloatParam::new("Feedback", d.delay.feedback as f32, FloatRange::Linear { min: 0.0, max: dsp::space::MAX_FEEDBACK as f32 })
                .with_unit(" %")
                .with_value_to_string(formatters::v2s_f32_percentage(0))
                .with_string_to_value(formatters::s2v_f32_percentage()),
            delay_level_db: decibels("Delay level", d.delay.level_db, -40.0, 0.0),
            reverb_on: switch("Reverb", d.reverb.on),
            reverb_space: EnumParam::new("Reverb space", d.reverb.space),
            reverb_decay_s: time("Decay", d.reverb.decay_s, 0.2, 8.0, " s").with_step_size(0.01),
            reverb_pre_delay_ms: time("Pre-delay", d.reverb.pre_delay_ms, 0.0, 150.0, " ms").with_step_size(1.0),
            reverb_level_db: decibels("Reverb level", d.reverb.level_db, -40.0, 0.0),
            output_db: decibels("Output", d.output_db, -12.0, 12.0),
            input_db: decibels("Input", d.input_db, -24.0, 24.0),
            duck: percent("Duck", d.duck, 0.0, 1.0),
            register: EnumParam::new("Voice", d.register),
            assistant_mode: EnumParam::new("Assistant", AssistantMode::Suggest),
            recording: switch("Recording", d.recording),
            snapshots: Arc::default(),
            ui_scale: Arc::new(AtomicF32::new(DEFAULT_UI_SCALE)),
            noise_profile: Arc::default(),
        }
    }
}

impl VocalParams {
    pub fn settings(&self) -> Settings {
        let f = |param: &FloatParam| param.value() as f64;
        Settings {
            noise: dsp::NoiseSettings { on: self.noise_on.value(), amount_db: f(&self.noise_amount_db), mode: self.noise_mode.value() },
            gate: dsp::GateSettings { on: self.gate_on.value(), threshold_db: f(&self.gate_threshold_db), range_db: f(&self.gate_range_db) },
            breath: dsp::BreathSettings { on: self.breath_on.value(), amount_db: f(&self.breath_amount_db) },
            pitch: dsp::PitchSettings {
                on: self.pitch_on.value(),
                key: self.pitch_key.value(),
                scale: self.pitch_scale.value(),
                style: self.pitch_style.value(),
                speed_ms: f(&self.pitch_speed_ms),
            },
            eq: dsp::EqSettings {
                on: self.eq_on.value(),
                high_pass_hz: f(&self.high_pass_hz),
                body_hz: f(&self.body_hz),
                body_db: f(&self.body_db),
                presence_hz: f(&self.presence_hz),
                presence_db: f(&self.presence_db),
                air_hz: f(&self.air_hz),
                air_db: f(&self.air_db),
                dynamic_air: self.dynamic_air.value(),
            },
            compressor: dsp::CompressorSettings {
                on: self.compressor_on.value(),
                threshold_db: f(&self.threshold_db),
                ratio: f(&self.ratio),
                attack_ms: f(&self.attack_ms),
                release_ms: f(&self.release_ms),
                makeup_db: f(&self.makeup_db),
                macro_amount: f(&self.compress),
            },
            deesser: dsp::DeEsserSettings { on: self.deesser_on.value(), frequency_hz: f(&self.deesser_hz), range_db: f(&self.deesser_range_db) },
            saturation: dsp::SaturationSettings {
                on: self.saturation_on.value(),
                style: self.saturation_style.value(),
                drive: f(&self.drive),
                mix: f(&self.saturation_mix),
            },
            doubler: dsp::DoublerSettings { on: self.doubler_on.value(), amount: f(&self.doubler_amount), width: f(&self.doubler_width) },
            delay: dsp::DelaySettings {
                on: self.delay_on.value(),
                note: self.delay_note.value(),
                feedback: f(&self.delay_feedback),
                level_db: f(&self.delay_level_db),
            },
            reverb: dsp::ReverbSettings {
                on: self.reverb_on.value(),
                space: self.reverb_space.value(),
                decay_s: f(&self.reverb_decay_s),
                pre_delay_ms: f(&self.reverb_pre_delay_ms),
                level_db: f(&self.reverb_level_db),
            },
            output_db: f(&self.output_db),
            input_db: f(&self.input_db),
            duck: f(&self.duck),
            register: self.register.value(),
            recording: self.recording.value(),
        }
    }

    /// Sets every parameter to `s`, each as one host gesture (presets and the assistant). Recording,
    /// the input gain and the key are left as they are: a preset must not change the latency while
    /// someone is singing, and the input gain and key belong to the recording, not to a sound.
    pub fn apply(&self, setter: &ParamSetter, s: &Settings) {
        let float = |param: &FloatParam, value: f64| set(setter, param, value as f32);
        let on = |param: &BoolParam, value: bool| set(setter, param, value);
        on(&self.noise_on, s.noise.on);
        float(&self.noise_amount_db, s.noise.amount_db);
        set(setter, &self.noise_mode, s.noise.mode);
        on(&self.gate_on, s.gate.on);
        float(&self.gate_threshold_db, s.gate.threshold_db);
        float(&self.gate_range_db, s.gate.range_db);
        on(&self.breath_on, s.breath.on);
        float(&self.breath_amount_db, s.breath.amount_db);
        on(&self.pitch_on, s.pitch.on);
        set(setter, &self.pitch_style, s.pitch.style);
        float(&self.pitch_speed_ms, s.pitch.speed_ms);
        on(&self.eq_on, s.eq.on);
        float(&self.high_pass_hz, s.eq.high_pass_hz);
        float(&self.body_hz, s.eq.body_hz);
        float(&self.body_db, s.eq.body_db);
        float(&self.presence_hz, s.eq.presence_hz);
        float(&self.presence_db, s.eq.presence_db);
        float(&self.air_hz, s.eq.air_hz);
        float(&self.air_db, s.eq.air_db);
        on(&self.dynamic_air, s.eq.dynamic_air);
        on(&self.compressor_on, s.compressor.on);
        float(&self.threshold_db, s.compressor.threshold_db);
        float(&self.ratio, s.compressor.ratio);
        float(&self.attack_ms, s.compressor.attack_ms);
        float(&self.release_ms, s.compressor.release_ms);
        float(&self.makeup_db, s.compressor.makeup_db);
        float(&self.compress, s.compressor.macro_amount);
        on(&self.deesser_on, s.deesser.on);
        float(&self.deesser_hz, s.deesser.frequency_hz);
        float(&self.deesser_range_db, s.deesser.range_db);
        on(&self.saturation_on, s.saturation.on);
        set(setter, &self.saturation_style, s.saturation.style);
        float(&self.drive, s.saturation.drive);
        float(&self.saturation_mix, s.saturation.mix);
        on(&self.doubler_on, s.doubler.on);
        float(&self.doubler_amount, s.doubler.amount);
        float(&self.doubler_width, s.doubler.width);
        on(&self.delay_on, s.delay.on);
        set(setter, &self.delay_note, s.delay.note);
        float(&self.delay_feedback, s.delay.feedback);
        float(&self.delay_level_db, s.delay.level_db);
        on(&self.reverb_on, s.reverb.on);
        set(setter, &self.reverb_space, s.reverb.space);
        float(&self.reverb_decay_s, s.reverb.decay_s);
        float(&self.reverb_pre_delay_ms, s.reverb.pre_delay_ms);
        float(&self.reverb_level_db, s.reverb.level_db);
        float(&self.output_db, s.output_db);
        float(&self.duck, s.duck);
        set(setter, &self.register, s.register);
    }

    /// The assistant's changes: everything `apply` sets, plus the key and scale it heard.
    pub fn apply_suggestion(&self, setter: &ParamSetter, s: &Settings) {
        self.apply(setter, s);
        set(setter, &self.pitch_key, s.pitch.key);
        set(setter, &self.pitch_scale, s.pitch.scale);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polish_ui::testing::{DirectGui, assert_settings_match};

    #[test]
    fn presets_set_every_parameter() {
        for preset in crate::presets::built_in() {
            let params = VocalParams::default();
            params.apply(&ParamSetter::new(&DirectGui), &preset.settings);
            assert_settings_match(preset.name, &params.settings(), &preset.settings);
        }
    }

    #[test]
    fn extreme_settings_keep_the_output_finite() {
        use polish_ui::testing::{STRESS_CASES, STRESS_RATES, STRESS_SECONDS, assert_stress_frame, set_stress_case, stress_frame};
        for case in 0..STRESS_CASES {
            let params = VocalParams::default();
            set_stress_case(&params, case);
            let settings = params.settings();
            for rate in STRESS_RATES {
                let mut engine = crate::dsp::Chain::new(rate);
                engine.configure(&settings, 120.0);
                for index in 0..(STRESS_SECONDS * rate) as usize {
                    let input = stress_frame(index, rate);
                    let output = engine.process_frame(input, &settings);
                    assert_stress_frame("vocal", case, rate, index, output);
                }
            }
        }
    }
}
