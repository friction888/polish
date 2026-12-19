//! Moves audio off the real-time thread for metering and Match EQ work.
//!
//! The audio thread pushes stereo frames into lock-free rings (dropping frames when full);
//! a background thread drains them into loudness meters, publishes a snapshot for the GUI and
//! drives the Match EQ worker (Learn capture, kernel building).

use crate::assistant_worker::AssistantWorker;
use crate::compare::CompareWorker;
use crate::match_worker::MatchWorker;
use atomic_float::AtomicF32;
use polish_dsp::imager::CorrelationMeter;
use polish_dsp::loudness::{LoudnessMeter, LoudnessReading};
use polish_dsp::spectrum::{DISPLAY_POINTS, FLOOR_DB, SpectrumAnalyzer};
pub use polish_ui::analysis::{AnalysisThread, POLL_INTERVAL, Taps as AnalysisTaps};
use polish_ui::analysis;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};


#[derive(Clone, Copy, Debug)]
pub struct MeterSnapshot {
    pub input: LoudnessReading,
    pub output: LoudnessReading,
    /// Input (before processing) and output spectra at `polish_dsp::spectrum::display_frequencies()`, in dBFS.
    pub input_spectrum_db: [f32; DISPLAY_POINTS],
    pub output_spectrum_db: [f32; DISPLAY_POINTS],
    /// Output stereo correlation, -1..+1.
    pub output_correlation: f32,
}

impl Default for MeterSnapshot {
    fn default() -> Self {
        Self {
            input: LoudnessReading::default(),
            output: LoudnessReading::default(),
            input_spectrum_db: [FLOOR_DB; DISPLAY_POINTS],
            output_spectrum_db: [FLOOR_DB; DISPLAY_POINTS],
            output_correlation: 1.0,
        }
    }
}

/// Shared between the analysis thread and the GUI. The audio thread never touches it.
#[derive(Default)]
pub struct SharedMeters {
    snapshot: Mutex<MeterSnapshot>,
    reset_requested: AtomicBool,
    sample_rate: AtomicF32,
    /// Set by the editor while its window is open; display-only analysis is skipped otherwise.
    pub editor_open: AtomicBool,
}

impl SharedMeters {
    /// Host sample rate, needed by the GUI to draw digital filter responses; 0 before activation.
    pub fn sample_rate(&self) -> f32 {
        self.sample_rate.load(Ordering::Relaxed)
    }

    pub fn snapshot(&self) -> MeterSnapshot {
        *self.snapshot.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn request_reset(&self) {
        self.reset_requested.store(true, Ordering::Relaxed);
    }
}

/// Background work fed with the plugin input, run on the analysis thread.
pub struct Workers {
    pub match_eq: MatchWorker,
    pub assistant: AssistantWorker,
    pub compare: CompareWorker,
}

pub fn start(sample_rate: f32, shared: Arc<SharedMeters>, mut workers: Workers) -> (AnalysisTaps, AnalysisThread) {
    shared.sample_rate.store(sample_rate, Ordering::Relaxed);
    let rate = sample_rate as u32;
    let mut input_meter = LoudnessMeter::new(rate);
    let mut output_meter = LoudnessMeter::new(rate);
    let mut input_spectrum = SpectrumAnalyzer::new(sample_rate);
    let mut output_spectrum = SpectrumAnalyzer::new(sample_rate);
    let mut output_correlation = CorrelationMeter::new(sample_rate);
    analysis::spawn("polish-analysis", sample_rate, move |rings| {
        if shared.reset_requested.swap(false, Ordering::Relaxed) {
            input_meter.reset();
            output_meter.reset();
        }
        // The spectra are only drawn; skip them while the window is closed.
        let editor_open = shared.editor_open.load(Ordering::Relaxed);
        rings.drain_input(|frames| {
            input_meter.add_interleaved(frames);
            if editor_open {
                input_spectrum.add_interleaved(frames);
            }
            workers.match_eq.on_input(frames);
            workers.assistant.on_input(frames);
        });
        rings.drain_output(|frames| {
            output_meter.add_interleaved(frames);
            if editor_open {
                output_spectrum.add_interleaved(frames);
            }
            output_correlation.add_interleaved(frames);
        });
        let snapshot = MeterSnapshot {
            input: input_meter.reading(),
            output: output_meter.reading(),
            input_spectrum_db: input_spectrum.display_db(),
            output_spectrum_db: output_spectrum.display_db(),
            output_correlation: output_correlation.correlation(),
        };
        *shared.snapshot.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = snapshot;
        workers.compare.tick(&snapshot);
        workers.match_eq.tick();
        workers.assistant.tick();
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const RATE: f32 = 48_000.0;
    const BLOCK_FRAMES: usize = 4_800;
    const TIMEOUT: Duration = Duration::from_secs(5);

    #[test]
    fn frames_pushed_on_audio_side_reach_the_meter_snapshot() {
        let shared = Arc::new(SharedMeters::default());
        let params = Arc::new(crate::MasteringParams::default());
        let (match_eq, _audio_side) = MatchWorker::new(params.clone(), Default::default(), RATE);
        let assistant = AssistantWorker::new(params.clone(), Default::default(), RATE);
        let (compare, _mixer) = crate::compare::new(params, Default::default(), RATE, 0, false, POLL_INTERVAL);
        let (mut taps, _thread) = start(RATE, shared.clone(), Workers { match_eq, assistant, compare });
        // -23 dBFS 1 kHz stereo sine reads -23 LUFS (EBU Tech 3341 case 1).
        let amplitude = 10f32.powf(-23.0 / 20.0);
        let total_frames = 5 * RATE as usize;

        for start_frame in (0..total_frames).step_by(BLOCK_FRAMES) {
            for n in start_frame..start_frame + BLOCK_FRAMES {
                let sample = amplitude * (std::f32::consts::TAU * 1_000.0 * n as f32 / RATE).sin();
                taps.push_output([sample, sample]);
            }
            // Pace like real time so the 1 s ring never overflows.
            std::thread::sleep(POLL_INTERVAL * 2);
        }

        let deadline = Instant::now() + TIMEOUT;
        loop {
            let integrated = shared.snapshot().output.integrated_lufs;
            if (integrated + 23.0).abs() <= 0.1 {
                break;
            }
            assert!(Instant::now() < deadline, "integrated stuck at {integrated}");
            std::thread::sleep(POLL_INTERVAL);
        }
    }
}
