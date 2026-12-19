use crate::dsp::amps::{AmpModel, AmpSettings};
use crate::dsp::cabinet::Cabinet;
use crate::dsp::echo::{EchoSettings, MAX_FEEDBACK, MAX_SECONDS};
use crate::dsp::pedals::{AutoWahSettings, CompressorSettings, DriveModel, DriveSettings, EQ_RANGE_DB, EqSettings, Sweep, WahSettings};
use crate::dsp::spring::SpringSettings;
use crate::dsp::{BLOCKS, Block, ReverbSettings, Settings, order_from_positions};
use atomic_float::AtomicF32;
use nice_plug::prelude::*;
use polish_dsp::gate::GateSettings;
use polish_dsp::modulation::comb::{ChorusSettings, FlangerSettings};
use polish_dsp::modulation::phaser::PhaserSettings;
use polish_dsp::reverb::Space;
use polish_ui::editor::set;
use polish_ui::history::Snapshots;
use polish_ui::params::{decibels, percent};
use std::sync::{Arc, RwLock};

const DEFAULT_UI_SCALE: f32 = 1.0;
/// Rates and times use a skewed knob so the low end gets most of the travel.
const LOG_SKEW: f32 = -2.0;

/// Every setting of the board. Block order is sixteen position parameters (not automatable), so presets,
/// undo and the A/B/C/D slots carry the order like any other setting.
#[derive(Params)]
pub struct RigParams {
    #[id = "in"]
    pub input_db: FloatParam,
    #[id = "out"]
    pub output_db: FloatParam,
    #[nested(array, group = "Position")]
    pub positions: [Position; BLOCKS],

    #[id = "wah_on"]
    pub wah_on: BoolParam,
    #[id = "wah_pos"]
    pub wah_position: FloatParam,

    #[id = "aw_on"]
    pub auto_wah_on: BoolParam,
    #[id = "aw_sweep"]
    pub auto_wah_sweep: EnumParam<Sweep>,
    #[id = "aw_sens"]
    pub auto_wah_sensitivity_db: FloatParam,
    #[id = "aw_rel"]
    pub auto_wah_release_ms: FloatParam,
    #[id = "aw_rate"]
    pub auto_wah_rate_hz: FloatParam,

    #[id = "cmp_on"]
    pub compressor_on: BoolParam,
    #[id = "cmp_sus"]
    pub compressor_sustain: FloatParam,
    #[id = "cmp_rel"]
    pub compressor_release_ms: FloatParam,
    #[id = "cmp_lvl"]
    pub compressor_level_db: FloatParam,

    #[id = "od_on"]
    pub overdrive_on: BoolParam,
    #[id = "od_drive"]
    pub overdrive_drive: FloatParam,
    #[id = "od_tone"]
    pub overdrive_tone: FloatParam,
    #[id = "od_lvl"]
    pub overdrive_level_db: FloatParam,

    #[id = "dr_on"]
    pub drive_on: BoolParam,
    #[id = "dr_model"]
    pub drive_model: EnumParam<DriveModel>,
    #[id = "dr_drive"]
    pub drive_drive: FloatParam,
    #[id = "dr_tone"]
    pub drive_tone: FloatParam,
    #[id = "dr_lvl"]
    pub drive_level_db: FloatParam,

    #[id = "gate_on"]
    pub gate_on: BoolParam,
    #[id = "gate_thr"]
    pub gate_threshold_db: FloatParam,
    #[id = "gate_rel"]
    pub gate_release_ms: FloatParam,

    #[id = "eq_on"]
    pub eq_on: BoolParam,
    #[nested(array, group = "EQ band")]
    pub eq_bands: [EqBand; 7],
    #[id = "eq_lvl"]
    pub eq_level_db: FloatParam,

