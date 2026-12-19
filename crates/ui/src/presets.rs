//! Presets for every Polish plugin: the user's own as versioned JSON files (one folder per plugin), and
//! the header's preset bar (menu with built-ins and the user's presets, save, import, export).

use crate::header;
use crate::history::{self, ParamValues};
use crate::theme::{self, palette, size};
use crate::widgets::{self, toggle_button};
use egui::RichText;
use nice_plug::context::gui::GuiContext;
use nice_plug::prelude::Params;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const FORMAT: &str = "polish-preset";
/// Bump when the file layout changes; older versions stay readable, newer ones are refused.
const VERSION: u32 = 1;
pub const FILE_EXTENSION: &str = "json";
/// Real presets are a few kB; anything larger is not a preset and is refused before it is read.
const MAX_PRESET_BYTES: u64 = 1024 * 1024;
/// How many "Name (2)", "Name (3)"… an import tries before giving up.
const MAX_NAME_COPIES: usize = 99;
const MENU_WIDTH: f32 = 250.0;
const MENU_HEIGHT: f32 = 420.0;
const NAME_FIELD_WIDTH: f32 = 140.0;
const STATUS_MAX_WIDTH: f32 = 180.0;
/// Below this a cut message says nothing, so it is left out.
const STATUS_MIN_WIDTH: f32 = 60.0;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct PresetFile {
    pub format: String,
    pub version: u32,
    pub name: String,
    pub params: ParamValues,
}

impl PresetFile {
    pub fn new(name: &str, params: ParamValues) -> Self {
        Self { format: FORMAT.to_owned(), version: VERSION, name: name.to_owned(), params }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let file: Self = serde_json::from_str(text).map_err(|e| format!("not a Polish preset ({e})"))?;
        if file.format != FORMAT {
            return Err(format!("not a Polish preset (format \"{}\")", file.format));
        }
        if file.version > VERSION {
            return Err(format!("made by a newer Polish (preset version {}), please update", file.version));
        }
        Ok(file)
    }
}

/// One plugin's folder of user presets.
#[derive(Clone, Debug)]
pub struct PresetStore {
    directory: Option<PathBuf>,
}

impl PresetStore {
    /// `~/.local/share/polish/<subfolders…>`, e.g. `&["eq", "presets"]`.
    pub fn in_data_dir(subfolders: &[&str]) -> Self {
        let directory = directories::ProjectDirs::from("", "", "polish")
            .map(|dirs| subfolders.iter().fold(dirs.data_dir().to_path_buf(), |path, folder| path.join(folder)));
        Self { directory }
    }

    pub fn at(directory: PathBuf) -> Self {
        Self { directory: Some(directory) }
    }

    /// Saved preset names, sorted.
    pub fn list(&self) -> Vec<String> {
        let Some(Ok(files)) = self.directory.as_ref().map(std::fs::read_dir) else {
            return Vec::new();
        };
        let mut names: Vec<String> = files
            .filter_map(|file| file.ok().map(|file| file.path()))
            .filter(|path| path.extension().is_some_and(|extension| extension == FILE_EXTENSION))
            .filter_map(|path| path.file_stem().map(|stem| stem.to_string_lossy().into_owned()))
            .collect();
        names.sort();
        names
    }

    pub fn save(&self, name: &str, params: ParamValues) -> Result<(), String> {
        write(&self.path_for(name)?, &PresetFile::new(name, params))
    }

    pub fn load(&self, name: &str) -> Result<ParamValues, String> {
        Ok(read(&self.path_for(name)?)?.params)
    }

    /// Validates a preset file and copies it into this folder; returns its name and values. A name that
    /// is already taken gets " (2)", " (3)"…, so an import never replaces the user's own preset.
    pub fn import(&self, path: &Path) -> Result<(String, ParamValues), String> {
        let file = read(path)?;
        let name = self.free_name(&file.name)?;
        self.save(&name, file.params.clone())?;
        Ok((name, file.params))
    }

    fn free_name(&self, name: &str) -> Result<String, String> {
        let candidates = std::iter::once(name.to_owned()).chain((2..=MAX_NAME_COPIES).map(|copy| format!("{name} ({copy})")));
        for candidate in candidates {
            if !self.path_for(&candidate)?.exists() {
                return Ok(candidate);
            }
        }
        Err(format!("too many presets called \"{name}\""))
    }

    fn path_for(&self, name: &str) -> Result<PathBuf, String> {
        let stem = file_name(name);
        if stem.is_empty() {
            return Err("give the preset a name".to_owned());
        }
        self.directory
            .as_ref()
            .map(|directory| directory.join(format!("{stem}.{FILE_EXTENSION}")))
            .ok_or_else(|| "no home directory for presets".to_owned())
    }
}

fn export(path: &Path, name: &str, params: ParamValues) -> Result<(), String> {
    write(path, &PresetFile::new(name, params))
}

/// Keeps names usable as file names on every system.
fn file_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_alphanumeric() || " -_().".contains(c) { c } else { '_' }).collect();
    cleaned.trim().to_owned()
}

