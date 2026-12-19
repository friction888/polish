mod analysis;
mod assistant_panel;
mod assistant_params;
mod assistant_worker;
mod character_panel;
mod character_params;
mod compare;
use polish_ui::controls;
mod dynamics_panel;
mod dynamics_params;
mod editor;
mod equalizer_panel;
mod equalizer_params;
mod exciter_imager_panel;
mod exciter_imager_params;
mod gain_reduction;
use polish_ui::history;
mod match_eq_panel;
mod match_eq_params;
mod match_worker;
mod module_writer;
mod preset_bar;
use polish_dsp::reference_library;
mod render_file;
mod spectral_curves;
mod spectral_params;
mod theme;

use analysis::{AnalysisTaps, AnalysisThread, SharedMeters, Workers};
use assistant_params::AssistantParams;
use assistant_worker::{AssistantControl, AssistantWorker};
use character_params::CharacterParams;
use spectral_params::SpectralParams;
use compare::{CompareControl, CompareMixer};
use atomic_float::AtomicF32;
use editor::PolishEditor;
use nice_plug::prelude::*;
use nice_plug_egui::{EguiEditor, EguiEditorState, EguiNiceSettings, RepaintNotifier, create_egui_editor};
use dynamics_params::{DynamicEqBandParams, DynamicsParams, default_dynamic_eq_bands};
use equalizer_params::{BandParams, COEFFICIENT_UPDATE_INTERVAL};
use exciter_imager_params::{ExciterParams, ImagerParams};
use gain_reduction::GainReductionMeters;
use history::Snapshots;
use match_eq_params::MatchEqParams;
use match_worker::{LearnControl, MatchAudioSide, MatchWorker};
use polish_dsp::match_eq::MatchEq;
use polish_dsp::exciter::Exciter;
use polish_dsp::imager::Imager;
use polish_dsp::oversampling;
use polish_dsp::character::CharacterRack;
use polish_dsp::compressor::MultibandCompressor;
use polish_dsp::spectral::SpectralEngine;
use polish_dsp::dynamic_eq::{self, DynamicEq};
use polish_dsp::equalizer::{BAND_COUNT, BandSettings, Equalizer};
use polish_dsp::maximizer::{Character, Maximizer, MaximizerSettings};
use polish_dsp::chain::ChainSettings;
use polish_dsp::compressor::CompressorSettings;
use polish_dsp::character::CharacterSettings;
use polish_dsp::crossover;
use polish_dsp::dynamic_eq::DynamicBandSettings;
use polish_dsp::exciter::ExciterSettings;
use polish_dsp::imager::ImagerSettings;
use assistant_panel::{ApplyScope, apply_chain};
use assistant_params::{Macros, StoredMask};
use std::sync::Arc;

const DEFAULT_UI_SCALE: f32 = 1.0;

pub struct Polish {
    params: Arc<MasteringParams>,
    editor_state: Arc<EguiEditorState>,
    meters: Arc<SharedMeters>,
    learn: Arc<LearnControl>,
    assistant: Arc<AssistantControl>,
    compare: Arc<CompareControl>,
    /// Built in `activate` for its sample rate and block size.
    engine: Option<Engine>,
    /// The host is bouncing: always run at High quality.
    offline: bool,
    gain_reduction: Arc<GainReductionMeters>,
    spectral_curves: Arc<spectral_curves::SpectralCurves>,
    /// Held only so the thread lives as long as the plugin is initialized.
    _analysis_thread: Option<AnalysisThread>,
}

/// Eco saves CPU (sample-peak limiting, no exciter oversampling); High is the default.
/// Offline renders always run at High. Latency is the same in both.
#[derive(Enum, PartialEq, Clone, Copy, Debug)]
pub enum Quality {
    Eco,
    High,
}

#[derive(Enum, PartialEq, Clone, Copy, Debug)]
pub enum MaximizerCharacter {
    Transparent,
    Punchy,
    Warm,
}

impl From<MaximizerCharacter> for Character {
    fn from(character: MaximizerCharacter) -> Self {
        match character {
            MaximizerCharacter::Transparent => Character::Transparent,
            MaximizerCharacter::Punchy => Character::Punchy,
            MaximizerCharacter::Warm => Character::Warm,
        }
    }
}

#[derive(Params)]
pub struct MasteringParams {
    #[nested(group = "Assistant")]
    pub assistant: AssistantParams,

