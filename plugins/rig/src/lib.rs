mod analysis;
pub mod dsp;
mod editor;
mod params;
pub mod presets;

use analysis::{AnalysisThread, Shared, Taps};
use dsp::{Engine, LATENCY_SAMPLES};
use editor::RigEditor;
use nice_plug::prelude::*;
use nice_plug_egui::{EguiEditor, EguiEditorState, EguiNiceSettings, RepaintNotifier, create_egui_editor};
pub use params::RigParams;
use polish_dsp::bypass::DelayedLevelMatch;
use polish_dsp::impulse::ImpulseResponse;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// Until `activate` gives the host's rate.
const DEFAULT_SAMPLE_RATE: f64 = 48_000.0;
/// Settings are read and filters retuned once per this many samples (0.67 ms at 48 kHz).
const CONTROL_BLOCK: usize = 32;

pub struct PolishRig {
    params: Arc<RigParams>,
    editor_state: Arc<EguiEditorState>,
    shared: Arc<Shared>,
    engine: Option<Box<Engine>>,
    taps: Option<Taps>,
    bypass: DelayedLevelMatch,
    /// Held only so the thread lives as long as the plugin is active.
    _analysis_thread: Option<AnalysisThread>,
}

impl Default for PolishRig {
    fn default() -> Self {
        Self {
            params: Arc::new(RigParams::default()),
            editor_state: EguiEditorState::from_size(editor::DEFAULT_WINDOW_SIZE, 1.0),
            shared: Arc::default(),
            engine: None,
            taps: None,
            bypass: DelayedLevelMatch::new(DEFAULT_SAMPLE_RATE, LATENCY_SAMPLES),
            _analysis_thread: None,
        }
    }
}

impl Plugin for PolishRig {
    const NAME: &'static str = "Polish Rig";
    const VENDOR: &'static str = "Polish";
    const URL: &'static str = env!("CARGO_PKG_REPOSITORY");
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[
        AudioIOLayout { main_input_channels: NonZeroU32::new(2), main_output_channels: NonZeroU32::new(2), ..AudioIOLayout::const_default() },
        // A mono guitar track: the board sums to mono anyway until the stereo effects, which then fold back.
        AudioIOLayout { main_input_channels: NonZeroU32::new(1), main_output_channels: NonZeroU32::new(1), ..AudioIOLayout::const_default() },
    ];

    const SAMPLE_ACCURATE_AUTOMATION: bool = false;

    type Editor = EguiEditor<polish_ui::editor::Editor<RigEditor>>;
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
            polish_ui::editor::Editor::new(RigEditor::new(self.params.clone(), self.shared.clone())),
        )
    }

    fn activate(&mut self, _layout: &AudioIOLayout, buffer_config: &BufferConfig, context: &mut impl ActivateContext<Self>) -> bool {
        let rate = buffer_config.sample_rate as f64;
        // Drop (and join) any previous thread before starting one at the new rate.
        self._analysis_thread = None;
        let (taps, thread) = analysis::start(buffer_config.sample_rate, self.shared.clone());
        let mut engine = Box::new(Engine::new(rate));
        engine.configure(&self.params.settings());
        engine.replace_impulse(self.load_impulse(rate));
        self.engine = Some(engine);
        self.taps = Some(taps);
        self._analysis_thread = Some(thread);
        self.bypass = DelayedLevelMatch::new(rate, LATENCY_SAMPLES);
        self.shared.sample_rate.store(buffer_config.sample_rate, Ordering::Relaxed);
        context.set_latency_samples(LATENCY_SAMPLES as u32);
        true
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, _context: &mut impl ProcessContext<Self>) -> ProcessStatus {
        polish_dsp::sanitize(buffer.as_slice());
        let (Some(engine), Some(taps)) = (self.engine.as_mut(), self.taps.as_mut()) else {
            return ProcessStatus::Normal;
        };
        // A new IR from the editor: swap it in and hand the old one back to be freed off this thread.
        if let Ok(mut inbox) = self.shared.impulse_inbox.try_lock()
            && let Some(impulse) = inbox.pending.take()
        {
            inbox.retired = engine.replace_impulse(impulse);
        }
        let settings = self.params.settings();
        let bypass = self.shared.bypass.load(Ordering::Relaxed);
        let channels = buffer.as_slice();
        let stereo = channels.len() >= 2;
        let samples = channels.first().map_or(0, |channel| channel.len());
        for start in (0..samples).step_by(CONTROL_BLOCK) {
            engine.configure(&settings);
            let end = (start + CONTROL_BLOCK).min(samples);
            // Keep the input: the engine works in place and the bypass and meters need the dry signal.
            let mut inputs = [[0.0f32; 2]; CONTROL_BLOCK];
            for (input, index) in inputs.iter_mut().zip(start..end) {
                *input = if stereo { [channels[0][index], channels[1][index]] } else { [channels[0][index]; 2] };
            }
            let mut frames: [[f64; 2]; CONTROL_BLOCK] = std::array::from_fn(|i| inputs[i].map(f64::from));
            engine.process_chunk(&mut frames[..end - start], &settings);
            for (offset, index) in (start..end).enumerate() {
                let input = inputs[offset];
                let output = frames[offset].map(|x| x as f32);
                taps.push(input, output);
                let matched_dry = self.bypass.process(input, output);
                let result = if bypass { matched_dry } else { output };
                if stereo {
                    channels[0][index] = result[0];
                    channels[1][index] = result[1];
                } else {
                    channels[0][index] = 0.5 * (result[0] + result[1]);
                }
            }
        }
        self.shared.bypass_gain_db.store(self.bypass.gain_db() as f32, Ordering::Relaxed);
        ProcessStatus::Normal
    }
}

impl PolishRig {
    /// The saved IR, read again from its file at this rate. The samples kept in memory were resampled to the
    /// previous rate, so reusing them after a rate change would play the IR at the wrong speed.
    fn load_impulse(&self, rate: f64) -> Option<ImpulseResponse> {
        let path = self.params.impulse_path.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        if path.is_empty() {
            *self.shared.impulse.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            return None;
        }
        let loaded = ImpulseResponse::load(Path::new(&path), rate);
        *self.shared.impulse_status.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = loaded.as_ref().err().cloned().unwrap_or_default();
        let impulse = loaded.ok();
        *self.shared.impulse.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = impulse.as_ref().map(|ir| (ir.name.clone(), ir.samples.clone()));
        impulse
    }
}

impl ClapPlugin for PolishRig {
    const CLAP_ID: &'static str = "audio.polish.rig";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Guitar amps, cabinets and pedals on one pedalboard");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Mono, ClapFeature::Distortion];
}

impl Vst3Plugin for PolishRig {
    const VST3_CLASS_ID: [u8; 16] = *b"PolishRigBoard01";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Distortion];
}

nice_export_clap!(PolishRig);
nice_export_vst3!(PolishRig);
