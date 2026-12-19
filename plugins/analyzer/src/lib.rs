mod analysis;
mod editor;
pub mod genres;
pub mod measure;
mod params;
pub mod presets;
use polish_dsp::reference_library;
pub mod tone;
pub mod verdict;

#[cfg(test)]
mod test_signals;

use analysis::{AnalysisThread, Shared, Taps};
use editor::AnalyzerEditor;
use nice_plug::prelude::*;
use nice_plug_egui::{EguiEditor, EguiEditorState, EguiNiceSettings, RepaintNotifier, create_egui_editor};
pub use params::AnalyzerParams;
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// Measures and passes the audio through untouched: zero latency, bit for bit.
pub struct PolishAnalyzer {
    params: Arc<AnalyzerParams>,
    editor_state: Arc<EguiEditorState>,
    shared: Arc<Shared>,
    taps: Option<Taps>,
    was_playing: bool,
    /// Held only so the thread lives as long as the plugin is active.
    _analysis_thread: Option<AnalysisThread>,
}

impl Default for PolishAnalyzer {
    fn default() -> Self {
        Self {
            params: Arc::new(AnalyzerParams::default()),
            editor_state: EguiEditorState::from_size(editor::DEFAULT_WINDOW_SIZE, 1.0),
            shared: Arc::default(),
            taps: None,
            was_playing: false,
            _analysis_thread: None,
        }
    }
}

/// Copies the block for the analysis thread. It only ever reads the buffer, so the audio leaves the
/// plugin exactly as it came in.
fn listen(buffer: &Buffer, taps: &mut Taps) {
    if let [left, right] = buffer.as_slice_immutable() {
        for (left, right) in left.iter().zip(right.iter()) {
            taps.push_input([*left, *right]);
        }
    }
}

impl Plugin for PolishAnalyzer {
    const NAME: &'static str = "Polish Analyzer";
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

    type Editor = EguiEditor<polish_ui::editor::Editor<AnalyzerEditor>>;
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
            polish_ui::editor::Editor::new(AnalyzerEditor::new(self.params.clone(), self.shared.clone())),
        )
    }

    fn activate(&mut self, _layout: &AudioIOLayout, buffer_config: &BufferConfig, context: &mut impl ActivateContext<Self>) -> bool {
        // A meter: the audio passes untouched, so the latency is 0 (reported, as every Polish plugin does).
        context.set_latency_samples(0);
        // Drop (and join) any previous thread before starting one at the new rate.
        self._analysis_thread = None;
        let (taps, thread) = analysis::start(buffer_config.sample_rate, self.shared.clone());
        self.taps = Some(taps);
        self._analysis_thread = Some(thread);
        true
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, context: &mut impl ProcessContext<Self>) -> ProcessStatus {
        polish_dsp::sanitize(buffer.as_slice());
        // Measuring starts over whenever playback starts (Pierre 2026-11-21), so playing a song from the top measures just that song.
        let playing = context.transport().playing;
        if playing && !self.was_playing {
            self.shared.reset.store(true, Ordering::Relaxed);
        }
        self.was_playing = playing;
        if let Some(taps) = self.taps.as_mut() {
            listen(buffer, taps);
        }
        ProcessStatus::Normal
    }
}

impl ClapPlugin for PolishAnalyzer {
    const CLAP_ID: &'static str = "audio.polish.analyzer";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Loudness, dynamics, mono safety and tone against genre targets, in plain words");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Analyzer];
}

impl Vst3Plugin for PolishAnalyzer {
    const VST3_CLASS_ID: [u8; 16] = *b"PolishAnalyzer01";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Analyzer];
}

nice_export_clap!(PolishAnalyzer);
nice_export_vst3!(PolishAnalyzer);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_signals::white_noise;

    #[test]
    fn audio_passes_bit_exact_and_reaches_the_analysis_thread() {
        let shared = Arc::new(Shared::default());
        let (mut taps, _thread) = analysis::start(48_000.0, shared.clone());
        let original: Vec<Vec<f32>> = [1, 2].map(|seed| white_noise(4_800, seed).iter().map(|x| *x as f32).collect()).to_vec();
        let mut channels = original.clone();
        let mut buffer = Buffer::default();
        let [left, right] = &mut channels[..] else { unreachable!() };
        // SAFETY: the slices outlive `buffer` and have equal lengths.
        unsafe { buffer.set_slices(4_800, |slices| *slices = vec![left.as_mut_slice(), right.as_mut_slice()]) };
        listen(&buffer, &mut taps);
        drop(buffer);
        assert_eq!(channels, original);
        let heard = (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            shared.snapshot().reading.momentary_lufs > polish_dsp::loudness::SILENCE_LUFS
        });
        assert!(heard, "the analysis thread never measured the tapped audio");
    }
}