    #[nested(group = "Match EQ")]
    pub match_eq: MatchEqParams,

    #[nested(group = "Spectral")]
    pub spectral: SpectralParams,

    #[nested(array, group = "Equalizer")]
    pub equalizer_bands: [BandParams; BAND_COUNT],

    #[nested(array, group = "Dynamic EQ")]
    pub dynamic_eq_bands: [DynamicEqBandParams; dynamic_eq::BAND_COUNT],

    #[nested(group = "Dynamics")]
    pub dynamics: DynamicsParams,

    #[nested(group = "Character")]
    pub character: CharacterParams,

    #[nested(group = "Exciter")]
    pub exciter: ExciterParams,

    #[nested(group = "Imager")]
    pub imager: ImagerParams,

    #[id = "max_gain"]
    pub maximizer_gain: FloatParam,
    #[id = "max_ceiling"]
    pub maximizer_ceiling: FloatParam,
    #[id = "max_release"]
    pub maximizer_release: FloatParam,
    #[id = "max_character"]
    pub maximizer_character: EnumParam<MaximizerCharacter>,

    #[id = "quality"]
    pub quality: EnumParam<Quality>,

    /// Final trim after the maximizer; positive values can exceed the ceiling.
    #[id = "output_gain"]
    pub output_gain: FloatParam,

    /// A/B/C/D slots, saved with the project.
    #[persist = "snapshots"]
    pub snapshots: Arc<std::sync::RwLock<Snapshots>>,

    /// UI zoom, saved with the project because host scaling is unreliable on Linux.
    #[persist = "ui-scale"]
    pub ui_scale: Arc<AtomicF32>,
}

impl Default for MasteringParams {
    fn default() -> Self {
        Self {
            assistant: AssistantParams::default(),
            match_eq: MatchEqParams::default(),
            spectral: SpectralParams::default(),
            equalizer_bands: std::array::from_fn(BandParams::new),
            dynamic_eq_bands: default_dynamic_eq_bands(),
            dynamics: DynamicsParams::default(),
            character: CharacterParams::default(),
            exciter: ExciterParams::default(),
            imager: ImagerParams::default(),
            maximizer_gain: FloatParam::new(
                "Maximizer Gain",
                0.0,
                FloatRange::Linear { min: 0.0, max: 24.0 },
            )
            .with_smoother(SmoothingStyle::Linear(50.0))
            .with_step_size(0.1)
            .with_unit(" dB"),
            maximizer_ceiling: FloatParam::new(
                "Maximizer Ceiling",
                -1.0,
                FloatRange::Linear { min: -6.0, max: 0.0 },
            )
            .with_step_size(0.1)
            .with_unit(" dBTP"),
            maximizer_release: FloatParam::new(
                "Maximizer Release",
                40.0,
                FloatRange::Skewed {
                    min: 5.0,
                    max: 1_000.0,
                    factor: FloatRange::skew_factor(-2.0),
                },
            )
            .with_step_size(1.0)
            .with_unit(" ms"),
            maximizer_character: EnumParam::new("Maximizer Character", MaximizerCharacter::Transparent),
            quality: EnumParam::new("Quality", Quality::High),
            output_gain: FloatParam::new(
                "Output Gain",
                util::db_to_gain(0.0),
                FloatRange::gain_range(-24.0, 24.0),
            )
            .with_smoother(SmoothingStyle::Logarithmic(50.0))
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_gain_to_db(2))
            .with_string_to_value(formatters::s2v_f32_gain_to_db()),
            snapshots: Arc::default(),
            ui_scale: Arc::new(AtomicF32::new(DEFAULT_UI_SCALE)),
        }
    }
}

