//! Built-in presets per source and genre. Circuit choices follow each genre's usual pedal (RESEARCH.md
//! "Presets"); drive settings were chosen against the measured multitone distortion bands printed by
//! `print_preset_distortion`. Output level is always matched by the measured trim, so presets need
//! no level of their own.

use crate::dsp::ModelSource;
use crate::dsp::{AmpSettings, BassModel, Cabinet, GuitarModel, Model, Settings, Source, Voicing, VocalMode};

#[derive(Clone, Copy, Debug)]
pub struct Preset {
    pub name: &'static str,
    pub settings: Settings,
}

impl Preset {
    pub fn source(&self) -> Source {
        self.settings.model.source()
    }
}

const fn amp(voicing: Voicing, gain: f64, bass: f64, mid: f64, treble: f64) -> AmpSettings {
    AmpSettings { enabled: true, voicing, gain, bass, mid, treble }
}

const NO_AMP: AmpSettings = AmpSettings { enabled: false, voicing: Voicing::Clean, gain: 0.5, bass: 0.5, mid: 0.5, treble: 0.5 };
const DEFAULT_CROSSOVER_HZ: f64 = 150.0;
const DEFAULT_DEESS: f64 = 0.5;

/// A preset's settings; anything not listed takes the plugin default.
const fn patch(model: Model, drive: f64, tone: f64, mix: f64, amp: AmpSettings, cabinet: Cabinet) -> Settings {
    Settings {
        input_db: 0.0,
        model,
        drive,
        tone,
        level_db: 0.0,
        mix,
        blend: 1.0,
        crossover_hz: DEFAULT_CROSSOVER_HZ,
        deess: DEFAULT_DEESS,
        amp,
        cabinet,
        quality: crate::dsp::Quality::High,
    }
}

pub const BUILT_IN: [Preset; 17] = [
    // Guitar: pedal into an amp and cabinet.
    Preset { name: "Blues edge", settings: patch(Model::TubeLouder, 0.25, 0.55, 1.0, amp(Voicing::Clean, 0.5, 0.5, 0.5, 0.5), Cabinet::OPEN_1X12) },
    Preset { name: "Classic rock crunch", settings: patch(Model::Chief, 0.4, 0.5, 1.0, amp(Voicing::Crunch, 0.4, 0.5, 0.6, 0.5), Cabinet::CLOSED_4X12) },
    Preset { name: "Grunge", settings: patch(Model::BigQuilt, 0.6, 0.4, 1.0, amp(Voicing::Clean, 0.5, 0.5, 0.5, 0.5), Cabinet::CLOSED_4X12) },
    Preset { name: "Indie / alt", settings: patch(Model::Mice, 0.35, 0.6, 1.0, amp(Voicing::Clean, 0.5, 0.5, 0.55, 0.5), Cabinet::OPEN_1X12) },
    Preset { name: "Punk", settings: patch(Model::YellowDrive, 0.8, 1.0, 1.0, amp(Voicing::Crunch, 0.5, 0.5, 0.5, 0.5), Cabinet::CLOSED_4X12) },
    Preset { name: "Metal (boosted lead)", settings: patch(Model::TubeLouder, 0.1, 0.6, 1.0, amp(Voicing::Lead, 0.6, 0.6, 0.4, 0.55), Cabinet::CLOSED_4X12) },
    Preset { name: "Stoner / doom", settings: patch(Model::BigQuilt, 1.0, 0.25, 1.0, amp(Voicing::Crunch, 0.5, 0.6, 0.5, 0.4), Cabinet::CLOSED_4X12) },
    // Bass: distorted highs over the clean low band, into a bass cabinet.
    Preset { name: "Rock bass", settings: patch(Model::GritBox, 0.4, 0.5, 1.0, NO_AMP, Cabinet::BASS_8X10) },
    Preset { name: "Metal bass", settings: patch(Model::Obsidian, 0.6, 0.6, 1.0, NO_AMP, Cabinet::BASS_8X10) },
    Preset { name: "Fuzz bass", settings: patch(Model::BigPillow, 0.6, 0.5, 1.0, NO_AMP, Cabinet::BASS_8X10) },
    Preset { name: "Vintage growl", settings: patch(Model::Cramped, 0.5, 0.45, 1.0, amp(Voicing::Bass, 0.5, 0.55, 0.5, 0.5), Cabinet::BASS_8X10) },
    Preset { name: "Punk bass", settings: patch(Model::MiceBass, 0.5, 0.5, 1.0, NO_AMP, Cabinet::BASS_8X10) },
    // Vocal: no amp or cabinet; de-esser at its default.
    Preset { name: "Warm vocal", settings: patch(Model::WarmTube, 0.15, 0.5, 1.0, NO_AMP, Cabinet::Off) },
    Preset { name: "Tape vocal", settings: patch(Model::Tape, 0.4, 0.5, 1.0, NO_AMP, Cabinet::Off) },
    Preset { name: "Telephone", settings: patch(Model::Telephone, 0.3, 0.5, 1.0, NO_AMP, Cabinet::Off) },
    Preset { name: "Industrial crush", settings: patch(Model::FuzzCrush, 0.6, 0.5, 0.7, NO_AMP, Cabinet::Off) },
    Preset { name: "Parallel grit", settings: patch(Model::WarmTube, 0.7, 0.5, 0.35, NO_AMP, Cabinet::Off) },
];