fn read(path: &Path) -> Result<PresetFile, String> {
    let size = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.len();
    if size > MAX_PRESET_BYTES {
        return Err(format!("{}: too big for a preset", path.display()));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    PresetFile::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn write(path: &Path, file: &PresetFile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(file).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// A built-in preset as the menu shows it. The plugin applies it when the bar reports it was chosen.
#[derive(Clone, Debug)]
pub struct BuiltIn {
    /// Heading it is listed under, e.g. "POP" or "GUITAR".
    pub group: String,
    /// Text in the menu.
    pub label: String,
    /// Text in the closed menu once chosen.
    pub name: String,
}

/// Results of file dialogs, which run on their own threads.
#[derive(Default)]
struct DialogResults {
    imported: Option<Result<(String, ParamValues), String>>,
    status: Option<String>,
}

/// The header's preset controls: menu, SAVE, IMPORT, EXPORT and a status line.
pub struct PresetBar {
    store: PresetStore,
    built_in: Vec<BuiltIn>,
    user: Vec<String>,
    current: String,
    /// Shown before any preset is chosen and after RESET.
    start_name: String,
    /// Name being typed while saving.
    naming: Option<String>,
    status: String,
    dialogs: Arc<Mutex<DialogResults>>,
}

impl PresetBar {
    /// `start_name` is shown before any preset is chosen (e.g. "Default").
    pub fn new(store: PresetStore, built_in: Vec<BuiltIn>, start_name: &str) -> Self {
        Self {
            user: store.list(),
            store,
            built_in,
            current: start_name.to_owned(),
            start_name: start_name.to_owned(),
            naming: None,
            status: String::new(),
            dialogs: Arc::default(),
        }
    }

    /// For plugins that explain what just happened (e.g. "Starting point loaded…").
    pub fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
    }

    /// Draws the bar; user presets load directly. Returns the index into `built_in` of a built-in preset
    /// the user just chose, for the plugin to apply.
    pub fn show(&mut self, ui: &mut egui::Ui, params: &impl Params, gui: &GuiContext) -> Option<usize> {
        self.collect_dialog_results(params, gui);
        ui.label(RichText::new("PRESET").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
        let chosen = self.menu(ui, params, gui);

        if let Some(name) = self.naming.as_mut() {
            let field = ui.add(egui::TextEdit::singleline(name).desired_width(NAME_FIELD_WIDTH).hint_text("Preset name"));
            let confirmed = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if confirmed || toggle_button(ui, "OK", true, palette::ACCENT, true).clicked() {
                let name = name.trim().to_owned();
                self.naming = None;
                self.status = match self.store.save(&name, history::capture(params)) {
                    Ok(()) => {
                        self.current = name.clone();
                        self.user = self.store.list();
                        format!("Saved {name}")
                    }
                    Err(error) => error,
                };
            }
            if toggle_button(ui, "CANCEL", false, palette::TEXT, true).clicked() {
                self.naming = None;
            }
        } else {
            if toggle_button(ui, "SAVE", false, palette::TEXT, true).on_hover_text("Save the current settings as your own preset").clicked() {
                self.naming = Some(if self.user.contains(&self.current) { self.current.clone() } else { String::new() });
            }
            if toggle_button(ui, "IMPORT", false, palette::TEXT, true).on_hover_text("Load a preset file someone shared").clicked() {
                self.import();
            }
            if toggle_button(ui, "EXPORT", false, palette::TEXT, true).on_hover_text("Write the current settings to a file to share").clicked() {
                self.export(params);
            }
            if toggle_button(ui, "RESET", false, palette::TEXT, true)
                .on_hover_text("Set every control back to its default. UNDO brings your settings back")
                .clicked()
            {
                history::restore(params, gui, &history::defaults(params));
                self.current = self.start_name.clone();
                self.status = "Reset to defaults".to_owned();
            }
        }
        // Capped, and never into SCALE's room, so a long message (an error with a file path) can't push
        // SCALE off the header; it is cut with "…" and shown whole on hover.
        let status_width = STATUS_MAX_WIDTH.min(ui.available_width() - header::SCALE_PICKER_WIDTH);
        if !self.status.is_empty() && status_width >= STATUS_MIN_WIDTH {
            ui.allocate_ui(egui::vec2(status_width, ui.available_height()), |ui| {
                ui.set_max_width(status_width);
                widgets::status_line(ui, &self.status, palette::TEXT_DIM);
            });
        }
        chosen
    }

    fn menu(&mut self, ui: &mut egui::Ui, params: &impl Params, gui: &GuiContext) -> Option<usize> {
        let mut chosen_user = None;
        let mut chosen_built_in = None;
        egui::ComboBox::from_id_salt("preset-menu")
            .width(MENU_WIDTH)
            .height(MENU_HEIGHT)
            .selected_text(RichText::new(&self.current).font(theme::bold(size::BODY)))
            .show_ui(ui, |ui| {
                if !self.user.is_empty() {
                    group_heading(ui, "YOUR PRESETS");
                    for name in &self.user {
                        if ui.selectable_label(*name == self.current, name).clicked() {
                            chosen_user = Some(name.clone());
                        }
                    }
                }
                let mut previous_group = None;
                for (index, preset) in self.built_in.iter().enumerate() {
                    if previous_group != Some(&preset.group) {
                        previous_group = Some(&preset.group);
                        group_heading(ui, &preset.group.to_uppercase());
                    }
                    if ui.selectable_label(preset.name == self.current, format!("  {}", preset.label)).clicked() {
                        chosen_built_in = Some(index);
                    }
                }
            });

        if let Some(name) = chosen_user {
            self.status = match self.store.load(&name) {
                Ok(values) => {
                    history::restore(params, gui, &values);
                    self.current = name;
                    String::new()
                }
                Err(error) => error,
            };
        }
        if let Some(index) = chosen_built_in {
            self.current = self.built_in[index].name.clone();
            self.status.clear();
        }
        chosen_built_in
    }

    fn import(&mut self) {
        let dialogs = self.dialogs.clone();
        let store = self.store.clone();
        std::thread::spawn(move || {
            let Some(path) = rfd::FileDialog::new()
                .set_title("Import a Polish preset")
                .add_filter("Polish preset", &[FILE_EXTENSION])
                .pick_file()
            else {
                return;
            };
            dialogs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).imported = Some(store.import(&path));
        });
    }

    fn export(&mut self, params: &impl Params) {
        let values = history::capture(params);
        let name = self.current.clone();
        let dialogs = self.dialogs.clone();
        std::thread::spawn(move || {
            let Some(path) = rfd::FileDialog::new()
                .set_title("Export preset")
                .add_filter("Polish preset", &[FILE_EXTENSION])
                .set_file_name(format!("{name}.{FILE_EXTENSION}"))
                .save_file()
            else {
                return;
            };
            let status = match export(&path, &name, values) {
                Ok(()) => format!("Exported to {}", path.display()),
                Err(error) => error,
            };
            dialogs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).status = Some(status);
        });
    }

    /// Applies an imported preset on the GUI thread, where parameters can be set.
    fn collect_dialog_results(&mut self, params: &impl Params, gui: &GuiContext) {
        let mut dialogs = self.dialogs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(status) = dialogs.status.take() {
            self.status = status;
        }
        match dialogs.imported.take() {
            Some(Ok((name, values))) => {
                history::restore(params, gui, &values);
                self.user = self.store.list();
                self.status = format!("Imported {name}");
                self.current = name;
            }
            Some(Err(error)) => self.status = error,
            None => {}
        }
    }
}

fn group_heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).font(theme::bold(size::SMALL)).color(palette::TEXT_DIM));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values() -> ParamValues {
        ParamValues::from([("max_gain".to_owned(), 0.25), ("output_gain".to_owned(), 0.5)])
    }

    fn temporary_store(test: &str) -> PresetStore {
        PresetStore::at(std::env::temp_dir().join(format!("polish-presets-{test}-{}", std::process::id())))
    }

    #[test]
    fn exported_file_imports_back_identically() {
        let store = temporary_store("import");
        let path = std::env::temp_dir().join(format!("polish-preset-test-{}.json", std::process::id()));
        export(&path, "My master", values()).unwrap();
        assert_eq!(store.import(&path).unwrap(), ("My master".to_owned(), values()));
        assert_eq!(store.list(), ["My master"]);
        assert_eq!(store.load("My master").unwrap(), values());
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir_all(store.directory.unwrap()).unwrap();
    }

    #[test]
    fn import_keeps_an_existing_preset_with_the_same_name() {
        let store = temporary_store("import-twice");
        let path = std::env::temp_dir().join(format!("polish-preset-twice-{}.json", std::process::id()));
        store.save("My master", ParamValues::new()).unwrap();
        export(&path, "My master", values()).unwrap();
        assert_eq!(store.import(&path).unwrap().0, "My master (2)");
        assert_eq!(store.load("My master").unwrap(), ParamValues::new());
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir_all(store.directory.unwrap()).unwrap();
    }

    #[test]
    fn oversized_files_are_refused_unread() {
        let path = std::env::temp_dir().join(format!("polish-preset-huge-{}.json", std::process::id()));
        std::fs::write(&path, vec![b' '; MAX_PRESET_BYTES as usize + 1]).unwrap();
        assert!(read(&path).unwrap_err().contains("too big"));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn foreign_and_future_files_are_refused() {
        assert!(PresetFile::parse("{}").is_err());
        let mut other = PresetFile::new("x", values());
        other.format = "someone-else".to_owned();
        assert!(PresetFile::parse(&serde_json::to_string(&other).unwrap()).is_err());
        let mut future = PresetFile::new("x", values());
        future.version = VERSION + 1;
        let error = PresetFile::parse(&serde_json::to_string(&future).unwrap()).unwrap_err();
        assert!(error.contains("newer"), "{error}");
    }

    #[test]
    fn names_become_safe_file_names() {
        assert_eq!(file_name("Rock / loud: v2"), "Rock _ loud_ v2");
        assert!(temporary_store("names").path_for("   ").is_err());
    }
}
