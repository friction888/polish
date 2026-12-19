//! Built-in presets by sound. Amp volumes are set so each preset's distortion lands in Polish Distortion's
//! measured bands (multitone, `polish_dsp::distortion`: clean presets under its 3 % "heavy" line, crunch
//! 30–45 %, fuzz above 35 %, the most a cabinet lets the metric read); reverbs are Polish Reverb's guitar presets; pedals keep their researched
//! defaults. Output trims are measured on a strummed guitar so every preset leaves at the input's level
//! (`presets_are_level_matched`). RESEARCH.md "Presets".

use crate::dsp::amps::{AmpModel, AmpSettings};
use crate::dsp::cabinet::Cabinet;
use crate::dsp::echo::EchoSettings;
use crate::dsp::pedals::{CompressorSettings, DriveModel, DriveSettings};
use crate::dsp::spring::SpringSettings;
use crate::dsp::{ReverbSettings, Settings};
use polish_dsp::gate::GateSettings;
use polish_dsp::modulation::comb::ChorusSettings;
use polish_dsp::reverb::{self, Space};

#[derive(Clone, Copy, Debug)]
pub struct Preset {
    pub group: &'static str,
    pub name: &'static str,
    pub settings: Settings,
}

/// Space, decay and mix of Polish Reverb's "Guitar room" and "Ambient guitar" (the board shows only
/// those three; the rest stay at Polish Reverb's defaults).
fn guitar_room() -> ReverbSettings {
    ReverbSettings { enabled: true, room: reverb::Settings { space: Space::Room, decay_s: 0.8, mix: 0.32, ..reverb::Settings::default() } }
}

fn ambient_guitar() -> ReverbSettings {
    ReverbSettings { enabled: true, room: reverb::Settings { space: Space::Hall, decay_s: 3.5, mix: 0.42, ..reverb::Settings::default() } }
}

fn amp(model: AmpModel, volume: f64) -> AmpSettings {
    AmpSettings { model, volume, ..AmpSettings::default() }
}

pub fn built_in() -> [Preset; 6] {
    let d = Settings::default();
    [
        // The default: a clean blackface 1×12 into the measured 4×12.
        Preset { group: "Clean", name: "Clean amp", settings: Settings { output_db: CLEAN_AMP_TRIM_DB, ..d } },
        // Compressor into a clean 4×EL84 combo through its alnico speaker, a little spring.
        Preset {
            group: "Clean",
            name: "Clean jangle",
            settings: Settings {
                compressor: CompressorSettings { enabled: true, ..d.compressor },
                amp: amp(AmpModel::Chime30, 0.5),
                cabinet: Cabinet::Blue,
                spring: SpringSettings { enabled: true, ..d.spring },
                output_db: CLEAN_JANGLE_TRIM_DB,
                ..d
            },
        },
        // The 100 W head turned up to crunch, in a room.
        Preset {
            group: "Drive",
            name: "Crunch",
            settings: Settings { amp: amp(AmpModel::GoldPanel, CRUNCH_VOLUME), reverb: guitar_room(), output_db: CRUNCH_TRIM_DB, ..d },
        },
        // Overdrive at minimum drive as a boost into the edge-of-breakup head (the classic pairing).
        Preset {
            group: "Drive",
            name: "Boosted lead",
            settings: Settings {
                overdrive: DriveSettings { enabled: true, drive: 0.0, ..d.overdrive },
                amp: amp(AmpModel::EightyLead, LEAD_VOLUME),
                cabinet: Cabinet::Thirty,
                reverb: guitar_room(),
                output_db: LEAD_TRIM_DB,
                ..d
            },
        },
        // Fuzz into a clean tweed, gated between notes.
        Preset {
            group: "Drive",
            name: "Fuzz wall",
            settings: Settings {
                drive_model: DriveModel::BigQuilt,
                drive: DriveSettings { enabled: true, drive: FUZZ_SUSTAIN, ..d.drive },
                gate: GateSettings { enabled: true, ..d.gate },
                amp: amp(AmpModel::Honey, 0.1),
                output_db: FUZZ_TRIM_DB,
                ..d
            },
        },
        // Clean amp, chorus, tape echo and a long hall: Polish Reverb's "Ambient guitar".
        Preset {
            group: "Ambient",
            name: "Dream pop",
            settings: Settings {
                amp: amp(AmpModel::Blackline, CLEAN_VOLUME),
                chorus: ChorusSettings { enabled: true, ..ChorusSettings::default() },
                echo: EchoSettings { enabled: true, ..EchoSettings::TAPE },
                reverb: ambient_guitar(),
                output_db: DREAM_POP_TRIM_DB,
                ..d
            },
        },
    ]
}