/// The per-source enum values a model is selected with.
pub fn source_selection(model: Model) -> (Source, Option<GuitarModel>, Option<BassModel>, Option<VocalMode>) {
    use Model::*;
    let guitar = match model {
        Chief => Some(GuitarModel::Chief),
        Mice => Some(GuitarModel::Mice),
        YellowDrive => Some(GuitarModel::YellowDrive),
        TubeLouder => Some(GuitarModel::TubeLouder),
        BigQuilt => Some(GuitarModel::BigQuilt),
        _ => None,
    };
    let bass = match model {
        GritBox => Some(BassModel::GritBox),
        Obsidian => Some(BassModel::Obsidian),
        BigPillow => Some(BassModel::BigPillow),
        Cramped => Some(BassModel::Cramped),
        MiceBass => Some(BassModel::MiceBass),
        _ => None,
    };
    let vocal = match model {
        WarmTube => Some(VocalMode::WarmTube),
        Tape => Some(VocalMode::Tape),
        Telephone => Some(VocalMode::Telephone),
        FuzzCrush => Some(VocalMode::FuzzCrush),
        _ => None,
    };
    (model.source(), guitar, bass, vocal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::{Engine, measure};

    const RATE: f64 = 48_000.0;

    #[test]
    fn presets_are_level_matched() {
        for preset in BUILT_IN {
            let mut engine = Engine::new(RATE);
            engine.set_trim(measure::trim(&preset.settings, RATE, || Engine::new(RATE)));
            let change = measure::loudness_change_lu(&mut engine, &preset.settings, RATE);
            assert!(change.abs() < 1.5, "{}: {change:.2} LU", preset.name);
        }
    }

    #[test]
    fn warm_vocal_presets_stay_moderate() {
        // Vocal colour presets stay under 10 % multitone distortion; crush/telephone are meant to be heavy.
        for name in ["Warm vocal", "Tape vocal"] {
            let preset = BUILT_IN.iter().find(|p| p.name == name).unwrap();
            let percent = measure::distortion_percent(&preset.settings, &mut Engine::new(RATE));
            assert!(percent < 10.0, "{name}: {percent:.1} %");
        }
    }

    /// For RESEARCH.md: run with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_preset_distortion() {
        for preset in BUILT_IN {
            let mut engine = Engine::new(RATE);
            engine.set_trim(measure::trim(&preset.settings, RATE, || Engine::new(RATE)));
            let percent = measure::distortion_percent(&preset.settings, &mut engine);
            println!("{}: {percent:.1} %", preset.name);
        }
    }
}
