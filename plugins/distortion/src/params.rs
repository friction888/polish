use crate::dsp::{AmpSettings, BassModel, Cabinet, GuitarModel, Model, Quality, Settings, Source, Voicing, VocalMode};
use atomic_float::AtomicF32;
use nice_plug::prelude::*;
use polish_ui::params::decibels;
use polish_ui::editor::set;
use polish_ui::history::Snapshots;
use std::sync::{Arc, RwLock};

const DEFAULT_UI_SCALE: f32 = 1.0;
const GAIN_RANGE_DB: f32 = 24.0;
const CROSSOVER_MIN_HZ: f32 = 60.0;
const CROSSOVER_MAX_HZ: f32 = 400.0;

#[derive(Params)]
pub struct DistortionParams {
    #[id = "input"]
    pub input_db: FloatParam,
    #[id = "source"]
    pub source: EnumParam<Source>,
    #[id = "guitar"]
    pub guitar: EnumParam<GuitarModel>,
    #[id = "bass"]
    pub bass: EnumParam<BassModel>,
    #[id = "vocal"]
    pub vocal: EnumParam<VocalMode>,
    #[id = "drive"]
    pub drive: FloatParam,
    #[id = "tone"]
    pub tone: FloatParam,
    #[id = "level"]
    pub level_db: FloatParam,
    #[id = "mix"]
    pub mix: FloatParam,
    #[id = "blend"]
    pub blend: FloatParam,
    #[id = "xover"]
    pub crossover_hz: FloatParam,
    #[id = "deess"]
    pub deess: FloatParam,
    #[id = "amp_on"]
    pub amp_enabled: BoolParam,
    #[id = "voicing"]
    pub voicing: EnumParam<Voicing>,
    #[id = "amp_gain"]
    pub amp_gain: FloatParam,
    #[id = "amp_bass"]
    pub amp_bass: FloatParam,
    #[id = "amp_mid"]
    pub amp_mid: FloatParam,
    #[id = "amp_treble"]
    pub amp_treble: FloatParam,
    #[id = "cab"]
    /// `Cabinet::index`: Off, Your IR, then the built-in table.
    pub cabinet: IntParam,
    #[id = "quality"]
    pub quality: EnumParam<Quality>,

    /// A/B/C/D slots, saved with the project.
    #[persist = "snapshots"]
    pub snapshots: Arc<RwLock<Snapshots>>,
    /// UI zoom, saved with the project because host scaling is unreliable on Linux.
    #[persist = "ui-scale"]
    pub ui_scale: Arc<AtomicF32>,
    /// The user's impulse response file; reloaded when the plugin activates.
    #[persist = "ir-path"]
    pub impulse_path: Arc<RwLock<String>>,
}

fn knob(name: &str, default: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: 0.0, max: 1.0 })
        .with_unit(" %")
        .with_value_to_string(formatters::v2s_f32_percentage(0))
        .with_string_to_value(formatters::s2v_f32_percentage())
}


impl Default for DistortionParams {
    fn default() -> Self {
        let defaults = Settings::default();
        Self {
            input_db: decibels("Input", 0.0, -GAIN_RANGE_DB, GAIN_RANGE_DB),
            source: EnumParam::new("Source", Source::Guitar),
            guitar: EnumParam::new("Guitar circuit", GuitarModel::TubeLouder),
            bass: EnumParam::new("Bass circuit", BassModel::GritBox),
            vocal: EnumParam::new("Vocal mode", VocalMode::WarmTube),
            drive: knob("Drive", defaults.drive as f32),
            tone: knob("Tone", defaults.tone as f32),
            level_db: decibels("Level", 0.0, -GAIN_RANGE_DB, GAIN_RANGE_DB),
            mix: knob("Mix", defaults.mix as f32),
            blend: knob("Clean low", defaults.blend as f32),
            crossover_hz: FloatParam::new(
                "Crossover",
                defaults.crossover_hz as f32,
                FloatRange::Skewed { min: CROSSOVER_MIN_HZ, max: CROSSOVER_MAX_HZ, factor: FloatRange::skew_factor(-1.0) },
            )
            .with_step_size(1.0)
            .with_unit(" Hz"),
            deess: knob("De-ess", defaults.deess as f32),
            amp_enabled: BoolParam::new("Amp", defaults.amp.enabled),
            voicing: EnumParam::new("Amp voicing", defaults.amp.voicing),
            amp_gain: knob("Amp gain", defaults.amp.gain as f32),
            amp_bass: knob("Amp bass", defaults.amp.bass as f32),
            amp_mid: knob("Amp mid", defaults.amp.mid as f32),
            amp_treble: knob("Amp treble", defaults.amp.treble as f32),
            cabinet: IntParam::new("Cabinet", defaults.cabinet.index(), IntRange::Linear { min: 0, max: Cabinet::count() - 1 })
                .with_value_to_string(Arc::new(|index| Cabinet::from_index(index).name().to_owned()))
                .with_string_to_value(Arc::new(|text| (0..Cabinet::count()).find(|&i| Cabinet::from_index(i).name().eq_ignore_ascii_case(text.trim())))),
            quality: EnumParam::new("Quality", defaults.quality),
            snapshots: Arc::default(),
            ui_scale: Arc::new(AtomicF32::new(DEFAULT_UI_SCALE)),
            impulse_path: Arc::default(),
        }
    }
}