// Measured by `presets_are_level_matched` / `presets_land_in_their_distortion_bands`.
const CRUNCH_VOLUME: f64 = 0.6;
const LEAD_VOLUME: f64 = 0.5;
/// The blackface's cleanest setting that still reads "warm" (< 3 %), the same as the default amp.
const CLEAN_VOLUME: f64 = crate::dsp::amps::CLEAN_VOLUME;
const FUZZ_SUSTAIN: f64 = 0.8;
const CLEAN_AMP_TRIM_DB: f64 = 13.3;
const CLEAN_JANGLE_TRIM_DB: f64 = -2.3;
const CRUNCH_TRIM_DB: f64 = -13.2;
const LEAD_TRIM_DB: f64 = -19.5;
const FUZZ_TRIM_DB: f64 = -6.1;
const DREAM_POP_TRIM_DB: f64 = 13.5;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::Engine;
    use crate::dsp::test_signals::{rms_db, strum};

    const RATE: f64 = 48_000.0;
    const LEVEL_TOLERANCE_DB: f64 = 1.5;
    /// Clean presets stay under polish-dsp's "heavy" line (a tape machine's maximum output level).
    use polish_dsp::distortion::HEAVY_PERCENT;
    /// Through a cabinet the multitone tops out near 40 % (the 4×12's 4.8 kHz low-pass removes the 8 kHz
    /// tone), so Distortion's fuzz line (45 %) can't be reached: fuzz sits above every drive preset.
    const FUZZ_PERCENT: f64 = 35.0;

    fn render(settings: &Settings, input: &[f64]) -> Vec<f64> {
        let mut engine = Engine::new(RATE);
        engine.configure(settings);
        input.iter().map(|&x| engine.process([x, x], settings)[0]).collect()
    }

    /// The amp's (and pedals') distortion without the time effects, which would smear the measurement.
    fn distortion_percent(settings: &Settings) -> f64 {
        let dry = Settings { chorus: ChorusSettings { enabled: false, ..settings.chorus }, echo: EchoSettings::TAPE, reverb: ReverbSettings { enabled: false, ..settings.reverb }, spring: Default::default(), ..*settings };
        let mut engine = Engine::new(RATE);
        engine.configure(&dry);
        polish_dsp::distortion::multitone_percent(|frame| engine.process([frame[0] as f64, frame[1] as f64], &dry).map(|x| x as f32))
    }

    #[test]
    fn presets_are_level_matched() {
        let input = strum(RATE, 6.0);
        let input_db = rms_db(&input);
        let mut failures = Vec::new();
        for preset in built_in() {
            let change = rms_db(&render(&preset.settings, &input)) - input_db;
            println!("{:<14} {change:+.2} dB", preset.name);
            if change.abs() > LEVEL_TOLERANCE_DB {
                failures.push((preset.name, change));
            }
        }
        assert!(failures.is_empty(), "{failures:?}");
    }

    #[test]
    fn presets_land_in_their_distortion_bands() {
        let bands: [(f64, f64); 6] = [(0.0, HEAVY_PERCENT), (0.0, HEAVY_PERCENT), (30.0, 45.0), (30.0, 45.0), (FUZZ_PERCENT, 100.0), (0.0, HEAVY_PERCENT)];
        for (preset, (low, high)) in built_in().iter().zip(bands) {
            let percent = distortion_percent(&preset.settings);
            println!("{:<14} {percent:.1} %", preset.name);
            assert!((low..high).contains(&percent), "{}: {percent:.1} %", preset.name);
        }
    }
}

