mod analysis;
/// The engine lives in `polish_dsp::reverb`, shared with Polish Vocal.
pub use polish_dsp::reverb as dsp;
mod editor;
mod params;
pub mod presets;

use analysis::{AnalysisThread, Shared, Taps};
use polish_dsp::bypass::LevelMatch;
use dsp::{Engine, LATENCY_SAMPLES};
use editor::ReverbEditor;
use nice_plug::prelude::*;
use nice_plug_egui::{EguiEditor, EguiEditorState, EguiNiceSettings, RepaintNotifier, create_egui_editor};
pub use params::ReverbParams;
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// Frames processed per pass, so the dry copy for the bypass and the meters lives on the stack.
const CHUNK: usize = 256;

pub struct PolishReverb {
    params: Arc<ReverbParams>,
    editor_state: Arc<EguiEditorState>,
    shared: Arc<Shared>,
    engine: Option<Engine>,
    taps: Option<Taps>,
    bypass: LevelMatch,
    /// Held only so the thread lives as long as the plugin is active.
    _analysis_thread: Option<AnalysisThread>,
}

impl Default for PolishReverb {
    fn default() -> Self {
        Self {
            params: Arc::new(ReverbParams::default()),
            editor_state: EguiEditorState::from_size(editor::DEFAULT_WINDOW_SIZE, 1.0),
            shared: Arc::default(),
            engine: None,
            taps: None,
            bypass: LevelMatch::default(),
            _analysis_thread: None,
        }
    }
}

impl Plugin for PolishReverb {
    const NAME: &'static str = "Polish Reverb";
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

    type Editor = EguiEditor<polish_ui::editor::Editor<ReverbEditor>>;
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
            polish_ui::editor::Editor::new(ReverbEditor::new(self.params.clone(), self.shared.clone())),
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
        context.set_latency_samples(LATENCY_SAMPLES as u32);
        true
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, _context: &mut impl ProcessContext<Self>) -> ProcessStatus {
        polish_dsp::sanitize(buffer.as_slice());
        let (Some(engine), Some(taps)) = (self.engine.as_mut(), self.taps.as_mut()) else {
            return ProcessStatus::Normal;
        };
        let settings = self.params.settings();
        let [left, right] = buffer.as_slice() else {
            return ProcessStatus::Normal;
        };
        let bypass = self.shared.bypass.load(Ordering::Relaxed);
        process_block(engine, taps, &mut self.bypass, [left, right], &settings, bypass);
        let gain_db = self.bypass.gain_db();
        self.shared.bypass_gain_db.store(gain_db as f32, Ordering::Relaxed);
        ProcessStatus::Normal
    }
}

/// Runs the engine over one host block in place, taps both sides for the meters, and swaps in the
/// level-matched dry signal while `bypass` is on.
fn process_block(engine: &mut Engine, taps: &mut Taps, matcher: &mut LevelMatch, [left, right]: [&mut [f32]; 2], settings: &dsp::Settings, bypass: bool) {
    // Keep the input: the engine works in place and the bypass needs the dry signal.
    for (left, right) in left.chunks_mut(CHUNK).zip(right.chunks_mut(CHUNK)) {
        let dry: [[f32; 2]; CHUNK] = std::array::from_fn(|i| [left.get(i).copied().unwrap_or(0.0), right.get(i).copied().unwrap_or(0.0)]);
        engine.process(left, right, settings);
        for (index, (left, right)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
            let processed = [*left, *right];
            taps.push(dry[index], processed);
            let matched_dry = matcher.process(dry[index], processed);
            if bypass {
                [*left, *right] = matched_dry;
            }
        }
    }
}

impl ClapPlugin for PolishReverb {
    const CLAP_ID: &'static str = "audio.polish.reverb";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Room, plate and hall reverb");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Reverb];
}

impl Vst3Plugin for PolishReverb {
    const VST3_CLASS_ID: [u8; 16] = *b"PolishReverbFdn1";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Reverb];
}

nice_export_clap!(PolishReverb);
nice_export_vst3!(PolishReverb);

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;
    /// Not a multiple of `CHUNK`, so the last, partial chunk is covered too.
    const BLOCK: usize = 4_900;

    /// An impulse at sample 0 through one block; returns both channels and the shared state.
    fn impulse_block(bypass: bool) -> ([Vec<f32>; 2], Arc<Shared>, AnalysisThread) {
        let params = Arc::new(ReverbParams::default());
        let shared = Arc::new(Shared::default());
        let (mut taps, thread) = analysis::start(RATE, params.clone(), shared.clone());
        let mut engine = Engine::new(RATE as f64);
        let mut matcher = LevelMatch::new(RATE as f64);
        let mut channels = [vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]];
        channels[0][0] = 1.0;
        channels[1][0] = 1.0;
        let [left, right] = &mut channels;
        process_block(&mut engine, &mut taps, &mut matcher, [left, right], &params.settings(), bypass);
        (channels, shared, thread)
    }

    #[test]
    fn the_wet_block_has_a_tail_and_reaches_the_meters() {
        let ([left, right], shared, _thread) = impulse_block(false);
        assert!(left.iter().chain(&right).all(|x| x.is_finite()));
        let tail = |channel: &[f32]| channel[BLOCK / 2..].iter().any(|x| x.abs() > 1e-6);
        assert!(tail(&left) && tail(&right), "no reverb tail in the second half of the block");
        let heard = (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            shared.meters().output_peak_db > analysis::METER_FLOOR_DB
        });
        assert!(heard, "the analysis thread never metered the tapped audio");
    }

    #[test]
    fn bypass_passes_only_the_dry_signal() {
        let ([left, right], _, _thread) = impulse_block(true);
        assert!(left[0] != 0.0 && right[0] != 0.0, "the bypass dropped the dry impulse");
        assert!(left[1..].iter().chain(&right[1..]).all(|&x| x == 0.0), "the bypass leaked the reverb tail");
    }
}
