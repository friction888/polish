//! Polish Pitch: a graphical pitch editor for one voice.

pub mod demo;
mod editor;
mod engine;
pub mod import;
mod params;
pub mod key;
pub mod reaper;
pub mod notes;
pub mod render;
pub mod session;
pub mod take;
pub mod world;

use engine::{AudioSide, EngineThread, Shared};
use editor::PitchEditor;
use nice_plug::prelude::*;
use nice_plug_egui::{EguiEditor, EguiEditorState, EguiNiceSettings, RepaintNotifier, create_egui_editor};
pub use params::PitchParams;
use std::sync::Arc;

/// Work that must run on the host's main thread.
pub enum Task {
    ListClips,
    /// Read REAPER's edit cursor into `Shared::host_cursor`.
    ReadCursor,
    /// Move REAPER's edit cursor to these song seconds.
    SetCursor(f64),
}

pub struct PolishPitch {
    params: Arc<PitchParams>,
    editor_state: Arc<EguiEditorState>,
    shared: Arc<Shared>,
    audio: Option<AudioSide>,
    /// Held only so the thread lives as long as the plugin is active.
    _engine_thread: Option<EngineThread>,
    /// Shared with the task executor, which exists before a VST3 host hands over its context.
    host: Arc<std::sync::Mutex<reaper::Host>>,
}

impl Default for PolishPitch {
    fn default() -> Self {
        Self {
            params: Arc::new(PitchParams::default()),
            editor_state: EguiEditorState::from_size(editor::DEFAULT_WINDOW_SIZE, 1.0),
            shared: Arc::default(),
            audio: None,
            _engine_thread: None,
            host: Arc::new(std::sync::Mutex::new(reaper::Host::creating())),
        }
    }
}

impl Plugin for PolishPitch {
    const NAME: &'static str = "Polish Pitch";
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

    type Editor = EguiEditor<polish_ui::editor::Editor<PitchEditor>>;
    type SysExMessage = ();
    type BackgroundTask = Task;

    fn task_executor(&mut self) -> TaskExecutor<Self> {
        let (host, shared) = (self.host.clone(), self.shared.clone());
        Box::new(move |task| match task {
            // REAPER's API is only asked from its main thread, once the plugin sits on a track (LESSONS 2026-11-27).
            Task::ListClips => {
                let host = *host.lock().unwrap();
                *shared.clips.lock().unwrap() = reaper::Reaper::connect(host).ok().map(|reaper| reaper.clips());
            }
            Task::ReadCursor => {
                let host = *host.lock().unwrap();
                *shared.host_cursor.lock().unwrap() = reaper::Reaper::connect(host).ok().and_then(|reaper| reaper.stopped_cursor());
            }
            Task::SetCursor(seconds) => {
                if let Ok(reaper) = reaper::Reaper::connect(*host.lock().unwrap()) {
                    reaper.set_cursor(seconds);
                }
            }
        })
    }

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, async_executor: AsyncExecutor<Self>) -> Option<Self::Editor> {
        let resize_hint = ResizeHint::resizable().with_min_logical_size(polish_ui::window::smallest_window(editor::DEFAULT_WINDOW_SIZE));
        create_egui_editor(
            self.editor_state.clone(),
            RepaintNotifier::new(),
            EguiNiceSettings::new().with_resize_hint(resize_hint),
            polish_ui::editor::Editor::new(PitchEditor::new(self.params.clone(), self.shared.clone(), async_executor)),
        )
    }

    fn activate(&mut self, _layout: &AudioIOLayout, buffer_config: &BufferConfig, context: &mut impl ActivateContext<Self>) -> bool {
        // Drop (and join) any previous thread before starting one at the new rate.
        self._engine_thread = None;
        let rate = buffer_config.sample_rate.round() as u32;
        let (audio, thread) = engine::start(rate, self.params.clone(), self.shared.clone());
        self.audio = Some(audio);
        // Debug builds: `POLISH_PITCH_DEMO=capture` arms CAPTURE once per process, for unattended host tests
        // (only once: the host reactivates the plugin to render, and that must play the take, not capture).
        static DEMO_ARMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if polish_ui::editor::demo_mode("PITCH").as_deref() == Some("capture") && !DEMO_ARMED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            self.shared.armed.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self._engine_thread = Some(thread);
        // Playback reads the take at the song position, so there is nothing to delay.
        context.set_latency_samples(0);
        true
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, context: &mut impl ProcessContext<Self>) -> ProcessStatus {
        polish_dsp::sanitize(buffer.as_slice());
        let Some(audio) = self.audio.as_mut() else {
            return ProcessStatus::Normal;
        };
        let transport = context.transport();
        let (position, playing) = (transport.pos_samples(), transport.playing);
        let beats = transport.tempo.zip(transport.pos_beats);
        let loop_range = transport.loop_range_samples;
        let [left, right] = buffer.as_slice() else {
            return ProcessStatus::Normal;
        };
        audio.process_looped(left, right, position, beats, loop_range, playing, &self.shared);
        ProcessStatus::Normal
    }
}

impl ClapPlugin for PolishPitch {
    const CLAP_ID: &'static str = "audio.polish.pitch";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Graphical pitch editor for one voice: sketch melodies and harmonies");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::PitchShifter];
}

impl Vst3Plugin for PolishPitch {
    const VST3_CLASS_ID: [u8; 16] = *b"PolishPitchEdit1";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::PitchShift];

    // The trait method is safe by its signature; the pointer is only ever the one the host gave initialize().
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    fn vst3_host_context(&mut self, context: *mut std::ffi::c_void) {
        // SAFETY: nice-plug passes the context the host gave initialize().
        if let Some(host) = unsafe { reaper::Host::from_vst3(context) } {
            *self.host.lock().unwrap() = host;
        }
    }
}

nice_export_vst3!(PolishPitch);