    #[id = "amp_on"]
    pub amp_on: BoolParam,
    #[id = "amp_model"]
    pub amp_model: EnumParam<AmpModel>,
    #[id = "amp_vol"]
    pub amp_volume: FloatParam,
    #[id = "amp_tre"]
    pub amp_treble: FloatParam,
    #[id = "amp_mid"]
    pub amp_middle: FloatParam,
    #[id = "amp_bas"]
    pub amp_bass: FloatParam,
    #[id = "amp_mst"]
    pub amp_master: FloatParam,
    #[id = "amp_cut"]
    pub amp_cut: FloatParam,

    #[id = "cab_on"]
    pub cabinet_on: BoolParam,
    #[id = "cab"]
    pub cabinet: EnumParam<Cabinet>,

    #[id = "ph_on"]
    pub phaser_on: BoolParam,
    #[id = "ph_rate"]
    pub phaser_rate_hz: FloatParam,
    #[id = "ph_depth"]
    pub phaser_depth_octaves: FloatParam,
    #[id = "ph_mix"]
    pub phaser_mix: FloatParam,

    #[id = "fl_on"]
    pub flanger_on: BoolParam,
    #[id = "fl_rate"]
    pub flanger_rate_hz: FloatParam,
    #[id = "fl_depth"]
    pub flanger_depth_ms: FloatParam,
    #[id = "fl_fb"]
    pub flanger_feedback: FloatParam,
    #[id = "fl_mix"]
    pub flanger_mix: FloatParam,

    #[id = "ch_on"]
    pub chorus_on: BoolParam,
    #[id = "ch_rate"]
    pub chorus_rate_hz: FloatParam,
    #[id = "ch_depth"]
    pub chorus_depth_ms: FloatParam,
    #[id = "ch_mix"]
    pub chorus_mix: FloatParam,

    #[id = "dl_on"]
    pub delay_on: BoolParam,
    #[id = "dl_time"]
    pub delay_time_ms: FloatParam,
    #[id = "dl_fb"]
    pub delay_feedback: FloatParam,
    #[id = "dl_lvl"]
    pub delay_level_db: FloatParam,

    #[id = "ec_on"]
    pub echo_on: BoolParam,
    #[id = "ec_time"]
    pub echo_time_ms: FloatParam,
    #[id = "ec_fb"]
    pub echo_feedback: FloatParam,
    #[id = "ec_lvl"]
    pub echo_level_db: FloatParam,
    #[id = "ec_wob"]
    pub echo_wobble: FloatParam,
    #[id = "ec_tone"]
    pub echo_tone: FloatParam,

    #[id = "sp_on"]
    pub spring_on: BoolParam,
    #[id = "sp_decay"]
    pub spring_decay_s: FloatParam,
    #[id = "sp_mix"]
    pub spring_mix: FloatParam,

    #[id = "rv_on"]
    pub reverb_on: BoolParam,
    #[id = "rv_space"]
    pub reverb_space: EnumParam<Space>,
    #[id = "rv_decay"]
    pub reverb_decay_s: FloatParam,
    #[id = "rv_mix"]
    pub reverb_mix: FloatParam,

    /// A/B/C/D slots, saved with the project.
    #[persist = "snapshots"]
    pub snapshots: Arc<RwLock<Snapshots>>,
    /// UI zoom, saved with the project because host scaling is unreliable on Linux.
    #[persist = "ui-scale"]
    pub ui_scale: Arc<AtomicF32>,
    /// The player's impulse response file; reloaded when the plugin activates.
    #[persist = "ir-path"]
    pub impulse_path: Arc<RwLock<String>>,
}

#[derive(Params)]
pub struct Position {
    #[id = "slot"]
    pub slot: IntParam,
}

#[derive(Params)]
pub struct EqBand {
    #[id = "gain"]
    pub gain_db: FloatParam,
}

fn skewed(name: &str, default: f64, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default as f32, FloatRange::Skewed { min, max, factor: FloatRange::skew_factor(LOG_SKEW) })
}

fn rate(name: &str, default: f64, min: f32, max: f32) -> FloatParam {
    skewed(name, default, min, max).with_unit(" Hz").with_value_to_string(Arc::new(|hz| format!("{hz:.2}")))
}

