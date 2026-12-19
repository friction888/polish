//! The background analysis every Polish plugin runs: the audio thread pushes its input and output
//! frames into lock-free rings, and a thread drains them every 20 ms for meters, spectra and
//! measurements. Plugins add their own work in the `tick` they pass to [`spawn`].

use polish_dsp::units::gain_to_db_f32;
use polish_dsp::spectrum::{DISPLAY_POINTS, SpectrumAnalyzer};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const STEREO: usize = 2;
const RING_SECONDS: usize = 1;
pub const POLL_INTERVAL: Duration = Duration::from_millis(20);
/// Settings must stay unchanged this long before they are measured (a knob drag is one measurement).
pub const SETTLE_TIME: Duration = Duration::from_millis(150);
/// Level meters: RMS over ~300 ms, as on a VU-style bar.
const RMS_SECONDS: f32 = 0.3;
const PEAK_FALL_DB_PER_POLL: f32 = 0.6;
pub const METER_FLOOR_DB: f32 = -70.0;

/// Audio-thread side: real-time safe, never blocks or allocates. A full ring drops whole frames.
pub struct Taps {
    input: Producer<f32>,
    output: Producer<f32>,
}

impl Taps {
    pub fn push_input(&mut self, frame: [f32; STEREO]) {
        push_frame(&mut self.input, frame);
    }

    pub fn push_output(&mut self, frame: [f32; STEREO]) {
        push_frame(&mut self.output, frame);
    }

    pub fn push(&mut self, input: [f32; STEREO], output: [f32; STEREO]) {
        self.push_input(input);
        self.push_output(output);
    }
}

/// Pushes one whole stereo frame, or drops it when the ring is full (for extra rings a plugin keeps).
pub fn push_frame(ring: &mut Producer<f32>, frame: [f32; STEREO]) {
    if ring.slots() >= STEREO {
        for sample in frame {
            let _ = ring.push(sample);
        }
    }
}

/// Analysis-thread side of the rings.
pub struct Rings {
    input: Consumer<f32>,
    output: Consumer<f32>,
}

impl Rings {
    /// Hands every complete interleaved input frame waiting to `consume` (in up to two slices).
    pub fn drain_input(&mut self, consume: impl FnMut(&[f32])) {
        drain(&mut self.input, consume);
    }

    pub fn drain_output(&mut self, consume: impl FnMut(&[f32])) {
        drain(&mut self.output, consume);
    }
}

/// Hands every complete interleaved frame waiting in `ring` to `consume` (in up to two slices).
pub fn drain(ring: &mut Consumer<f32>, mut consume: impl FnMut(&[f32])) {
    let whole_frames = ring.slots() / STEREO * STEREO;
    if let Ok(chunk) = ring.read_chunk(whole_frames) {
        let (first, second) = chunk.as_slices();
        consume(first);
        consume(second);
        chunk.commit_all();
    }
}

/// Stops and joins the thread when dropped.
pub struct AnalysisThread {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for AnalysisThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Starts the analysis thread `name`, calling `tick` every [`POLL_INTERVAL`] until the returned
/// [`AnalysisThread`] is dropped. The rings hold one second at `sample_rate`.
pub fn spawn(name: &str, sample_rate: f32, mut tick: impl FnMut(&mut Rings) + Send + 'static) -> (Taps, AnalysisThread) {
    let capacity = sample_rate as usize * STEREO * RING_SECONDS;
    let (input_producer, input_consumer) = RingBuffer::new(capacity);
    let (output_producer, output_consumer) = RingBuffer::new(capacity);
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let mut rings = Rings { input: input_consumer, output: output_consumer };
    let handle = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            while !thread_stop.load(Ordering::Relaxed) {
                tick(&mut rings);
                std::thread::sleep(POLL_INTERVAL);
            }
        })
        .expect("spawning the analysis thread");
    (Taps { input: input_producer, output: output_producer }, AnalysisThread { stop, handle: Some(handle) })
}

/// Spectrum, RMS and falling peak of one side (input or output) of a plugin.
pub struct SideMeter {
    spectrum: SpectrumAnalyzer,
    power: f32,
    /// Largest sample since the last reading.
    poll_peak: f32,
    peak_db: f32,
    rms_coefficient: f32,
}

/// One side's reading, for the GUI.
#[derive(Clone, Copy, Debug)]
pub struct SideReading {
    pub spectrum_db: [f32; DISPLAY_POINTS],
    pub rms_db: f32,
    pub peak_db: f32,
}

