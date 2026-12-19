//! Polish Mastering's presets in the shared preset bar: built-in genre presets, applied through the
//! assistant's chain writer; user presets live in `~/.local/share/polish/presets/`.

use crate::MasteringParams;
use nice_plug::context::gui::GuiContext;
use polish_dsp::presets::{self, Preset};
use polish_ui::presets::{BuiltIn, PresetStore};

const NO_PRESET: &str = "Default";

pub struct PresetBar {
    built_in: Vec<Preset>,
    bar: polish_ui::presets::PresetBar,
}

impl Default for PresetBar {
    fn default() -> Self {
        let built_in = presets::built_in();
        let menu = built_in
            .iter()
            .map(|preset| BuiltIn { group: preset.genre.target().name.to_owned(), label: preset.flavor.label().to_owned(), name: preset.name() })
            .collect();
        // Mastering predates the per-plugin folders; keeping its folder keeps users' saved presets.
        let store = PresetStore::in_data_dir(&["presets"]);
        Self { built_in, bar: polish_ui::presets::PresetBar::new(store, menu, NO_PRESET) }
    }
}

impl PresetBar {
    pub fn show(&mut self, ui: &mut egui::Ui, params: &MasteringParams, gui: &GuiContext) {
        if let Some(index) = self.bar.show(ui, params, gui) {
            params.apply(&gui.param_setter(), &self.built_in[index].settings);
        }
    }
}
