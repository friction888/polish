mod analysis;
mod assistant;
mod editor;
mod filters;
mod graph;
mod graphic;
mod linear_phase;
mod params;
mod presets;
mod sliders;
mod zero_latency;

use analysis::{AnalysisThread, AudioSide, Shared};
use editor::EqEditor;
use linear_phase::{Kernels, LinearPhaseEq};
use nice_plug::prelude::*;
use polish_dsp::bypass::DelayedLevelMatch;
use nice_plug_egui::{EguiEditor, EguiEditorState, EguiNiceSettings, RepaintNotifier, create_egui_editor};
use params::{COEFFICIENT_UPDATE_INTERVAL, EqParams, ProcessingMode};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use filters::BandDesign;
use graphic::GraphicDesigner;
use params::EqType;
use zero_latency::{BandSettings, ENGINE_BANDS, ZeroLatencyEq};

const STEREO: usize = 2;

pub struct PolishEq {
    params: Arc<EqParams>,
    editor_state: Arc<EguiEditorState>,
    shared: Arc<Shared>,
    audio: Option<AudioSide>,
    zero_latency: Option<ZeroLatencyEq>,
    graphic: Option<GraphicCache>,
    linear_phase: Option<LinearPhaseEq>,
    sample_rate: f32,
    samples_until_coefficient_update: u32,
    reported_latency: u32,
    /// The block's input, for the bypass comparison. Sized in `activate`.
    dry_input: Vec<[f32; STEREO]>,
    /// The bypassed input, delayed by the current latency so bypass doesn't jump in time.
    bypass: Option<DelayedLevelMatch>,
    /// Held only so the thread lives as long as the plugin is active.
    _analysis_thread: Option<AnalysisThread>,
}

impl Default for PolishEq {
    fn default() -> Self {
        Self {
            params: Arc::new(EqParams::default()),
            editor_state: EguiEditorState::from_size(editor::DEFAULT_WINDOW_SIZE, params::DEFAULT_UI_SCALE),
            shared: Arc::default(),
            audio: None,
            zero_latency: None,
            graphic: None,
            linear_phase: None,
            sample_rate: 0.0,
            samples_until_coefficient_update: 0,
            reported_latency: 0,
            dry_input: Vec::new(),
            bypass: None,
            _analysis_thread: None,
        }
    }
}

impl PolishEq {
    fn latency_for_mode(&self) -> u32 {
        match self.params.mode.value() {
            ProcessingMode::ZeroLatency => 0,
            ProcessingMode::LinearPhase => linear_phase::latency_samples(self.sample_rate) as u32,
        }
    }
}

/// The graphic EQ's bell gains, re-solved only when a slider moves.
struct GraphicCache {
    designer: GraphicDesigner,
    sliders: Option<[f32; graphic::BAND_COUNT]>,
    designs: [BandDesign; graphic::BAND_COUNT],
}

/// Hands the playing EQ's bands to the engine; the other EQ's bands are switched off.
fn update_bands(params: &EqParams, engine: &mut ZeroLatencyEq, graphic: &mut GraphicCache) {
    match params.eq_type.value() {
        EqType::Parametric => {
            for (index, design) in graphic.designs.iter().enumerate().take(ENGINE_BANDS) {
                let settings = match params.bands.get(index) {
                    Some(band) => band.next_settings(),
                    None => BandSettings { design: BandDesign { enabled: false, ..*design }, dynamics: None },
                };
                engine.set_band(index, settings);
            }
        }
        EqType::Graphic => {
            let sliders = params.graphic_sliders();
            if graphic.sliders != Some(sliders) {
                graphic.designs = graphic.designer.designs(&sliders);
                graphic.sliders = Some(sliders);
            }
            for (index, design) in graphic.designs.iter().enumerate() {
                engine.set_band(index, BandSettings { design: *design, dynamics: None });
            }
        }
    }
}

impl Plugin for PolishEq {
    const NAME: &'static str = "Polish EQ";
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

    const SAMPLE_ACCURATE_AUTOMATION: bool = true;

