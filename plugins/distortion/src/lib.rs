mod analysis;
pub mod dsp;
mod editor;
mod params;
pub mod presets;

use analysis::{AnalysisThread, Shared, Taps};
use dsp::cabinet::ImpulseResponse;
use polish_dsp::bypass::DelayedLevelMatch;
use dsp::{Engine, LATENCY_SAMPLES};
use editor::DistortionEditor;
use nice_plug::prelude::*;
use nice_plug_egui::{EguiEditor, EguiEditorState, EguiNiceSettings, RepaintNotifier, create_egui_editor};
pub use params::DistortionParams;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// Until `activate` gives the host's rate.
const DEFAULT_SAMPLE_RATE: f64 = 48_000.0;

pub struct PolishDistortion {
    params: Arc<DistortionParams>,
    editor_state: Arc<EguiEditorState>,
    shared: Arc<Shared>,
    engine: Option<Engine>,
    taps: Option<Taps>,
    bypass: DelayedLevelMatch,
    offline: bool,
    /// Held only so the thread lives as long as the plugin is active.
    _analysis_thread: Option<AnalysisThread>,
}

impl Default for PolishDistortion {
    fn default() -> Self {
        Self {
            params: Arc::new(DistortionParams::default()),
            editor_state: EguiEditorState::from_size(editor::DEFAULT_WINDOW_SIZE, 1.0),
            shared: Arc::default(),
            engine: None,
            taps: None,
            bypass: DelayedLevelMatch::new(DEFAULT_SAMPLE_RATE, LATENCY_SAMPLES),
            offline: false,
            _analysis_thread: None,
        }
    }
}

impl Plugin for PolishDistortion {
    const NAME: &'static str = "Polish Distortion";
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

    type Editor = EguiEditor<polish_ui::editor::Editor<DistortionEditor>>;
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
            polish_ui::editor::Editor::new(DistortionEditor::new(self.params.clone(), self.shared.clone())),
        )
    }

    fn activate(&mut self, _layout: &AudioIOLayout, buffer_config: &BufferConfig, context: &mut impl ActivateContext<Self>) -> bool {
        let rate = buffer_config.sample_rate as f64;
        self.offline = buffer_config.process_mode == ProcessMode::Offline;
        self.shared.sample_rate.store(buffer_config.sample_rate, Ordering::Relaxed);
        let mut engine = Engine::new(rate);
        let path = self.params.impulse_path.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        if !path.is_empty() {
            let loaded = ImpulseResponse::load(Path::new(&path), rate);
            *self.shared.impulse_status.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = match &loaded {
                Ok(_) => String::new(),
                Err(error) => error.clone(),
            };
            let impulse = loaded.ok();
            *self.shared.impulse.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = impulse.as_ref().map(|ir| (ir.name.clone(), ir.samples.clone()));
            engine.replace_impulse(impulse);
        }
        // Drop (and join) any previous thread before measuring and starting one at the new rate.
        self._analysis_thread = None;
        analysis::measure_now(&self.params.settings(self.offline), &self.shared, rate);
        let (taps, thread) = analysis::start(buffer_config.sample_rate, self.offline, self.params.clone(), self.shared.clone());
        self.engine = Some(engine);
        self.taps = Some(taps);
        self._analysis_thread = Some(thread);
        self.bypass = DelayedLevelMatch::new(rate, LATENCY_SAMPLES);
        context.set_latency_samples(LATENCY_SAMPLES as u32);
        true
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, _context: &mut impl ProcessContext<Self>) -> ProcessStatus {
        polish_dsp::sanitize(buffer.as_slice());
        let (Some(engine), Some(taps)) = (self.engine.as_mut(), self.taps.as_mut()) else {
            return ProcessStatus::Normal;
        };
        if let Ok(mut inbox) = self.shared.impulse_inbox.try_lock()
            && let Some(impulse) = inbox.pending.take()
        {
            inbox.retired = engine.replace_impulse(impulse);
        }
        let settings = self.params.settings(self.offline);
        engine.set_trim(self.shared.trim.load());
        let [left, right] = buffer.as_slice() else {
            return ProcessStatus::Normal;
        };
        // Keep the input: the engine works in place and the bypass needs the dry signal.
        const CHUNK: usize = 256;
        let bypass = self.shared.bypass.load(Ordering::Relaxed);
        for (left, right) in left.chunks_mut(CHUNK).zip(right.chunks_mut(CHUNK)) {
            let dry: [[f32; 2]; CHUNK] = std::array::from_fn(|i| [left.get(i).copied().unwrap_or(0.0), right.get(i).copied().unwrap_or(0.0)]);
            engine.process(left, right, &settings);
            for (index, (left, right)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
                let processed = [*left, *right];
                taps.push(dry[index], processed);
                let matched_dry = self.bypass.process(dry[index], processed);
                if bypass {
                    [*left, *right] = matched_dry;
                }
            }
        }
        let gain_db = self.bypass.gain_db();
        self.shared.bypass_gain_db.store(gain_db as f32, Ordering::Relaxed);
        ProcessStatus::Normal
    }
}

impl ClapPlugin for PolishDistortion {
    const CLAP_ID: &'static str = "audio.polish.distortion";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Distortion for guitar, bass and vocals, with amp and cabinet");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Distortion];
}

impl Vst3Plugin for PolishDistortion {
    const VST3_CLASS_ID: [u8; 16] = *b"PolishDistortn01";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Distortion];
}

nice_export_clap!(PolishDistortion);
nice_export_vst3!(PolishDistortion);