impl Default for SideReading {
    fn default() -> Self {
        Self { spectrum_db: [polish_dsp::spectrum::FLOOR_DB; DISPLAY_POINTS], rms_db: METER_FLOOR_DB, peak_db: METER_FLOOR_DB }
    }
}

impl SideMeter {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            spectrum: SpectrumAnalyzer::new(sample_rate),
            power: 0.0,
            poll_peak: 0.0,
            peak_db: METER_FLOOR_DB,
            rms_coefficient: (-1.0 / (RMS_SECONDS * sample_rate)).exp(),
        }
    }

    /// Interleaved stereo frames, e.g. each slice `Rings::drain_input` hands over. The spectrum is
    /// only for drawing, so it is skipped while `editor_open` is false; the levels always run.
    pub fn add(&mut self, frames: &[f32], editor_open: bool) {
        if editor_open {
            self.spectrum.add_interleaved(frames);
        }
        for frame in frames.as_chunks::<STEREO>().0 {
            let power = 0.5 * (frame[0] * frame[0] + frame[1] * frame[1]);
            self.power = power + (self.power - power) * self.rms_coefficient;
            self.poll_peak = self.poll_peak.max(frame[0].abs()).max(frame[1].abs());
        }
    }

    /// Call once per poll: the peak holds the poll's largest sample and otherwise falls slowly.
    pub fn finish_poll(&mut self) -> SideReading {
        self.peak_db = to_db(std::mem::take(&mut self.poll_peak)).max(self.peak_db - PEAK_FALL_DB_PER_POLL);
        SideReading { spectrum_db: self.spectrum.display_db(), rms_db: 10.0 * self.power.max(1e-12).log10(), peak_db: self.peak_db }
    }
}

fn to_db(amplitude: f32) -> f32 {
    gain_to_db_f32(amplitude.max(1e-6)).max(METER_FLOOR_DB)
}

/// Runs a measurement once settings have stopped changing for [`SETTLE_TIME`].
pub struct Settled<S> {
    measured: Option<S>,
    pending: Option<(S, Instant)>,
}

impl<S: PartialEq + Clone> Settled<S> {
    /// `measured`: the settings the current readout already belongs to.
    pub fn new(measured: Option<S>) -> Self {
        Self { measured, pending: None }
    }

    /// Call every poll; returns the settings to measure now, once they have settled.
    pub fn poll(&mut self, current: S) -> Option<S> {
        if self.measured.as_ref() == Some(&current) {
            self.pending = None;
            return None;
        }
        match &self.pending {
            Some((waiting, since)) if *waiting == current && since.elapsed() >= SETTLE_TIME => {
                self.pending = None;
                self.measured = Some(current.clone());
                Some(current)
            }
            Some((waiting, _)) if *waiting == current => None,
            _ => {
                self.pending = Some((current, Instant::now()));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_pushed_on_the_audio_side_reach_the_tick() {
        let (seen_tx, seen_rx) = std::sync::mpsc::channel();
        let (mut taps, thread) = spawn("test-analysis", 1_000.0, move |rings| {
            rings.drain_input(|frames| {
                if !frames.is_empty() {
                    let _ = seen_tx.send(frames.to_vec());
                }
            });
        });
        taps.push_input([0.25, -0.5]);
        let frames = seen_rx.recv_timeout(Duration::from_secs(2)).expect("tick saw the frame");
        assert_eq!(frames, [0.25, -0.5]);
        drop(thread);
    }

    #[test]
    fn settled_waits_for_the_settings_to_stop_changing() {
        let mut settled = Settled::new(Some(1));
        assert_eq!(settled.poll(1), None, "already measured");
        assert_eq!(settled.poll(2), None, "just changed");
        std::thread::sleep(SETTLE_TIME + Duration::from_millis(20));
        assert_eq!(settled.poll(2), Some(2));
        assert_eq!(settled.poll(2), None, "measured once");
    }

    #[test]
    fn side_meter_reads_a_full_scale_sine_near_minus_three_db() {
        let rate = 48_000.0;
        let mut meter = SideMeter::new(rate);
        let frames: Vec<f32> = (0..48_000).flat_map(|n| {
            let x = (std::f32::consts::TAU * 1_000.0 * n as f32 / rate).sin();
            [x, x]
        }).collect();
        meter.add(&frames, true);
        let reading = meter.finish_poll();
        assert!((reading.rms_db + 3.0).abs() < 0.3, "{}", reading.rms_db);
        assert!(reading.peak_db.abs() < 0.1, "{}", reading.peak_db);
    }
}
