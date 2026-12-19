mod analysis;
mod assistant;
pub mod dsp;
mod editor;
mod params;
pub mod presets;

use analysis::{AnalysisThread, Shared, Taps};
use dsp::{Chain, DEFAULT_TEMPO_BPM, latency_samples};
use editor::VocalEditor;
use nice_plug::prelude::*;
use nice_plug_egui::{EguiEditor, EguiEditorState, EguiNiceSettings, RepaintNotifier, create_egui_editor};
pub use params::VocalParams;
use polish_dsp::bypass::DelayedLevelMatch;
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// Until `activate` gives the host's rate.
const DEFAULT_SAMPLE_RATE: f64 = 48_000.0;

pub struct PolishVocal {
    params: Arc<VocalParams>,
    editor_state: Arc<EguiEditorState>,
    shared: Arc<Shared>,
    chain: Option<Chain>,
    taps: Option<Taps>,
    bypass: DelayedLevelMatch,
    rate: f64,
    latency: usize,
    learning: bool,
    /// Held only so the thread lives as long as the plugin is active.
    _analysis_thread: Option<AnalysisThread>,
}

impl Default for PolishVocal {
    fn default() -> Self {
        Self {
            params: Arc::new(VocalParams::default()),
            editor_state: EguiEditorState::from_size(editor::DEFAULT_WINDOW_SIZE, 1.0),
            shared: Arc::default(),
            chain: None,
            taps: None,
            bypass: DelayedLevelMatch::new(DEFAULT_SAMPLE_RATE, 0),
            rate: 0.0,
            latency: 0,
            learning: false,
            _analysis_thread: None,
        }
    }
}

impl Plugin for PolishVocal {
    const NAME: &'static str = "Polish Vocal";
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

    type Editor = EguiEditor<polish_ui::editor::Editor<VocalEditor>>;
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
            polish_ui::editor::Editor::new(VocalEditor::new(self.params.clone(), self.shared.clone())),
        )
    }

    fn activate(&mut self, _layout: &AudioIOLayout, buffer_config: &BufferConfig, context: &mut impl ActivateContext<Self>) -> bool {
        let rate = buffer_config.sample_rate as f64;
        // Drop (and join) any previous thread before starting one at the new rate.
        self._analysis_thread = None;
        let (taps, thread) = analysis::start(buffer_config.sample_rate, self.params.clone(), self.shared.clone());
        let mut chain = Chain::new(rate);
        chain.noise().set_learned_profile(&self.params.noise_profile.read().unwrap_or_else(std::sync::PoisonError::into_inner));
        let bins = chain.noise().bins();
        *self.shared.learned_profile.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Vec::with_capacity(bins);
        *self.shared.pitch_trace.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Vec::with_capacity(2 * dsp::pitch::TRACE_CAPACITY);
        self.chain = Some(chain);
        self.taps = Some(taps);
        self._analysis_thread = Some(thread);
        self.bypass = DelayedLevelMatch::new(rate, latency_samples(rate, false));
        self.rate = rate;
        self.learning = false;
        self.latency = latency_samples(rate, self.params.recording.value());
        self.bypass.set_latency(self.latency);
        context.set_latency_samples(self.latency as u32);
        self.shared.latency_ms.store((self.latency as f64 / rate * 1e3) as f32, Ordering::Relaxed);
        true
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, context: &mut impl ProcessContext<Self>) -> ProcessStatus {
        polish_dsp::sanitize(buffer.as_slice());
        let (Some(chain), Some(taps)) = (self.chain.as_mut(), self.taps.as_mut()) else {
            return ProcessStatus::Normal;
        };
        let settings = self.params.settings();
        let tempo = context.transport().tempo.unwrap_or(DEFAULT_TEMPO_BPM);
        chain.configure(&settings, tempo);
        // RECORDING switches the latency; nice-plug only tells the host when the value changes
        // (CLAP: latency `changed`, VST3: restartComponent(kLatencyChanged)).
        let latency = latency_samples(self.rate, settings.recording);
        if latency != self.latency {
            self.latency = latency;
            self.bypass.set_latency(latency);
            context.set_latency_samples(latency as u32);
            self.shared.latency_ms.store((latency as f64 / self.rate * 1e3) as f32, Ordering::Relaxed);
        }
        hand_over_learning(chain, &self.shared, &mut self.learning);
        let [left, right] = buffer.as_slice() else {
            return ProcessStatus::Normal;
        };
        let bypass = self.shared.bypass.load(Ordering::Relaxed);
        for (left, right) in left.iter_mut().zip(right.iter_mut()) {
            let dry = [*left, *right];
            let processed = chain.process_frame([*left as f64, *right as f64], &settings).map(|x| x as f32);
            taps.push(dry, processed);
            let matched_dry = self.bypass.process(dry, processed);
            [*left, *right] = if bypass { matched_dry } else { processed };
        }
        hand_over_pitch_trace(chain, &self.shared);
        let activity = chain.take_activity();
        for (slot, value) in self.shared.activity.iter().zip(activity) {
            slot.fetch_max(value, Ordering::Relaxed);
        }
        self.shared.bypass_gain_db.store(self.bypass.gain_db() as f32, Ordering::Relaxed);
        ProcessStatus::Normal
    }
}

/// Moves the pitch points of this block to the GUI. Real-time safe: the shared vector has its capacity
/// from `activate`; points are dropped while the GUI is closed or busy.
fn hand_over_pitch_trace(chain: &mut Chain, shared: &Shared) {
    let trace = chain.pitch_trace();
    if let Ok(mut shared_trace) = shared.pitch_trace.try_lock()
        && shared_trace.len() + trace.len() <= shared_trace.capacity()
    {
        shared_trace.extend_from_slice(trace);
    }
    trace.clear();
}

/// Follows the LEARN button; when learning stops, hands the new profile to the GUI (which saves it
/// with the project). Real-time safe: the shared vector has its capacity from `activate`.
fn hand_over_learning(chain: &mut Chain, shared: &Shared, learning: &mut bool) {
    let wanted = shared.learning.load(Ordering::Relaxed);
    if wanted == *learning {
        return;
    }
    chain.noise().set_learning(wanted);
    *learning = wanted;
    if wanted {
        return;
    }
    let profile = chain.noise().learned_profile();
    if let Ok(mut shared_profile) = shared.learned_profile.try_lock()
        && profile.len() <= shared_profile.capacity()
    {
        shared_profile.clear();
        shared_profile.extend_from_slice(profile);
        shared.learned_version.fetch_add(1, Ordering::Relaxed);
    }
}

impl ClapPlugin for PolishVocal {
    const CLAP_ID: &'static str = "audio.polish.vocal";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Vocal strip: clean-up, tone, dynamics and space for a raw vocal");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Mixing];
}

impl Vst3Plugin for PolishVocal {
    const VST3_CLASS_ID: [u8; 16] = *b"PolishVocalStrp1";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Dynamics];
}

nice_export_clap!(PolishVocal);
nice_export_vst3!(PolishVocal);