#[cfg(test)]
mod tuning {
    use super::*;
    use crate::dsp::Engine;

    #[test]
    #[ignore = "prints multitone % per amp and volume, to set the presets"]
    fn print_multitone_by_volume() {
        for model in [AmpModel::Honey, AmpModel::Blackline, AmpModel::GoldPanel, AmpModel::EightyLead, AmpModel::Chime30, AmpModel::Chime15, AmpModel::Studio100] {
            let row: Vec<String> = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.8, 1.0]
                .iter()
                .map(|&volume| {
                    let settings = Settings { amp: amp(model, volume), ..Settings::default() };
                    let mut engine = Engine::new(48_000.0);
                    engine.configure(&settings);
                    let percent = polish_dsp::distortion::multitone_percent(|f| engine.process([f[0] as f64, f[1] as f64], &settings).map(|x| x as f32));
                    format!("{volume}:{percent:.1}")
                })
                .collect();
            println!("{model:?} {}", row.join(" "));
        }
    }
}

#[cfg(test)]
mod renders {
    use super::*;
    use crate::dsp::Engine;
    use crate::dsp::amps::AmpModel;
    use crate::dsp::test_signals::strum;

    fn write(path: &std::path::Path, frames: &[[f64; 2]]) {
        let spec = hound::WavSpec { channels: 2, sample_rate: 48_000, bits_per_sample: 24, sample_format: hound::SampleFormat::Int };
        let mut writer = hound::WavWriter::create(path, spec).expect("create wav");
        for frame in frames {
            for &x in frame {
                writer.write_sample((x.clamp(-1.0, 1.0) * 8_388_607.0) as i32).expect("write");
            }
        }
        writer.finalize().expect("finish wav");
    }

    /// `cargo test -p polish-rig --release render_wavs -- --ignored`: the strum through every preset and
    /// every amp clean and cranked, into `renders/rig/` at the repository root (not committed).
    #[test]
    #[ignore = "writes listening files"]
    fn render_wavs() {
        let rate = 48_000.0;
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../renders/rig");
        std::fs::create_dir_all(&folder).expect("folder");
        let input = strum(rate, 8.0);
        write(&folder.join("00 dry strum.wav"), &input.iter().map(|&x| [x, x]).collect::<Vec<_>>());
        let render = |settings: &Settings| {
            let mut engine = Engine::new(rate);
            engine.configure(settings);
            input.iter().map(|&x| engine.process([x, x], settings)).collect::<Vec<_>>()
        };
        for (index, preset) in built_in().iter().enumerate() {
            write(&folder.join(format!("{:02} preset {}.wav", index + 1, preset.name)), &render(&preset.settings));
        }
        let models = [AmpModel::Honey, AmpModel::Blackline, AmpModel::GoldPanel, AmpModel::EightyLead, AmpModel::Chime30, AmpModel::Chime15, AmpModel::Studio100];
        for model in models {
            for (label, volume) in [("clean", 0.15), ("cranked", 0.9)] {
                let settings = Settings { amp: AmpSettings { model, volume, ..AmpSettings::default() }, ..Settings::default() };
                let name = <AmpModel as nice_plug::prelude::Enum>::variants()[nice_plug::prelude::Enum::to_index(model)];
                // Level-matched to the dry strum, like the presets, so only the tone differs.
                let frames = render(&settings);
                let left: Vec<f64> = frames.iter().map(|f| f[0]).collect();
                let gain = 10f64.powf((crate::dsp::test_signals::rms_db(&input) - crate::dsp::test_signals::rms_db(&left)) / 20.0);
                write(&folder.join(format!("amp {name} {label}.wav")), &frames.iter().map(|f| [f[0] * gain, f[1] * gain]).collect::<Vec<_>>());
            }
        }
    }
}