impl MasteringParams {
    /// The plugin's current settings as one static chain (no smoothing), for offline rendering.
    pub fn settings(&self) -> ChainSettings {
            let params = self;
        let dynamics = &params.dynamics;
        let match_eq = &params.match_eq;
        let gain_db = |gain: f32| 20.0 * gain.max(1e-9).log10();
        ChainSettings {
            match_eq: if match_eq.enabled.value() {
                match_eq.curves.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone().map(|curves| (curves, match_eq.amounts()))
            } else {
                None
            },
            spectral: params.spectral.settings(),
            eq: params.equalizer_bands.each_ref().map(|band| band.settings()),
            dynamic_eq: params.dynamic_eq_bands.each_ref().map(|band| band.settings()),
            crossovers_hz: dynamics.crossovers_hz(),
            dynamics: dynamics.enabled.value().then(|| {
                dynamics.bands.each_ref().map(|band| CompressorSettings {
                    threshold_db: band.threshold.value(),
                    ratio: band.ratio.value(),
                    attack_ms: band.attack.value(),
                    release_ms: band.release.value(),
                    makeup_db: band.makeup.value(),
                })
            }),
            character: params.character.settings(),
            exciter: params.exciter.enabled.value().then(|| params.exciter.settings()),
            imager: params.imager.settings(),
            maximizer: MaximizerSettings {
                drive_db: params.maximizer_gain.value(),
                ceiling_db: params.maximizer_ceiling.value(),
                release_ms: params.maximizer_release.value(),
                character: params.maximizer_character.value().into(),
                // Offline renders always use the best quality.
                true_peak: true,
            },
            output_gain_db: gain_db(params.output_gain.value()),
        }
    }

    /// Sets every parameter `settings()` reads (a preset: the whole chain, neutral macros).
    pub fn apply(&self, setter: &ParamSetter, settings: &ChainSettings) {
        let scope = ApplyScope { mask: StoredMask::ALL, use_reference: false, full_chain: true };
        apply_chain(self, setter, settings, scope, Macros::NEUTRAL);
    }
}

impl Default for Polish {
    fn default() -> Self {
        Self {
            params: Arc::new(MasteringParams::default()),
            editor_state: EguiEditorState::from_size(editor::DEFAULT_WINDOW_SIZE, DEFAULT_UI_SCALE),
            meters: Arc::new(SharedMeters::default()),
            learn: Arc::new(LearnControl::default()),
            assistant: Arc::new(AssistantControl::default()),
            compare: Arc::new(CompareControl::default()),
            engine: None,
            offline: false,
            gain_reduction: Arc::new(GainReductionMeters::default()),
            spectral_curves: Arc::default(),
            _analysis_thread: None,
        }
    }
}

impl Plugin for Polish {
    const NAME: &'static str = "Polish Mastering";
    const VENDOR: &'static str = "Polish";
    const URL: &'static str = env!("CARGO_PKG_REPOSITORY");
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: NonZeroU32::new(2),
        main_output_channels: NonZeroU32::new(2),
        ..AudioIOLayout::const_default()
    }];

    const SAMPLE_ACCURATE_AUTOMATION: bool = true;

    type Editor = EguiEditor<polish_ui::editor::Editor<PolishEditor>>;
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
            polish_ui::editor::Editor::new(PolishEditor::new(
                self.params.clone(),
                self.meters.clone(),
                self.gain_reduction.clone(),
                self.spectral_curves.clone(),
                self.learn.clone(),
                self.assistant.clone(),
                self.compare.clone(),
            )),
        )
    }

    fn activate(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        context: &mut impl ActivateContext<Self>,
    ) -> bool {
        let rate = buffer_config.sample_rate;
        let max_block = buffer_config.max_buffer_size as usize;
        self.offline = buffer_config.process_mode == ProcessMode::Offline;
        // Drop (and join) any previous thread before starting one at the new sample rate.
        self._analysis_thread = None;
        let (engine, thread, latency) = Engine::new(
            &self.params,
            self.meters.clone(),
            &self.learn,
            &self.assistant,
            &self.compare,
            rate,
            max_block,
            self.offline,
        );
        context.set_latency_samples(latency as u32);
        self._analysis_thread = Some(thread);
        self.engine = Some(engine);
        true
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        _context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        polish_dsp::sanitize(buffer.as_slice());
        let Some(engine) = self.engine.as_mut() else {
            return ProcessStatus::Normal;
        };
        let [left, right] = buffer.as_slice() else {
            return ProcessStatus::Normal;
        };
        let high_quality = self.offline || self.params.quality.value() == Quality::High;
        engine.process(&self.params, left, right, high_quality);
        self.spectral_curves.publish(&engine.spectral);
        engine.publish_gain_reduction(&self.gain_reduction);
        ProcessStatus::Normal
    }
}

