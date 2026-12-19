mod analysis;
pub mod assistant;
pub mod dsp;
mod editor;
mod params;
pub mod presets;

use analysis::{AnalysisThread, Shared, Taps};
use dsp::{Engine, LATENCY_SAMPLES};
use editor::ModulationEditor;
use nice_plug::prelude::*;
use nice_plug_egui::{EguiEditor, EguiEditorState, EguiNiceSettings, RepaintNotifier, create_egui_editor};
pub use params::ModulationParams;
use polish_dsp::bypass::LevelMatch;
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub struct PolishModulation {
    params: Arc<ModulationParams>,
    editor_state: Arc<EguiEditorState>,
    shared: Arc<Shared>,
    engine: Option<Engine>,
    taps: Option<Taps>,
    /// Latency is 0, so the bypass needs no dry delay.
    bypass: LevelMatch,
    /// Held only so the thread lives as long as the plugin is active.
    _analysis_thread: Option<AnalysisThread>,
}

impl Default for PolishModulation {
    fn default() -> Self {
        Self {
            params: Arc::new(ModulationParams::default()),
            editor_state: EguiEditorState::from_size(editor::DEFAULT_WINDOW_SIZE, 1.0),
            shared: Arc::default(),
            engine: None,
            taps: None,
            bypass: LevelMatch::new(48_000.0),
            _analysis_thread: None,
        }
    }
}

impl Plugin for PolishModulation {
    const NAME: &'static str = "Polish Modulation";
    const VENDOR: &'static str = "Polish";
    const URL: &'static str = env!("CARGO_PKG_REPOSITORY");
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: NonZeroU32::new(2),
        main_output_channels: NonZeroU32::new(2),
        ..AudioIOLayout::const_default()
    }];

    const SAMPLE_ACCURATE_AUTOMATION: bool = false;

    type Editor = EguiEditor<polish_ui::editor::Editor<ModulationEditor>>;
    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Self::Editor> {
        let resize_hint = ResizeHint::resizable().with_min_logical_size(polish_ui::window::smallest_window(editor::DEFAULT_WINDOW_SIZE));
        create_egui_editor(
            self.editor_state.clone(),
            RepaintNotifier::new(),
            EguiNiceSettings::new().with_resize_hint(resize_hint),
            polish_ui::editor::Editor::new(ModulationEditor::new(self.params.clone(), self.shared.clone())),
        )
    }

    fn activate(&mut self, _layout: &AudioIOLayout, buffer_config: &BufferConfig, context: &mut impl ActivateContext<Self>) -> bool {
        let rate = buffer_config.sample_rate as f64;
        // Drop (and join) any previous thread before measuring and starting one at the new rate.
        self._analysis_thread = None;
        analysis::measure_now(&self.params.settings(), &self.shared);
        let (taps, thread) = analysis::start(buffer_config.sample_rate, self.params.clone(), self.shared.clone());
        self.engine = Some(Engine::new(rate));
        self.taps = Some(taps);
        self._analysis_thread = Some(thread);
        self.bypass = LevelMatch::new(rate);
        self.shared.sample_rate.store(buffer_config.sample_rate, Ordering::Relaxed);
        context.set_latency_samples(LATENCY_SAMPLES as u32);
        true
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, _context: &mut impl ProcessContext<Self>) -> ProcessStatus {
        polish_dsp::sanitize(buffer.as_slice());
        let (Some(engine), Some(taps)) = (self.engine.as_mut(), self.taps.as_mut()) else {
            return ProcessStatus::Normal;
        };
        let settings = self.params.settings();
        let bypass = self.shared.bypass.load(Ordering::Relaxed);
        let [left, right] = buffer.as_slice() else {
            return ProcessStatus::Normal;
        };
        for (left, right) in left.iter_mut().zip(right.iter_mut()) {
            let input = [*left, *right];
            let output = engine.process([input[0] as f64, input[1] as f64], &settings).map(|x| x as f32);
            taps.push(input, output);
            let matched_dry = self.bypass.process(input, output);
            [*left, *right] = if bypass { matched_dry } else { output };
        }
        self.shared.publish_lfos(engine.lfos());
        self.shared.bypass_gain_db.store(self.bypass.gain_db() as f32, Ordering::Relaxed);
        ProcessStatus::Normal
    }
}

impl ClapPlugin for PolishModulation {
    const CLAP_ID: &'static str = "audio.polish.modulation";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Chorus, flanger and phaser");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Chorus, ClapFeature::Flanger, ClapFeature::Phaser];
}

impl Vst3Plugin for PolishModulation {
    const VST3_CLASS_ID: [u8; 16] = *b"PolishModulate01";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Modulation];
}

nice_export_clap!(PolishModulation);
nice_export_vst3!(PolishModulation);
