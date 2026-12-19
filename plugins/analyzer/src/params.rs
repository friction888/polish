use crate::genres::GenreChoice;
use crate::presets::Preset;
use crate::verdict::Mode;
use atomic_float::AtomicF32;
use nice_plug::prelude::*;
use polish_ui::editor::set;
use polish_ui::history::Snapshots;
use std::sync::{Arc, RwLock};

const DEFAULT_UI_SCALE: f32 = 1.0;

#[derive(Params)]
pub struct AnalyzerParams {
    /// Judge a finished master (streaming) or a mix on its way to mastering.
    #[id = "mode"]
    pub mode: EnumParam<Mode>,
    #[id = "genre"]
    pub genre: EnumParam<GenreChoice>,
    /// Name of the reference in the library to compare the tone with; `None` compares with the genre.
    #[persist = "reference"]
    pub reference: Arc<RwLock<Option<String>>>,
    /// A/B/C/D slots, saved with the project.
    #[persist = "snapshots"]
    pub snapshots: Arc<RwLock<Snapshots>>,
    /// UI zoom, saved with the project because host scaling is unreliable on Linux.
    #[persist = "ui-scale"]
    pub ui_scale: Arc<AtomicF32>,
}

impl Default for AnalyzerParams {
    fn default() -> Self {
        Self {
            mode: EnumParam::new("Mode", Mode::Master),
            genre: EnumParam::new("Genre", GenreChoice::Auto),
            reference: Arc::default(),
            snapshots: Arc::default(),
            ui_scale: Arc::new(AtomicF32::new(DEFAULT_UI_SCALE)),
        }
    }
}

impl AnalyzerParams {
    /// Sets the two parameters a preset chooses: what to judge and which genre to compare with.
    pub fn apply(&self, setter: &ParamSetter, preset: &Preset) {
        set(setter, &self.mode, preset.mode);
        set(setter, &self.genre, preset.genre);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::built_in;
    use polish_ui::testing::{DirectGui, assert_unique_param_ids};

    #[test]
    fn parameter_ids_are_unique() {
        assert_unique_param_ids(&AnalyzerParams::default());
    }

    #[test]
    fn presets_set_every_parameter() {
        for preset in built_in() {
            let params = AnalyzerParams::default();
            params.apply(&ParamSetter::new(&DirectGui), &preset);
            assert_eq!((params.mode.value(), params.genre.value()), (preset.mode, preset.genre), "{}", preset.name);
        }
    }
}