/// Everything the audio thread runs, in signal order, plus its side of the analysis and compare
/// workers. Built in `activate` for one sample rate and block size.
struct Engine {
    taps: AnalysisTaps,
    compare_mixer: CompareMixer,
    match_eq: MatchEq,
    match_audio: MatchAudioSide,
    spectral: SpectralEngine,
    equalizer: Equalizer,
    /// Last designed band settings; bands are redesigned only when these change.
    equalizer_settings: [Option<BandSettings>; BAND_COUNT],
    samples_until_coefficient_update: u32,
    dynamic_eq: DynamicEq,
    dynamics: MultibandCompressor,
    character: CharacterRack,
    exciter: Exciter,
    imager: Imager,
    maximizer: Maximizer,
    /// The block's input before processing, for the bypass comparison.
    dry_input: Vec<[f32; 2]>,
    sample_rate: f32,
}

/// Settings read once per block; per sample only the smoothed gains and the dynamics makeup move.
struct BlockSettings {
    dynamic_eq: [DynamicBandSettings; dynamic_eq::BAND_COUNT],
    dynamics_enabled: bool,
    dynamics: [CompressorSettings; crossover::BAND_COUNT],
    character: CharacterSettings,
    exciter_enabled: bool,
    exciter: ExciterSettings,
    imager: ImagerSettings,
    high_quality: bool,
}

impl BlockSettings {
    fn read(params: &MasteringParams, high_quality: bool) -> Self {
        Self {
            dynamic_eq: params.dynamic_eq_bands.each_ref().map(DynamicEqBandParams::settings),
            dynamics_enabled: params.dynamics.enabled.value(),
            dynamics: params.dynamics.bands.each_ref().map(|band| band.block_settings()),
            character: params.character.settings(),
            exciter_enabled: params.exciter.enabled.value(),
            exciter: params.exciter.settings(),
            imager: params.imager.settings(),
            high_quality,
        }
    }
}

impl Engine {
    /// Builds the engine and its analysis thread for one sample rate; returns the latency to report.
    #[allow(clippy::too_many_arguments)]
    fn new(
        params: &Arc<MasteringParams>,
        meters: Arc<SharedMeters>,
        learn: &Arc<LearnControl>,
        assistant: &Arc<AssistantControl>,
        compare: &Arc<CompareControl>,
        rate: f32,
        max_block: usize,
        offline: bool,
    ) -> (Self, AnalysisThread, usize) {
        let crossovers = params.dynamics.crossovers_hz();
        let maximizer = Maximizer::new(rate);
        let match_eq = MatchEq::new(rate, max_block);
        let spectral = SpectralEngine::new(rate);
        let latency = match_eq.latency_samples()
            + spectral.latency_samples()
            + maximizer.latency_samples()
            + oversampling::LATENCY_SAMPLES;
        let (match_worker, match_audio) = MatchWorker::new(params.clone(), learn.clone(), rate);
        let assistant_worker = AssistantWorker::new(params.clone(), assistant.clone(), rate);
        let (compare_worker, compare_mixer) =
            compare::new(params.clone(), compare.clone(), rate, latency, offline, analysis::POLL_INTERVAL);
        let workers = Workers { match_eq: match_worker, assistant: assistant_worker, compare: compare_worker };
        let (taps, thread) = analysis::start(rate, meters, workers);
        let engine = Self {
            taps,
            compare_mixer,
            match_eq,
            match_audio,
            spectral,
            equalizer: Equalizer::default(),
            equalizer_settings: [None; BAND_COUNT],
            samples_until_coefficient_update: 0,
            dynamic_eq: DynamicEq::new(rate),
            dynamics: MultibandCompressor::new(crossovers, rate),
            character: CharacterRack::new(crossovers, rate),
            exciter: Exciter::new(rate),
            imager: Imager::new(crossovers, rate),
            maximizer,
            dry_input: vec![[0.0; 2]; max_block],
            sample_rate: rate,
        };
        (engine, thread, latency)
    }

    fn process(&mut self, params: &MasteringParams, left: &mut [f32], right: &mut [f32], high_quality: bool) {
        self.capture_input(left, right);
        self.compare_mixer.apply_pending();
        self.match_audio.apply_pending(&mut self.match_eq);
        let match_audio = &mut self.match_audio;
        self.match_eq.process(left, right, |retired| match_audio.retire(retired));
        self.spectral.process(left, right, &params.spectral.settings());
        self.set_crossovers(params.dynamics.crossovers_hz());
        let mut block = BlockSettings::read(params, high_quality);
        for (index, (left, right)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
            self.update_equalizer(params);
            let processed = self.process_frame(params, &mut block, [*left, *right]);
            // Meters always see the master, whatever is being auditioned.
            self.taps.push_output(processed);
            let dry = self.dry_input.get(index).copied().unwrap_or(processed);
            [*left, *right] = self.compare_mixer.mix(dry, processed);
        }
    }