fn milliseconds(name: &str, default: f64, min: f32, max: f32) -> FloatParam {
    skewed(name, default, min, max).with_unit(" ms").with_value_to_string(Arc::new(|ms| format!("{ms:.0}")))
}

fn seconds(name: &str, default: f64, min: f32, max: f32) -> FloatParam {
    skewed(name, default, min, max).with_unit(" s").with_value_to_string(Arc::new(|s| format!("{s:.1}")))
}

/// A knob from 0 to 10, like the numbers on an amp or pedal (stored 0–1).
fn dial(name: &str, default: f64) -> FloatParam {
    FloatParam::new(name, default as f32, FloatRange::Linear { min: 0.0, max: 1.0 })
        .with_value_to_string(Arc::new(|value| format!("{:.1}", value * 10.0)))
        .with_string_to_value(Arc::new(|text| text.trim().parse::<f32>().ok().map(|value| (value / 10.0).clamp(0.0, 1.0))))
}

impl Default for RigParams {
    fn default() -> Self {
        let s = Settings::default();
        Self {
            input_db: decibels("Input", s.input_db, -24.0, 24.0),
            output_db: decibels("Output", s.output_db, -24.0, 24.0),
            positions: std::array::from_fn(|index| Position {
                slot: IntParam::new(format!("{} position", Block::ALL[index].name()), index as i32, IntRange::Linear { min: 0, max: BLOCKS as i32 - 1 }).non_automatable(),
            }),
            wah_on: BoolParam::new("Wah", s.wah.enabled),
            wah_position: percent("Wah position", s.wah.position, 0.0, 1.0),
            auto_wah_on: BoolParam::new("Auto-wah", s.auto_wah.enabled),
            auto_wah_sweep: EnumParam::new("Auto-wah sweep", s.auto_wah.sweep),
            auto_wah_sensitivity_db: decibels("Auto-wah sensitivity", s.auto_wah.sensitivity_db, -12.0, 24.0),
            auto_wah_release_ms: milliseconds("Auto-wah decay", s.auto_wah.release_ms, 10.0, 2_000.0),
            auto_wah_rate_hz: rate("Auto-wah rate", s.auto_wah.rate_hz, 0.1, 10.0),
            compressor_on: BoolParam::new("Compressor", s.compressor.enabled),
            compressor_sustain: dial("Compressor sustain", s.compressor.sustain),
            compressor_release_ms: milliseconds("Compressor release", s.compressor.release_ms, 50.0, 1_000.0),
            compressor_level_db: decibels("Compressor level", s.compressor.level_db, -12.0, 12.0),
            overdrive_on: BoolParam::new("Overdrive", s.overdrive.enabled),
            overdrive_drive: dial("Overdrive drive", s.overdrive.drive),
            overdrive_tone: dial("Overdrive tone", s.overdrive.tone),
            overdrive_level_db: decibels("Overdrive level", s.overdrive.level_db, -24.0, 12.0),
            drive_on: BoolParam::new("Drive", s.drive.enabled),
            drive_model: EnumParam::new("Drive circuit", s.drive_model),
            drive_drive: dial("Drive drive", s.drive.drive),
            drive_tone: dial("Drive tone", s.drive.tone),
            drive_level_db: decibels("Drive level", s.drive.level_db, -24.0, 12.0),
            gate_on: BoolParam::new("Gate", s.gate.enabled),
            gate_threshold_db: decibels("Gate threshold", s.gate.threshold_db, -90.0, -20.0),
            gate_release_ms: milliseconds("Gate release", s.gate.release_ms, 10.0, 1_000.0),
            eq_on: BoolParam::new("EQ", s.eq.enabled),
            eq_bands: std::array::from_fn(|index| EqBand {
                gain_db: decibels(&format!("EQ {}", band_name(index)), s.eq.bands_db[index], -EQ_RANGE_DB as f32, EQ_RANGE_DB as f32),
            }),
            eq_level_db: decibels("EQ level", s.eq.level_db, -EQ_RANGE_DB as f32, EQ_RANGE_DB as f32),
            amp_on: BoolParam::new("Amp", s.amp.enabled),
            amp_model: EnumParam::new("Amp model", s.amp.model),
            amp_volume: dial("Amp volume", s.amp.volume),
            amp_treble: dial("Amp treble", s.amp.treble),
            amp_middle: dial("Amp middle", s.amp.middle),
            amp_bass: dial("Amp bass", s.amp.bass),
            amp_master: dial("Amp master", s.amp.master),
            amp_cut: dial("Amp cut", s.amp.cut),
            cabinet_on: BoolParam::new("Cabinet", s.cabinet_on),
            cabinet: EnumParam::new("Cabinet model", s.cabinet),
            phaser_on: BoolParam::new("Phaser", s.phaser.enabled),
            phaser_rate_hz: rate("Phaser rate", s.phaser.rate_hz, 0.05, 10.0),
            phaser_depth_octaves: FloatParam::new("Phaser depth", s.phaser.depth_octaves as f32, FloatRange::Linear { min: 0.0, max: 5.0 }).with_step_size(0.05).with_unit(" oct"),
            phaser_mix: percent("Phaser mix", s.phaser.mix, 0.0, 1.0),
            flanger_on: BoolParam::new("Flanger", s.flanger.enabled),
            flanger_rate_hz: rate("Flanger rate", s.flanger.rate_hz, 0.05, 5.0),
            flanger_depth_ms: milliseconds("Flanger depth", s.flanger.depth_ms, 0.0, 9.0).with_value_to_string(Arc::new(|ms| format!("{ms:.1}"))),
            flanger_feedback: percent("Flanger feedback", s.flanger.feedback, -0.95, 0.95),
            flanger_mix: percent("Flanger mix", s.flanger.mix, 0.0, 1.0),
            chorus_on: BoolParam::new("Chorus", s.chorus.enabled),
            chorus_rate_hz: rate("Chorus rate", s.chorus.rate_hz, 0.05, 10.0),
            chorus_depth_ms: milliseconds("Chorus depth", s.chorus.depth_ms, 0.0, 8.0).with_value_to_string(Arc::new(|ms| format!("{ms:.2}"))),
            chorus_mix: percent("Chorus mix", s.chorus.mix, 0.0, 1.0),
            delay_on: BoolParam::new("Delay", s.delay.enabled),
            delay_time_ms: milliseconds("Delay time", s.delay.time_ms, 20.0, (MAX_SECONDS * 1e3) as f32),
            delay_feedback: percent("Delay repeats", s.delay.feedback, 0.0, MAX_FEEDBACK as f32),
            delay_level_db: decibels("Delay level", s.delay.level_db, -40.0, 0.0),
            echo_on: BoolParam::new("Echo", s.echo.enabled),
            echo_time_ms: milliseconds("Echo time", s.echo.time_ms, 50.0, 1_000.0),
            echo_feedback: percent("Echo repeats", s.echo.feedback, 0.0, MAX_FEEDBACK as f32),
            echo_level_db: decibels("Echo level", s.echo.level_db, -40.0, 0.0),
            echo_wobble: percent("Echo wobble", s.echo.wobble, 0.0, 1.0),
            echo_tone: FloatParam::new("Echo tone", s.echo.tone as f32, FloatRange::Linear { min: -1.0, max: 1.0 }).with_value_to_string(Arc::new(|t| format!("{:+.0}", t * 10.0))),
            spring_on: BoolParam::new("Spring", s.spring.enabled),
            spring_decay_s: seconds("Spring decay", s.spring.decay_s, 0.5, 5.0),
            spring_mix: percent("Spring mix", s.spring.mix, 0.0, 1.0),
            reverb_on: BoolParam::new("Reverb", s.reverb.enabled),
            reverb_space: EnumParam::new("Reverb space", s.reverb.room.space),
            reverb_decay_s: seconds("Reverb decay", s.reverb.room.decay_s, 0.2, 8.0),
            reverb_mix: percent("Reverb mix", s.reverb.room.mix, 0.0, 1.0),
            snapshots: Arc::default(),
            ui_scale: Arc::new(AtomicF32::new(DEFAULT_UI_SCALE)),
            impulse_path: Arc::default(),
        }
    }
}

