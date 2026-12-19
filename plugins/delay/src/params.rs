use crate::dsp::loop_tone::ToneSettings;
use crate::dsp::time::{Feel, MAX_SECONDS, MIN_SECONDS, Note, TimeSettings};
use crate::dsp::{ECHO_OFF_DB, MAX_FEEDBACK, Mode, Settings};
use atomic_float::AtomicF32;
use nice_plug::prelude::*;
use polish_ui::params::{decibels, percent};
use polish_ui::editor::set;
use polish_ui::history::Snapshots;
use std::sync::{Arc, RwLock};

const DEFAULT_UI_SCALE: f32 = 1.0;
/// Times and frequencies use a skewed knob so the short end gets most of the travel.
const LOG_SKEW: f32 = -2.0;

#[derive(Params)]
pub struct DelayParams {
    #[id = "sync"]
    pub sync: BoolParam,
    #[id = "note"]
    pub note: EnumParam<Note>,
    #[id = "feel"]
    pub feel: EnumParam<Feel>,
    #[id = "time"]
    pub time_ms: FloatParam,
    #[id = "feedback"]
    pub feedback: FloatParam,
    #[id = "pingpong"]
    pub ping_pong: BoolParam,
    #[id = "width"]
    pub width: FloatParam,
    #[id = "low_cut"]
    pub low_cut_hz: FloatParam,
    #[id = "high_cut"]
    pub high_cut_hz: FloatParam,
    #[id = "drive"]
    pub drive: FloatParam,
    #[id = "wobble"]
    pub wobble: FloatParam,
    #[id = "duck"]
    pub duck: FloatParam,
    #[id = "duck_thr"]
    pub duck_threshold_db: FloatParam,
    #[id = "level"]
    pub echo_level_db: FloatParam,
    #[id = "mode"]
    pub mode: EnumParam<Mode>,

    /// A/B/C/D slots, saved with the project.
    #[persist = "snapshots"]
    pub snapshots: Arc<RwLock<Snapshots>>,
    /// UI zoom, saved with the project because host scaling is unreliable on Linux.
    #[persist = "ui-scale"]
    pub ui_scale: Arc<AtomicF32>,
}


fn hertz(name: &str, default: f64, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default as f32, FloatRange::Skewed { min, max, factor: FloatRange::skew_factor(LOG_SKEW) })
        .with_value_to_string(formatters::v2s_f32_hz_then_khz(0))
        .with_string_to_value(formatters::s2v_f32_hz_then_khz())
}


impl Default for DelayParams {
    fn default() -> Self {
        let s = Settings::default();
        Self {
            sync: BoolParam::new("Sync", s.time.sync),
            note: EnumParam::new("Note", s.time.note),
            feel: EnumParam::new("Feel", s.time.feel),
            time_ms: FloatParam::new(
                "Time",
                s.time.free_ms as f32,
                FloatRange::Skewed { min: (MIN_SECONDS * 1e3) as f32, max: (MAX_SECONDS * 1e3) as f32, factor: FloatRange::skew_factor(LOG_SKEW) },
            )
            .with_unit(" ms")
            .with_value_to_string(Arc::new(|ms| if ms < 10.0 { format!("{ms:.1}") } else { format!("{ms:.0}") })),
            feedback: percent("Feedback", s.feedback, 0.0, MAX_FEEDBACK as f32),
            ping_pong: BoolParam::new("Ping-pong", s.ping_pong),
            width: percent("Width", s.width, 0.0, 1.0),
            low_cut_hz: hertz("Low cut", s.tone.low_cut_hz, 20.0, 1_000.0),
            high_cut_hz: hertz("High cut", s.tone.high_cut_hz, 1_500.0, 20_000.0),
            drive: percent("Drive", s.tone.drive, 0.0, 1.0),
            wobble: percent("Wobble", s.wobble, 0.0, 1.0),
            duck: percent("Duck", s.duck, 0.0, 1.0),
            duck_threshold_db: decibels("Duck threshold", s.duck_threshold_db, -60.0, 0.0),
            echo_level_db: decibels("Echo level", s.echo_level_db, ECHO_OFF_DB as f32, 0.0)
                .with_value_to_string(Arc::new(|db| if db <= ECHO_OFF_DB as f32 { "off".to_owned() } else { format!("{db:.1}") })),
            mode: EnumParam::new("Mode", s.mode),
            snapshots: Arc::default(),
            ui_scale: Arc::new(AtomicF32::new(DEFAULT_UI_SCALE)),
        }
    }
}

impl DelayParams {
    pub fn settings(&self) -> Settings {
        let float = |param: &FloatParam| param.value() as f64;
        Settings {
            time: TimeSettings { sync: self.sync.value(), note: self.note.value(), feel: self.feel.value(), free_ms: float(&self.time_ms) },
            feedback: float(&self.feedback),
            ping_pong: self.ping_pong.value(),
            width: float(&self.width),
            tone: ToneSettings { low_cut_hz: float(&self.low_cut_hz), high_cut_hz: float(&self.high_cut_hz), drive: float(&self.drive) },
            wobble: float(&self.wobble),
            duck: float(&self.duck),
            duck_threshold_db: float(&self.duck_threshold_db),
            echo_level_db: float(&self.echo_level_db),
            mode: self.mode.value(),
        }
    }

    /// Sets every parameter `settings()` reads, as one host gesture each.
    pub fn apply(&self, setter: &ParamSetter, s: &Settings) {
        let float = |param: &FloatParam, value: f64| set(setter, param, value as f32);
        set(setter, &self.sync, s.time.sync);
        set(setter, &self.note, s.time.note);
        set(setter, &self.feel, s.time.feel);
        float(&self.time_ms, s.time.free_ms);
        float(&self.feedback, s.feedback);
        set(setter, &self.ping_pong, s.ping_pong);
        float(&self.width, s.width);
        float(&self.low_cut_hz, s.tone.low_cut_hz);
        float(&self.high_cut_hz, s.tone.high_cut_hz);
        float(&self.drive, s.tone.drive);
        float(&self.wobble, s.wobble);
        float(&self.duck, s.duck);
        float(&self.duck_threshold_db, s.duck_threshold_db);
        float(&self.echo_level_db, s.echo_level_db);
        set(setter, &self.mode, s.mode);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polish_ui::testing::{DirectGui, assert_settings_match};

    #[test]
    fn presets_set_every_parameter() {
        for preset in crate::presets::BUILT_IN {
            let params = DelayParams::default();
            params.apply(&ParamSetter::new(&DirectGui), &preset.settings);
            assert_settings_match(preset.name, &params.settings(), &preset.settings);
        }
    }

    #[test]
    fn extreme_settings_keep_the_output_finite() {
        use polish_ui::testing::{STRESS_CASES, STRESS_RATES, STRESS_SECONDS, assert_stress_frame, set_stress_case, stress_frame};
        for case in 0..STRESS_CASES {
            let params = DelayParams::default();
            set_stress_case(&params, case);
            let settings = params.settings();
            for rate in STRESS_RATES {
                let mut engine = crate::dsp::Engine::new(rate);
                engine.configure(&settings, 120.0);
                for index in 0..(STRESS_SECONDS * rate) as usize {
                    let input = stress_frame(index, rate);
                    let output = engine.process(input).0;
                    assert_stress_frame("delay", case, rate, index, output);
                }
            }
        }
    }
}