    /// Feeds the input meters and keeps the dry block for the comparison. Hosts never exceed
    /// `max_buffer_size`; anything beyond the scratch is left processed.
    fn capture_input(&mut self, left: &[f32], right: &[f32]) {
        for ((left, right), dry) in left.iter().zip(right).zip(self.dry_input.iter_mut()) {
            self.taps.push_input([*left, *right]);
            *dry = [*left, *right];
        }
    }

    fn set_crossovers(&mut self, crossovers: [f32; crossover::CROSSOVER_COUNT]) {
        self.dynamics.set_crossovers(crossovers);
        self.character.set_crossovers(crossovers);
        self.exciter.set_crossovers(crossovers);
        self.imager.set_crossovers(crossovers);
    }

    /// Redesigns the EQ bands that changed, every `COEFFICIENT_UPDATE_INTERVAL` samples.
    fn update_equalizer(&mut self, params: &MasteringParams) {
        if self.samples_until_coefficient_update == 0 {
            self.samples_until_coefficient_update = COEFFICIENT_UPDATE_INTERVAL;
            for (index, band) in params.equalizer_bands.iter().enumerate() {
                let settings = band.next_settings();
                if self.equalizer_settings[index] != Some(settings) {
                    self.equalizer_settings[index] = Some(settings);
                    self.equalizer.set_band(index, &settings, self.sample_rate);
                }
            }
        }
        self.samples_until_coefficient_update -= 1;
    }

    /// One frame through EQ, dynamic EQ, dynamics, character, exciter, imager and maximizer.
    fn process_frame(&mut self, params: &MasteringParams, block: &mut BlockSettings, frame: [f32; 2]) -> [f32; 2] {
        let mut frame = self.equalizer.process(frame);
        frame = self.dynamic_eq.process(frame, &block.dynamic_eq);
        if block.dynamics_enabled {
            for (settings, band) in block.dynamics.iter_mut().zip(&params.dynamics.bands) {
                settings.makeup_db = band.next_makeup_db();
            }
            frame = self.dynamics.process(frame, &block.dynamics);
        }
        frame = self.character.process(frame, &block.character);
        frame = match (block.exciter_enabled, block.high_quality) {
            (true, true) => self.exciter.process(frame, &block.exciter),
            (true, false) => self.exciter.process_without_oversampling(frame, &block.exciter),
            (false, _) => self.exciter.bypass(frame),
        };
        frame = self.imager.process(frame, &block.imager);
        let settings = MaximizerSettings {
            drive_db: params.maximizer_gain.smoothed.next(),
            ceiling_db: params.maximizer_ceiling.value(),
            release_ms: params.maximizer_release.value(),
            character: params.maximizer_character.value().into(),
            true_peak: block.high_quality,
        };
        let output_gain = params.output_gain.smoothed.next();
        self.maximizer.process(frame, &settings).map(|sample| sample * output_gain)
    }

    fn publish_gain_reduction(&mut self, meters: &GainReductionMeters) {
        gain_reduction::publish(&meters.maximizer, self.maximizer.take_gain_reduction_db());
        for (meter, reduction) in meters.dynamics.iter().zip(self.dynamics.take_gain_reduction_db()) {
            gain_reduction::publish(meter, reduction);
        }
        let character = self.character.take_gain_reduction_db();
        gain_reduction::publish(&meters.vintage_comp, character.vintage_comp_db);
        gain_reduction::publish(&meters.vintage_limiter, character.vintage_limiter_db);
        for (meter, reduction) in meters.dynamic_eq.iter().zip(self.dynamic_eq.take_gain_reduction_db()) {
            gain_reduction::publish(meter, reduction);
        }
    }
}

impl ClapPlugin for Polish {
    const CLAP_ID: &'static str = "audio.polish.mastering";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Mastering with reference matching");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Stereo,
        ClapFeature::Mastering,
    ];
}

impl Vst3Plugin for Polish {
    const VST3_CLASS_ID: [u8; 16] = *b"PolishMastering1";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Mastering];
}

nice_export_clap!(Polish);
nice_export_vst3!(Polish);

#[cfg(test)]
mod tests {
    use super::*;
    use polish_ui::testing::{DirectGui, assert_settings_within};