pub fn band_name(index: usize) -> String {
    let hz = crate::dsp::pedals::EQ_BANDS_HZ[index];
    if hz >= 1_000.0 { format!("{:.1}k", hz / 1e3) } else { format!("{hz:.0}") }
}

impl RigParams {
    pub fn positions(&self) -> [i32; BLOCKS] {
        std::array::from_fn(|index| self.positions[index].slot.value())
    }

    pub fn settings(&self) -> Settings {
        let float = |param: &FloatParam| param.value() as f64;
        let d = Settings::default();
        Settings {
            order: order_from_positions(self.positions()),
            input_db: float(&self.input_db),
            output_db: float(&self.output_db),
            wah: WahSettings { enabled: self.wah_on.value(), position: float(&self.wah_position) },
            auto_wah: AutoWahSettings {
                enabled: self.auto_wah_on.value(),
                sweep: self.auto_wah_sweep.value(),
                sensitivity_db: float(&self.auto_wah_sensitivity_db),
                release_ms: float(&self.auto_wah_release_ms),
                rate_hz: float(&self.auto_wah_rate_hz),
            },
            compressor: CompressorSettings {
                enabled: self.compressor_on.value(),
                sustain: float(&self.compressor_sustain),
                release_ms: float(&self.compressor_release_ms),
                level_db: float(&self.compressor_level_db),
            },
            overdrive: DriveSettings {
                enabled: self.overdrive_on.value(),
                drive: float(&self.overdrive_drive),
                tone: float(&self.overdrive_tone),
                level_db: float(&self.overdrive_level_db),
            },
            drive_model: self.drive_model.value(),
            drive: DriveSettings { enabled: self.drive_on.value(), drive: float(&self.drive_drive), tone: float(&self.drive_tone), level_db: float(&self.drive_level_db) },
            gate: GateSettings { enabled: self.gate_on.value(), threshold_db: float(&self.gate_threshold_db), release_ms: float(&self.gate_release_ms), ..d.gate },
            eq: EqSettings { enabled: self.eq_on.value(), bands_db: std::array::from_fn(|index| float(&self.eq_bands[index].gain_db)), level_db: float(&self.eq_level_db) },
            amp: AmpSettings {
                enabled: self.amp_on.value(),
                model: self.amp_model.value(),
                volume: float(&self.amp_volume),
                treble: float(&self.amp_treble),
                middle: float(&self.amp_middle),
                bass: float(&self.amp_bass),
                master: float(&self.amp_master),
                cut: float(&self.amp_cut),
            },
            cabinet_on: self.cabinet_on.value(),
            cabinet: self.cabinet.value(),
            phaser: PhaserSettings {
                enabled: self.phaser_on.value(),
                rate_hz: float(&self.phaser_rate_hz),
                depth_octaves: float(&self.phaser_depth_octaves),
                mix: float(&self.phaser_mix),
                ..d.phaser
            },
            flanger: FlangerSettings {
                enabled: self.flanger_on.value(),
                rate_hz: float(&self.flanger_rate_hz),
                depth_ms: float(&self.flanger_depth_ms),
                feedback: float(&self.flanger_feedback),
                mix: float(&self.flanger_mix),
                ..d.flanger
            },
            chorus: ChorusSettings {
                enabled: self.chorus_on.value(),
                rate_hz: float(&self.chorus_rate_hz),
                depth_ms: float(&self.chorus_depth_ms),
                mix: float(&self.chorus_mix),
                ..d.chorus
            },
            delay: EchoSettings {
                enabled: self.delay_on.value(),
                time_ms: float(&self.delay_time_ms),
                feedback: float(&self.delay_feedback),
                level_db: float(&self.delay_level_db),
                ..d.delay
            },
            echo: EchoSettings {
                enabled: self.echo_on.value(),
                time_ms: float(&self.echo_time_ms),
                feedback: float(&self.echo_feedback),
                level_db: float(&self.echo_level_db),
                wobble: float(&self.echo_wobble),
                tone: float(&self.echo_tone),
            },
            spring: SpringSettings { enabled: self.spring_on.value(), decay_s: float(&self.spring_decay_s), mix: float(&self.spring_mix) },
            reverb: ReverbSettings {
                enabled: self.reverb_on.value(),
                room: polish_dsp::reverb::Settings {
                    space: self.reverb_space.value(),
                    decay_s: float(&self.reverb_decay_s),
                    mix: float(&self.reverb_mix),
                    ..d.reverb.room
                },
            },
        }
    }