impl DistortionParams {
    pub fn model(&self) -> Model {
        match self.source.value() {
            Source::Guitar => self.guitar.value().into(),
            Source::Bass => self.bass.value().into(),
            Source::Vocal => self.vocal.value().into(),
        }
    }

    /// Offline renders always run at High quality.
    pub fn settings(&self, offline: bool) -> Settings {
        Settings {
            input_db: self.input_db.value() as f64,
            model: self.model(),
            drive: self.drive.value() as f64,
            tone: self.tone.value() as f64,
            level_db: self.level_db.value() as f64,
            mix: self.mix.value() as f64,
            blend: self.blend.value() as f64,
            crossover_hz: self.crossover_hz.value() as f64,
            deess: self.deess.value() as f64,
            amp: AmpSettings {
                enabled: self.amp_enabled.value(),
                voicing: self.voicing.value(),
                gain: self.amp_gain.value() as f64,
                bass: self.amp_bass.value() as f64,
                mid: self.amp_mid.value() as f64,
                treble: self.amp_treble.value() as f64,
            },
            cabinet: Cabinet::from_index(self.cabinet.value()),
            quality: if offline { Quality::High } else { self.quality.value() },
        }
    }

    /// Sets every parameter `settings()` reads, as one host gesture each, except QUALITY: that is
    /// the user's CPU choice, not part of the sound.
    pub fn apply(&self, setter: &ParamSetter, settings: &Settings) {
        let (source, guitar, bass, vocal) = crate::presets::source_selection(settings.model);
        set(setter, &self.source, source);
        if let Some(model) = guitar {
            set(setter, &self.guitar, model);
        }
        if let Some(model) = bass {
            set(setter, &self.bass, model);
        }
        if let Some(mode) = vocal {
            set(setter, &self.vocal, mode);
        }
        let float = |param: &FloatParam, value: f64| set(setter, param, value as f32);
        float(&self.input_db, settings.input_db);
        float(&self.drive, settings.drive);
        float(&self.tone, settings.tone);
        float(&self.level_db, settings.level_db);
        float(&self.mix, settings.mix);
        float(&self.blend, settings.blend);
        float(&self.crossover_hz, settings.crossover_hz);
        float(&self.deess, settings.deess);
        set(setter, &self.amp_enabled, settings.amp.enabled);
        set(setter, &self.voicing, settings.amp.voicing);
        float(&self.amp_gain, settings.amp.gain);
        float(&self.amp_bass, settings.amp.bass);
        float(&self.amp_mid, settings.amp.mid);
        float(&self.amp_treble, settings.amp.treble);
        set(setter, &self.cabinet, settings.cabinet.index());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polish_ui::testing::{DirectGui, assert_settings_match};

    #[test]
    fn presets_set_every_parameter() {
        for preset in crate::presets::BUILT_IN {
            let params = DistortionParams::default();
            params.apply(&ParamSetter::new(&DirectGui), &preset.settings);
            assert_settings_match(preset.name, &params.settings(false), &preset.settings);
        }
    }

    #[test]
    fn extreme_settings_keep_the_output_finite() {
        use polish_ui::testing::{STRESS_CASES, STRESS_RATES, STRESS_SECONDS, assert_stress_frame, set_stress_case, stress_frame};
        for case in 0..STRESS_CASES {
            let params = DistortionParams::default();
            set_stress_case(&params, case);
            let settings = params.settings(true);
            for rate in STRESS_RATES {
                let mut engine = crate::dsp::Engine::new(rate);
                for index in 0..(STRESS_SECONDS * rate) as usize {
                    let input = stress_frame(index, rate);
                    let output = engine.process_frame(input.map(|x| x as f32), &settings).map(f64::from);
                    assert_stress_frame("distortion", case, rate, index, output);
                }
            }
        }
    }
}