    /// Half the 0.1 step of the gain and time knobs: presets come from measured curves, off the grid.
    const STEP_ERROR: f64 = 0.05;

    #[test]
    fn presets_set_every_parameter() {
        for preset in polish_dsp::presets::built_in() {
            let params = MasteringParams::default();
            params.apply(&ParamSetter::new(&DirectGui), &preset.settings);
            assert_settings_within(&preset.name(), &params.settings(), &preset.settings, STEP_ERROR);
        }
    }

    #[test]
    fn extreme_settings_keep_the_output_finite() {
        use polish_ui::testing::{STRESS_CASES, STRESS_RATES, STRESS_SECONDS, assert_stress_frame, set_stress_case, stress_frame};
        for case in 0..STRESS_CASES {
            let params = MasteringParams::default();
            set_stress_case(&params, case);
            for rate in STRESS_RATES {
                let input: Vec<_> = (0..(STRESS_SECONDS * rate) as usize).map(|index| stress_frame(index, rate).map(|x| x as f32)).collect();
                let output = polish_dsp::chain::render_aligned(&input, rate as f32, &params.settings());
                for (index, frame) in output.into_iter().enumerate() {
                    assert_stress_frame("mastering", case, rate, index, frame.map(f64::from));
                }
            }
        }
    }

    /// Runs `input` through the real audio-thread path (`Engine::process`) in host-sized blocks.
    fn render_engine(params: &Arc<MasteringParams>, input: &[[f32; 2]], high_quality: bool) -> (Vec<[f32; 2]>, usize) {
        const RATE: f32 = 48_000.0;
        const BLOCK: usize = 512;
        let (mut engine, _thread, latency) = Engine::new(
            params,
            Arc::default(),
            &Arc::default(),
            &Arc::default(),
            &Arc::default(),
            RATE,
            BLOCK,
            true,
        );
        // Hosts reset the smoothers to the current values on activation; do the same here.
        for param in [&params.maximizer_gain, &params.output_gain] {
            param.smoothed.reset(param.value());
        }
        for band in &params.equalizer_bands {
            for param in [&band.frequency, &band.gain, &band.q] {
                param.smoothed.reset(param.value());
            }
        }
        let mut output = Vec::with_capacity(input.len());
        for block in input.chunks(BLOCK) {
            let mut left: Vec<f32> = block.iter().map(|frame| frame[0]).collect();
            let mut right: Vec<f32> = block.iter().map(|frame| frame[1]).collect();
            engine.process(params, &mut left, &mut right, high_quality);
            output.extend(left.into_iter().zip(right).map(|(l, r)| [l, r]));
        }
        (output, latency)
    }

    /// Golden Age (2026-11-30): a default chain with every module off but Match EQ (no curves)
    /// and the EQ bands at 0 dB must neither add level nor pass the maximizer's ceiling.
    #[test]
    fn neutral_chain_is_unity_and_never_passes_the_ceiling() {
        const SECONDS: usize = 3;
        let params = Arc::new(MasteringParams::default());
        let ceiling = util::db_to_gain(params.maximizer_ceiling.value());
        let mut seed: u32 = 0x2468_ace1;
        let mut white = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        };
        // Noise peaking near +6 dBFS: far louder than any mix, so the maximizer must work.
        let loud: Vec<[f32; 2]> = (0..SECONDS * 48_000).map(|_| [white() * 2.0, white() * 2.0]).collect();
        let quiet: Vec<[f32; 2]> = loud.iter().map(|frame| frame.map(|sample| sample * 0.05)).collect();

        for high_quality in [true, false] {
            let (output, _) = render_engine(&params, &loud, high_quality);
            let peak = output.iter().flatten().fold(0.0f32, |peak, sample| peak.max(sample.abs()));
            assert!(peak <= ceiling + 1e-6, "high quality {high_quality}: peak {peak} over ceiling {ceiling}");

            let (output, latency) = render_engine(&params, &quiet, high_quality);
            let settled = 48_000;
            let rms = |frames: &[[f32; 2]]| {
                (frames.iter().map(|frame| f64::from(frame[0]).powi(2)).sum::<f64>() / frames.len() as f64).sqrt()
            };
            let gain_db = 20.0 * (rms(&output[settled + latency..]) / rms(&quiet[settled..quiet.len() - latency])).log10();
            assert!(gain_db.abs() < 0.1, "high quality {high_quality}: neutral chain changed the level by {gain_db:.2} dB");
        }
    }
}