    /// Moves `block` to `to` in the chain, shifting the blocks between (one host gesture per moved slot).
    pub fn move_block(&self, setter: &ParamSetter, block: Block, to: usize) {
        let mut order = order_from_positions(self.positions()).to_vec();
        let from = order.iter().position(|&b| b == block).unwrap_or(0);
        let moved = order.remove(from);
        order.insert(to.min(BLOCKS - 1), moved);
        self.set_order(setter, &order);
    }

    fn set_order(&self, setter: &ParamSetter, order: &[Block]) {
        for (position, block) in order.iter().enumerate() {
            let param = &self.positions[block.index()].slot;
            if param.value() != position as i32 {
                set(setter, param, position as i32);
            }
        }
    }

    /// Sets every parameter `settings()` reads, as one host gesture each.
    pub fn apply(&self, setter: &ParamSetter, s: &Settings) {
        let float = |param: &FloatParam, value: f64| set(setter, param, value as f32);
        self.set_order(setter, &s.order);
        float(&self.input_db, s.input_db);
        float(&self.output_db, s.output_db);
        set(setter, &self.wah_on, s.wah.enabled);
        float(&self.wah_position, s.wah.position);
        set(setter, &self.auto_wah_on, s.auto_wah.enabled);
        set(setter, &self.auto_wah_sweep, s.auto_wah.sweep);
        float(&self.auto_wah_sensitivity_db, s.auto_wah.sensitivity_db);
        float(&self.auto_wah_release_ms, s.auto_wah.release_ms);
        float(&self.auto_wah_rate_hz, s.auto_wah.rate_hz);
        set(setter, &self.compressor_on, s.compressor.enabled);
        float(&self.compressor_sustain, s.compressor.sustain);
        float(&self.compressor_release_ms, s.compressor.release_ms);
        float(&self.compressor_level_db, s.compressor.level_db);
        set(setter, &self.overdrive_on, s.overdrive.enabled);
        float(&self.overdrive_drive, s.overdrive.drive);
        float(&self.overdrive_tone, s.overdrive.tone);
        float(&self.overdrive_level_db, s.overdrive.level_db);
        set(setter, &self.drive_on, s.drive.enabled);
        set(setter, &self.drive_model, s.drive_model);
        float(&self.drive_drive, s.drive.drive);
        float(&self.drive_tone, s.drive.tone);
        float(&self.drive_level_db, s.drive.level_db);
        set(setter, &self.gate_on, s.gate.enabled);
        float(&self.gate_threshold_db, s.gate.threshold_db);
        float(&self.gate_release_ms, s.gate.release_ms);
        set(setter, &self.eq_on, s.eq.enabled);
        for (band, &db) in self.eq_bands.iter().zip(&s.eq.bands_db) {
            float(&band.gain_db, db);
        }
        float(&self.eq_level_db, s.eq.level_db);
        set(setter, &self.amp_on, s.amp.enabled);
        set(setter, &self.amp_model, s.amp.model);
        float(&self.amp_volume, s.amp.volume);
        float(&self.amp_treble, s.amp.treble);
        float(&self.amp_middle, s.amp.middle);
        float(&self.amp_bass, s.amp.bass);
        float(&self.amp_master, s.amp.master);
        float(&self.amp_cut, s.amp.cut);
        set(setter, &self.cabinet_on, s.cabinet_on);
        set(setter, &self.cabinet, s.cabinet);
        set(setter, &self.phaser_on, s.phaser.enabled);
        float(&self.phaser_rate_hz, s.phaser.rate_hz);
        float(&self.phaser_depth_octaves, s.phaser.depth_octaves);
        float(&self.phaser_mix, s.phaser.mix);
        set(setter, &self.flanger_on, s.flanger.enabled);
        float(&self.flanger_rate_hz, s.flanger.rate_hz);
        float(&self.flanger_depth_ms, s.flanger.depth_ms);
        float(&self.flanger_feedback, s.flanger.feedback);
        float(&self.flanger_mix, s.flanger.mix);
        set(setter, &self.chorus_on, s.chorus.enabled);
        float(&self.chorus_rate_hz, s.chorus.rate_hz);
        float(&self.chorus_depth_ms, s.chorus.depth_ms);
        float(&self.chorus_mix, s.chorus.mix);
        set(setter, &self.delay_on, s.delay.enabled);
        float(&self.delay_time_ms, s.delay.time_ms);
        float(&self.delay_feedback, s.delay.feedback);
        float(&self.delay_level_db, s.delay.level_db);
        set(setter, &self.echo_on, s.echo.enabled);
        float(&self.echo_time_ms, s.echo.time_ms);
        float(&self.echo_feedback, s.echo.feedback);
        float(&self.echo_level_db, s.echo.level_db);
        float(&self.echo_wobble, s.echo.wobble);
        float(&self.echo_tone, s.echo.tone);
        set(setter, &self.spring_on, s.spring.enabled);
        float(&self.spring_decay_s, s.spring.decay_s);
        float(&self.spring_mix, s.spring.mix);
        set(setter, &self.reverb_on, s.reverb.enabled);
        set(setter, &self.reverb_space, s.reverb.room.space);
        float(&self.reverb_decay_s, s.reverb.room.decay_s);
        float(&self.reverb_mix, s.reverb.room.mix);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polish_ui::testing::{DirectGui, assert_settings_within, set_stress_case};

    /// Dial and dB parameters step in 0.1; a preset value can snap by half a step.
    const STEP_ERROR: f64 = 0.05;

    #[test]
    fn presets_round_trip_over_a_used_state() {
        for preset in crate::presets::built_in() {
            let params = RigParams::default();
            // Start from a state where every field has moved (LESSONS 2026-11-24).
            set_stress_case(&params, 3);
            params.apply(&ParamSetter::new(&DirectGui), &preset.settings);
            assert_settings_within(preset.name, &params.settings(), &preset.settings, STEP_ERROR);
        }
    }

    #[test]
    fn moving_a_block_keeps_every_other_block_in_order() {
        let params = RigParams::default();
        let setter = ParamSetter::new(&DirectGui);
        params.move_block(&setter, Block::Reverb, 0);
        let order = params.settings().order;
        assert_eq!(order[0], Block::Reverb);
        assert_eq!(&order[1..], &Block::ALL[..BLOCKS - 1]);
        let mut positions = params.positions();
        positions.sort();
        assert_eq!(positions.to_vec(), (0..BLOCKS as i32).collect::<Vec<_>>());
    }

    #[test]
    fn extreme_settings_keep_the_output_finite() {
        use polish_ui::testing::{STRESS_CASES, STRESS_RATES, STRESS_SECONDS, assert_stress_frame, stress_frame};
        for case in 0..STRESS_CASES {
            let params = RigParams::default();
            set_stress_case(&params, case);
            let settings = params.settings();
            for rate in STRESS_RATES {
                let mut engine = crate::dsp::Engine::new(rate);
                engine.configure(&settings);
                for index in 0..(STRESS_SECONDS * rate) as usize {
                    let output = engine.process(stress_frame(index, rate), &settings);
                    assert_stress_frame("rig", case, rate, index, output);
                }
            }
        }
    }
}
