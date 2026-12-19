mod analysis;
pub mod dsp;
mod editor;
mod params;
pub mod presets;

use analysis::{AnalysisThread, Shared, Taps};
use dsp::Engine;
use dsp::time::DEFAULT_TEMPO_BPM;
use editor::DelayEditor;
use nice_plug::prelude::*;
use nice_plug_egui::{EguiEditor, EguiEditorState, EguiNiceSettings, RepaintNotifier, create_egui_editor};
pub use params::DelayParams;
use polish_dsp::bypass::LevelMatch;
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub struct PolishDelay {
    params: Arc<DelayParams>,
    editor_state: Arc<EguiEditorState>,
    shared: Arc<Shared>,
    engine: Option<Engine>,
    taps: Option<Taps>,
    bypass_level: Option<LevelMatch>,
    /// Held only so the thread lives as long as the plugin is active.
    _analysis_thread: Option<AnalysisThread>,
}

impl Default for PolishDelay {
    fn default() -> Self {
        Self {
            params: Arc::new(DelayParams::default()),
            editor_state: EguiEditorState::from_size(editor::DEFAULT_WINDOW_SIZE, 1.0),
            shared: Arc::default(),
            engine: None,
            taps: None,
            bypass_level: None,
            _analysis_thread: None,
        }
    }
}

impl Plugin for PolishDelay {
    const NAME: &'static str = "Polish Delay";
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

    type Editor = EguiEditor<polish_ui::editor::Editor<DelayEditor>>;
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
            polish_ui::editor::Editor::new(DelayEditor::new(self.params.clone(), self.shared.clone())),
        )
    }

    fn activate(&mut self, _layout: &AudioIOLayout, buffer_config: &BufferConfig, context: &mut impl ActivateContext<Self>) -> bool {
        let rate = buffer_config.sample_rate as f64;
        // Drop (and join) any previous thread before starting one at the new rate.
        self._analysis_thread = None;
        let (taps, thread) = analysis::start(buffer_config.sample_rate, self.params.clone(), self.shared.clone());
        self.engine = Some(Engine::new(rate));
        self.taps = Some(taps);
        self._analysis_thread = Some(thread);
        self.bypass_level = Some(LevelMatch::new(rate));
        context.set_latency_samples(dsp::LATENCY_SAMPLES as u32);
        true
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, context: &mut impl ProcessContext<Self>) -> ProcessStatus {
        polish_dsp::sanitize(buffer.as_slice());
        let (Some(engine), Some(taps), Some(bypass_level)) = (self.engine.as_mut(), self.taps.as_mut(), self.bypass_level.as_mut()) else {
            return ProcessStatus::Normal;
        };
        let tempo = context.transport().tempo.unwrap_or(DEFAULT_TEMPO_BPM);
        self.shared.tempo_bpm.store(tempo as f32, Ordering::Relaxed);
        engine.configure(&self.params.settings(), tempo);
        let bypass = self.shared.bypass.load(Ordering::Relaxed);
        let [left, right] = buffer.as_slice() else {
            return ProcessStatus::Normal;
        };
        let mut largest_dip: f64 = 0.0;
        for (left, right) in left.iter_mut().zip(right.iter_mut()) {
            let input = [*left, *right];
            let (output, dip_db) = engine.process([input[0] as f64, input[1] as f64]);
            let output = [output[0] as f32, output[1] as f32];
            largest_dip = largest_dip.max(dip_db);
            taps.push(input, output);
            let matched_dry = bypass_level.process(input, output);
            [*left, *right] = if bypass { matched_dry } else { output };
        }
        self.shared.duck_db.fetch_max(largest_dip as f32, Ordering::Relaxed);
        self.shared.bypass_gain_db.store(bypass_level.gain_db() as f32, Ordering::Relaxed);
        ProcessStatus::Normal
    }
}

impl ClapPlugin for PolishDelay {
    const CLAP_ID: &'static str = "audio.polish.delay";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Tempo-synced echo with ping-pong, tape wobble and ducking");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Delay];
}

impl Vst3Plugin for PolishDelay {
    const VST3_CLASS_ID: [u8; 16] = *b"PolishDelayEcho1";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Delay];
}

nice_export_clap!(PolishDelay);
nice_export_vst3!(PolishDelay);

#[cfg(test)]
mod tests {
    use super::*;
    use nice_plug::context::process::SendEventError;

    const RATE: f32 = 48_000.0;
    const BLOCK: usize = 512;

    /// The smallest host that can activate and run the plugin.
    struct FakeHost(Transport);

    impl ActivateContext<PolishDelay> for FakeHost {
        fn plugin_api(&self) -> PluginApi {
            PluginApi::Clap
        }
        fn execute(&self, _task: ()) {}
        fn set_latency_samples(&self, _samples: u32) {}
        fn set_current_voice_capacity(&self, _capacity: u32) {}
    }

    impl ProcessContext<PolishDelay> for FakeHost {
        fn plugin_api(&self) -> PluginApi {
            PluginApi::Clap
        }
        fn execute_background(&self, _task: ()) {}
        fn execute_gui(&self, _task: ()) {}
        fn transport(&self) -> &Transport {
            &self.0
        }
        fn next_event(&mut self) -> Option<PluginNoteEvent<PolishDelay>> {
            None
        }
        fn try_send_event(&mut self, event: PluginNoteEvent<PolishDelay>) -> Result<(), (PluginNoteEvent<PolishDelay>, SendEventError)> {
            Err((event, SendEventError::NoOutputBuffer))
        }
        fn set_latency_samples(&self, _samples: u32) {}
        fn request_restart(&self) {}
        fn set_current_voice_capacity(&self, _capacity: u32) {}
    }

    #[test]
    fn a_nan_burst_in_the_input_does_not_leave_the_output_stuck() {
        let mut plugin = PolishDelay::default();
        let mut host = FakeHost(Transport::new(RATE));
        let config = BufferConfig { sample_rate: RATE, min_buffer_size: None, max_buffer_size: BLOCK as u32, process_mode: ProcessMode::Realtime };
        assert!(plugin.activate(&AudioIOLayout::default(), &config, &mut host));
        let (mut left, mut right) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
        // 3 s: long enough for the burst to come back out of the delay line and its feedback.
        for block in 0..(3 * RATE as usize / BLOCK) {
            for (n, (l, r)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
                *l = ((block * BLOCK + n) as f32 * 0.05).sin() * 0.5;
                *r = *l;
            }
            if block == 2 {
                left[100..110].fill(f32::NAN);
                right[200] = f32::INFINITY;
            }
            let mut buffer = Buffer::default();
            // Safety: the slices outlive `buffer`, which is dropped at the end of this iteration.
            unsafe { buffer.set_slices(BLOCK, |slices| *slices = vec![&mut left[..], &mut right[..]]) };
            plugin.process(&mut buffer, &mut AuxiliaryBuffers { inputs: &mut [], outputs: &mut [] }, &mut host);
        }
        assert!(left.iter().chain(&right).all(|x| x.is_finite()), "output stayed non-finite");
    }
}
