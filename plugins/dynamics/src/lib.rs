mod analysis;
pub mod assistant;
pub mod dsp;
mod editor;
mod params;
pub mod presets;

use analysis::{AnalysisThread, Shared, Taps};
use dsp::{Engine, Readings};
use editor::DynamicsEditor;
use nice_plug::prelude::*;
use nice_plug_egui::{EguiEditor, EguiEditorState, EguiNiceSettings, RepaintNotifier, create_egui_editor};
pub use params::DynamicsParams;
use polish_dsp::bypass::DelayedLevelMatch;
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub struct PolishDynamics {
    params: Arc<DynamicsParams>,
    editor_state: Arc<EguiEditorState>,
    shared: Arc<Shared>,
    engine: Option<Engine>,
    taps: Option<Taps>,
    bypass: Option<DelayedLevelMatch>,
    /// Held only so the thread lives as long as the plugin is active.
    _analysis_thread: Option<AnalysisThread>,
}

impl Default for PolishDynamics {
    fn default() -> Self {
        Self {
            params: Arc::new(DynamicsParams::default()),
            editor_state: EguiEditorState::from_size(editor::DEFAULT_WINDOW_SIZE, 1.0),
            shared: Arc::default(),
            engine: None,
            taps: None,
            bypass: None,
            _analysis_thread: None,
        }
    }
}

/// Largest values of one buffer, handed to the GUI's history once per buffer.
#[derive(Default)]
struct BufferPeaks {
    input: f32,
    output: f32,
    readings: Readings,
}

impl BufferPeaks {
    fn add(&mut self, input: [f32; 2], output: [f32; 2], readings: Readings) {
        self.input = self.input.max(input[0].abs()).max(input[1].abs());
        self.output = self.output.max(output[0].abs()).max(output[1].abs());
        let r = &mut self.readings;
        r.compressor_db = r.compressor_db.max(readings.compressor_db);
        r.gate_db = r.gate_db.max(readings.gate_db);
        r.gate_open |= readings.gate_open;
        if readings.shaper_db.abs() > r.shaper_db.abs() {
            r.shaper_db = readings.shaper_db;
        }
    }

    fn publish(&self, shared: &Shared) {
        let peaks = &shared.peaks;
        peaks.input.fetch_max(self.input, Ordering::Relaxed);
        peaks.output.fetch_max(self.output, Ordering::Relaxed);
        peaks.compressor_db.fetch_max(self.readings.compressor_db as f32, Ordering::Relaxed);
        peaks.gate_db.fetch_max(self.readings.gate_db as f32, Ordering::Relaxed);
        if self.readings.gate_open {
            peaks.gate_open.store(true, Ordering::Relaxed);
        }
        let shaper = self.readings.shaper_db as f32;
        if shaper.abs() > peaks.shaper_db.load(Ordering::Relaxed).abs() {
            peaks.shaper_db.store(shaper, Ordering::Relaxed);
        }
    }
}

impl Plugin for PolishDynamics {
    const NAME: &'static str = "Polish Dynamics";
    const VENDOR: &'static str = "Polish";
    const URL: &'static str = env!("CARGO_PKG_REPOSITORY");
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: NonZeroU32::new(2),
        main_output_channels: NonZeroU32::new(2),
        aux_input_ports: &[new_nonzero_u32(2)],
        names: PortNames { aux_inputs: &["Sidechain"], ..PortNames::const_default() },
        ..AudioIOLayout::const_default()
    }];

    const SAMPLE_ACCURATE_AUTOMATION: bool = false;

    type Editor = EguiEditor<polish_ui::editor::Editor<DynamicsEditor>>;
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
            polish_ui::editor::Editor::new(DynamicsEditor::new(self.params.clone(), self.shared.clone())),
        )
    }

    fn activate(&mut self, _layout: &AudioIOLayout, buffer_config: &BufferConfig, context: &mut impl ActivateContext<Self>) -> bool {
        let rate = buffer_config.sample_rate as f64;
        let engine = Engine::new(rate);
        let latency = engine.latency();
        // Drop (and join) any previous thread before starting one at the new rate.
        self._analysis_thread = None;
        let (taps, thread) = analysis::start(buffer_config.sample_rate, self.params.clone(), self.shared.clone());
        self.engine = Some(engine);
        self.taps = Some(taps);
        self._analysis_thread = Some(thread);
        self.bypass = Some(DelayedLevelMatch::new(rate, latency));
        context.set_latency_samples(latency as u32);
        true
    }

    fn process(&mut self, buffer: &mut Buffer, aux: &mut AuxiliaryBuffers, _context: &mut impl ProcessContext<Self>) -> ProcessStatus {
        polish_dsp::sanitize(buffer.as_slice());
        aux.inputs.iter_mut().for_each(|input| polish_dsp::sanitize(input.as_slice()));
        let (Some(engine), Some(taps), Some(bypass_matcher)) = (self.engine.as_mut(), self.taps.as_mut(), self.bypass.as_mut()) else {
            return ProcessStatus::Normal;
        };
        let settings = self.params.settings();
        let bypass = self.shared.bypass.load(Ordering::Relaxed);
        let sidechain: Option<(&[f32], &[f32])> = aux.inputs.first_mut().and_then(|input| match input.as_slice_immutable() {
            [left, right] => Some((&**left, &**right)),
            _ => None,
        });
        let sidechain_active = sidechain.is_some_and(|(left, right)| left.iter().chain(right.iter()).any(|x| *x != 0.0));
        self.shared.sidechain_active.store(sidechain_active, Ordering::Relaxed);
        let [left, right] = buffer.as_slice() else {
            return ProcessStatus::Normal;
        };
        let mut peaks = BufferPeaks::default();
        for (index, (left, right)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
            let input = [*left, *right];
            let key = sidechain.map(|(l, r)| [l[index] as f64, r[index] as f64]);
            let (output, readings) = engine.process([input[0] as f64, input[1] as f64], key, &settings);
            let output = [output[0] as f32, output[1] as f32];
            taps.push(input, output);
            peaks.add(input, output, readings);
            let matched_dry = bypass_matcher.process(input, output);
            [*left, *right] = if bypass { matched_dry } else { output };
        }
        peaks.publish(&self.shared);
        self.shared.bypass_gain_db.store(bypass_matcher.gain_db() as f32, Ordering::Relaxed);
        ProcessStatus::Normal
    }
}

impl ClapPlugin for PolishDynamics {
    const CLAP_ID: &'static str = "audio.polish.dynamics";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Compressor, gate and drum transient shaper");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Compressor, ClapFeature::Gate, ClapFeature::TransientShaper];
}

impl Vst3Plugin for PolishDynamics {
    const VST3_CLASS_ID: [u8; 16] = *b"PolishDynamics01";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Dynamics];
}

nice_export_clap!(PolishDynamics);
nice_export_vst3!(PolishDynamics);