    type Editor = EguiEditor<polish_ui::editor::Editor<EqEditor>>;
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
            polish_ui::editor::Editor::new(EqEditor::new(self.params.clone(), self.shared.clone())),
        )
    }

    fn activate(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        context: &mut impl ActivateContext<Self>,
    ) -> bool {
        let sample_rate = buffer_config.sample_rate;
        let max_block = buffer_config.max_buffer_size as usize;
        self.sample_rate = sample_rate;
        self.zero_latency = Some(ZeroLatencyEq::new(sample_rate));
        let designer = GraphicDesigner::new(sample_rate);
        let kernels = Box::new(Kernels::new(&self.params.active_designs(&designer), sample_rate));
        self.graphic = Some(GraphicCache { designs: designer.designs(&[0.0; graphic::BAND_COUNT]), designer, sliders: None });
        self.linear_phase = Some(LinearPhaseEq::new(kernels, sample_rate, max_block));
        self.dry_input = vec![[0.0; STEREO]; max_block];
        self.bypass = Some(DelayedLevelMatch::new(sample_rate as f64, linear_phase::latency_samples(sample_rate)));
        self.samples_until_coefficient_update = 0;
        self.reported_latency = self.latency_for_mode();
        context.set_latency_samples(self.reported_latency);

        // Drop (and join) any previous thread before starting one at the new sample rate.
        self._analysis_thread = None;
        let (audio, thread) = analysis::start(sample_rate, self.params.clone(), self.shared.clone());
        self.audio = Some(audio);
        self._analysis_thread = Some(thread);
        true
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        polish_dsp::sanitize(buffer.as_slice());
        aux.inputs.iter_mut().for_each(|input| polish_dsp::sanitize(input.as_slice()));
        let latency = self.latency_for_mode();
        if latency != self.reported_latency {
            self.reported_latency = latency;
            context.set_latency_samples(latency);
        }
        let linear = latency > 0;
        let (Some(audio), Some(zero_latency), Some(linear_phase), Some(graphic), Some(bypass_match)) =
            (self.audio.as_mut(), self.zero_latency.as_mut(), self.linear_phase.as_mut(), self.graphic.as_mut(), self.bypass.as_mut())
        else {
            return ProcessStatus::Normal;
        };
        let params = &self.params;
        if let Some(sidechain) = aux.inputs.first_mut()
            && let [left, right] = sidechain.as_slice_immutable()
        {
            for (left, right) in left.iter().zip(right.iter()) {
                audio.push_external([*left, *right]);
            }
        }
        let [left, right] = buffer.as_slice() else {
            return ProcessStatus::Normal;
        };

        // Hosts never exceed `max_buffer_size`; anything beyond the scratch is left unmetered in bypass.
        for ((left, right), dry) in left.iter_mut().zip(right.iter_mut()).zip(self.dry_input.iter_mut()) {
            audio.push_input([*left, *right]);
            *dry = [*left, *right];
            if self.samples_until_coefficient_update == 0 {
                self.samples_until_coefficient_update = COEFFICIENT_UPDATE_INTERVAL;
                update_bands(params, zero_latency, graphic);
            }
            self.samples_until_coefficient_update -= 1;
            if !linear {
                [*left, *right] = zero_latency.process([*left, *right]);
            }
        }
        if linear {
            // New kernels wait while old ones are still held back, so nothing is ever freed here.
            if linear_phase.is_idle()
                && audio.overflow_is_empty()
                && let Ok(kernels) = audio.kernels.pop()
                && let Some(skipped) = linear_phase.switch_to(kernels)
            {
                audio.retire(skipped);
            }
            linear_phase.process(left, right, |retired| audio.retire(retired));
        }

        let bypass = self.shared.bypass.load(Ordering::Relaxed);
        bypass_match.set_latency(latency as usize);
        for (index, (left, right)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
            let output_gain = params.output_gain.smoothed.next();
            let processed = [*left * output_gain, *right * output_gain];
            audio.push_output(processed);
            let dry = self.dry_input.get(index).copied().unwrap_or(processed);
            let matched_dry = bypass_match.process(dry, processed);
            [*left, *right] = if bypass { matched_dry } else { processed };
        }
        self.shared.bypass_gain_db.store(bypass_match.gain_db() as f32, Ordering::Relaxed);
        for (shown, gain) in self.shared.dynamic_gains_db.iter().zip(zero_latency.dynamic_gains_db()) {
            shown.store(gain, Ordering::Relaxed);
        }
        ProcessStatus::Normal
    }
}

impl ClapPlugin for PolishEq {
    const CLAP_ID: &'static str = "audio.polish.eq";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Mixing EQ for single tracks");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Equalizer];
}

impl Vst3Plugin for PolishEq {
    const VST3_CLASS_ID: [u8; 16] = *b"PolishEqualizer1";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Eq];
}

#[cfg(test)]
mod tests {
    use super::*;
    use polish_ui::testing::{STRESS_CASES, STRESS_RATES, STRESS_SECONDS, assert_stress_frame, set_stress_case, stress_frame};

    #[test]
    fn extreme_settings_keep_the_output_finite() {
        for case in 0..STRESS_CASES {
            let params = EqParams::default();
            set_stress_case(&params, case);
            for rate in STRESS_RATES {
                let designer = GraphicDesigner::new(rate as f32);
                let mut graphic = GraphicCache { designs: designer.designs(&[0.0; graphic::BAND_COUNT]), designer, sliders: None };
                let mut engine = ZeroLatencyEq::new(rate as f32);
                for index in 0..(STRESS_SECONDS * rate) as usize {
                    if index % COEFFICIENT_UPDATE_INTERVAL as usize == 0 {
                        update_bands(&params, &mut engine, &mut graphic);
                    }
                    let output = engine.process(stress_frame(index, rate).map(|x| x as f32));
                    assert_stress_frame("eq", case, rate, index, output.map(f64::from));
                }
            }
        }
    }
}

nice_export_clap!(PolishEq);
nice_export_vst3!(PolishEq);
