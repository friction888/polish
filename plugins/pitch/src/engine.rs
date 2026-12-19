//! The engine: capture mode, analysis and rendering on one background thread, playback on the audio thread.
//!
//! Capture records the take while the host plays it, placing samples at the host's song position, then the
//! engine finds its notes, renders the session and hands the mix to the audio thread, which plays it at the
//! song position (or at the plugin's own playhead when PLAY is on and the host is stopped), so loops and jumps
//! stay in sync (`architecture.md` §3). Old mixes go back through a second ring so the audio thread never
//! frees memory.

use crate::import;
use crate::notes::{self, FRAME_SECONDS};
use crate::params::PitchParams;
use crate::render::{Mix, Renderer, Source};
use crate::session::Session;
use crate::reaper::Clip;
use crate::take::{self, Take, TakeBuilder, TakeRef};
use std::collections::HashMap;
use atomic_float::{AtomicF32, AtomicF64};
use rtrb::{Consumer, Producer, RingBuffer};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Two seconds of samples between the audio thread and the engine thread, which drains it every 20 ms.
const SAMPLE_RING_SECONDS: usize = 2;
const STEP_EVERY: Duration = Duration::from_millis(20);
/// Tempo reports in flight: one per block, drained every 20 ms.
const TEMPO_RING: usize = 4_096;
/// Mixes in flight between the threads; one is normal.
const MIX_RING: usize = 8;
/// Harvest gets 100 ms of audio around a re-sung stretch, so its edges are measured like the rest.
const HARVEST_MARGIN_FRAMES: usize = 20;
/// The debug start state's take is never saved.
const DEMO_ID: &str = "demo";
/// The mix is written next to the take once the session has rested this long (not during a drag).
const SAVE_MIX_AFTER: Duration = Duration::from_secs(1);
/// How often an open window looks for a clip handed over by the REAPER script.
const REQUEST_CHECK_EVERY: Duration = Duration::from_millis(250);
/// Waveform detail: across the loading grid, and in a clip's card on the start screen.
const LOADING_PEAKS: usize = 1_200;
pub const CARD_PEAKS: usize = 120;

/// A file being loaded, for the editor's loading screen.
pub struct Loading {
    pub name: String,
    pub seconds: f64,
    pub peaks: Vec<f32>,
    pub started: Instant,
}

/// What the editor draws besides the session: the pitch curve and the take's place on the timeline.
pub struct View {
    /// Tempo and beat position for QUANTIZE TIME, if the host gave them while capturing.
    pub grid: Option<take::Grid>,
    /// Hz per 5 ms frame, 0 = unvoiced.
    pub f0: Vec<f64>,
    /// dBFS per frame.
    pub levels: Vec<f64>,
    pub start: i64,
    pub rate: u32,
}

impl View {
    pub fn seconds(&self) -> f64 {
        self.f0.len() as f64 * FRAME_SECONDS
    }

    pub fn start_seconds(&self) -> f64 {
        self.start as f64 / self.rate as f64
    }
}

/// State shared by the audio thread, the engine thread and the editor.
#[derive(Default)]
pub struct Shared {
    pub editor_open: AtomicBool,
    /// Set by the editor's CAPTURE button; cleared by the audio thread when the host stops.
    pub armed: AtomicBool,
    /// Samples are being captured right now.
    pub capturing: AtomicBool,
    /// The audio thread finished a capture; the engine thread builds the take.
    ended: AtomicBool,
    /// Samples lost because the ring was full (the engine thread fell behind).
    pub dropped: AtomicUsize,
    /// Armed and playing, but the host reports no song position, so nothing can be placed.
    pub no_position: AtomicBool,
    /// Length of the capture so far.
    pub capture_seconds: AtomicF32,
    /// The next capture starts a new take instead of singing over the current one (SHIFT-CAPTURE).
    pub replace_take: AtomicBool,
    /// Plays the original take instead of the edits.
    pub bypass: AtomicBool,
    /// The plugin's own transport, used while the host is stopped (PLAY, LOOP, hearing a dragged note).
    pub play: AtomicBool,
    pub looping: AtomicBool,
    pub loop_start: AtomicI64,
    pub loop_end: AtomicI64,
    /// Where playback is (timeline samples), and whether anything is playing.
    pub playhead: AtomicI64,
    /// A new playhead position from the editor, taken by the plugin's own transport when `seeking` is set.
    pub seek: AtomicI64,
    pub seeking: AtomicBool,
    pub sounding: AtomicBool,
    /// Rendering, so the editor can say so.
    pub rendering: AtomicBool,
    /// A problem to show in the editor (empty when all is well). Never touched by the audio thread.
    pub problem: Mutex<String>,
    pub view: Mutex<Option<Arc<View>>>,
    /// A file to load in place of a capture (LOAD WAV…, a clip's OPEN).
    pub load: Mutex<Option<import::Request>>,
    /// The file being loaded, how far the analysis is (0–1), and CANCEL.
    pub loading: Mutex<Option<Arc<Loading>>>,
    pub load_progress: AtomicF32,
    pub cancel_load: AtomicBool,
    /// The audio clips on the plugin's track, asked from REAPER; `None` outside REAPER.
    pub clips: Mutex<Option<Vec<Clip>>>,
    /// REAPER's edit cursor in song seconds while it is stopped (`None` while it plays, or outside REAPER).
    pub host_cursor: Mutex<Option<f64>>,
    /// Their waveforms, by [`Clip::key`] (empty when the file can't be read).
    pub clip_peaks: Mutex<HashMap<String, Arc<Vec<f32>>>>,
    /// The host's last song position, tempo and quarter-note position, so a loaded file starts at the cursor.
    host_position: AtomicI64,
    host_position_known: AtomicBool,
    host_tempo: AtomicF64,
    host_beats: AtomicF64,
    current_id: Mutex<Option<String>>,
}

impl Shared {
    fn report(&self, problem: impl Into<String>) {
        *self.problem.lock().unwrap() = problem.into();
    }

    /// The take this plugin plays now (cleanup never touches it).
    pub fn take_id(&self) -> Option<String> {
        self.current_id.lock().unwrap().clone()
    }

    pub fn view(&self) -> Option<Arc<View>> {
        self.view.lock().unwrap().clone()
    }
}

/// The audio thread's end: records while armed and the host plays, plays the mix otherwise.
pub struct AudioSide {
    rate: u32,
    samples: Producer<(i64, f32)>,
    tempo: Producer<(i64, f64, f64)>,
    incoming: Consumer<Arc<Mix>>,
    retired: Producer<Arc<Mix>>,
    mix: Option<Arc<Mix>>,
    was_capturing: bool,
    /// The plugin's own playhead while the host is stopped.
    inside: Option<i64>,
}

impl AudioSide {
    /// `position` is the host's song position of the block's first sample.
    /// `beats` is the host's (tempo, beat position) at the block's first sample, when it has them.
    #[cfg(test)]
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], position: Option<i64>, beats: Option<(f64, f64)>, host_playing: bool, shared: &Shared) {
        self.process_looped(left, right, position, beats, None, host_playing, shared);
    }

    /// As [`AudioSide::process`]; `loop_range` is the host's active loop (start, end) in samples, so a block
    /// that runs past the loop end continues from the loop start (hosts don't always split blocks there).
    #[allow(clippy::too_many_arguments)]
    pub fn process_looped(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        position: Option<i64>,
        beats: Option<(f64, f64)>,
        loop_range: Option<(i64, i64)>,
        host_playing: bool,
        shared: &Shared,
    ) {
        let song = |offset: usize, start: i64| {
            let at = start + offset as i64;
            match loop_range {
                Some((loop_start, loop_end)) if loop_end > loop_start && start < loop_end && at >= loop_end => loop_start + (at - loop_end),
                _ => at,
            }
        };
        self.receive_new_mix();
        if let Some(start) = position {
            shared.host_position.store(start, Ordering::Relaxed);
            shared.host_position_known.store(true, Ordering::Relaxed);
        }
        if let Some((tempo, at)) = beats {
            shared.host_tempo.store(tempo, Ordering::Relaxed);
            shared.host_beats.store(at, Ordering::Relaxed);
        }
        let armed = shared.armed.load(Ordering::Relaxed);
        shared.no_position.store(armed && host_playing && position.is_none(), Ordering::Relaxed);
        let capturing = armed && host_playing && position.is_some();
        shared.capturing.store(capturing, Ordering::Relaxed);

        // The tempo map, once per captured block (dropped silently if the engine falls behind).
        if let (true, Some(start), Some((tempo, at))) = (capturing, position, beats) {
            let _ = self.tempo.push((start, at, tempo));
        }
        if let (true, Some(start)) = (capturing, position) {
            // The input passes through unchanged so the singer is heard while capturing.
            for (offset, (left, right)) in left.iter().zip(right.iter()).enumerate() {
                if self.samples.push((song(offset, start), 0.5 * (left + right))).is_err() {
                    shared.dropped.fetch_add(1, Ordering::Relaxed);
                }
            }
        } else if self.was_capturing {
            shared.ended.store(true, Ordering::Release);
            if !host_playing {
                shared.armed.store(false, Ordering::Relaxed);
            }
        }
        self.was_capturing = capturing;
        if armed {
            shared.sounding.store(false, Ordering::Relaxed);
            return;
        }

        let Some(mix) = self.mix.clone() else {
            return;
        };
        if mix.rate != self.rate {
            return; // only between a rate change and the new mix arriving
        }
        let bypass = shared.bypass.load(Ordering::Relaxed);
        if host_playing && let Some(start) = position {
            self.inside = None;
            shared.playhead.store(start, Ordering::Relaxed);
            shared.sounding.store(true, Ordering::Relaxed);
            for (offset, (left, right)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
                if let Some(sample) = mix.at(song(offset, start), bypass) {
                    (*left, *right) = sample;
                }
            }
            return;
        }
        if !shared.play.load(Ordering::Relaxed) {
            self.inside = None;
            shared.sounding.store(false, Ordering::Relaxed);
            return;
        }
        // The plugin's own transport: plays the mix (silence elsewhere), looping if asked.
        let looping = shared.looping.load(Ordering::Relaxed);
        let (loop_start, loop_end) = (shared.loop_start.load(Ordering::Relaxed), shared.loop_end.load(Ordering::Relaxed));
        let mut playhead = if shared.seeking.swap(false, Ordering::Acquire) {
            shared.seek.load(Ordering::Relaxed)
        } else {
            self.inside.unwrap_or_else(|| shared.playhead.load(Ordering::Relaxed))
        };
        for (left, right) in left.iter_mut().zip(right.iter_mut()) {
            if looping && loop_end > loop_start && (playhead >= loop_end || playhead < loop_start) {
                playhead = loop_start;
            }
            (*left, *right) = mix.at(playhead, bypass).unwrap_or((0.0, 0.0));
            playhead += 1;
        }
        if !looping && playhead >= mix.start + mix.len() as i64 {
            shared.play.store(false, Ordering::Relaxed);
            playhead = mix.start;
        }
        self.inside = Some(playhead);
        shared.playhead.store(playhead, Ordering::Relaxed);
        shared.sounding.store(true, Ordering::Relaxed);
    }

    fn receive_new_mix(&mut self) {
        while let Ok(new) = self.incoming.pop() {
            if let Some(old) = self.mix.replace(new)
                && let Err(rtrb::PushError::Full(old)) = self.retired.push(old)
            {
                // Never free on the audio thread; with 8 slots this does not happen in practice.
                std::mem::forget(old);
            }
        }
    }
}

/// Builds takes, analyses and renders them. Stops and joins when dropped.
pub struct EngineThread {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for EngineThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// The take as the engine holds it.
struct Loaded {
    reference: TakeRef,
    original: Arc<Vec<f32>>,
    source: Source,
}

struct Worker {
    rate: u32,
    params: Arc<PitchParams>,
    shared: Arc<Shared>,
    samples: Consumer<(i64, f32)>,
    tempo: Consumer<(i64, f64, f64)>,
    /// (song position, beats, tempo) per captured block.
    tempo_blocks: Vec<(i64, f64, f64)>,
    outgoing: Producer<Arc<Mix>>,
    retired: Consumer<Arc<Mix>>,
    builder: TakeBuilder,
    /// The take the state named when last checked.
    followed: Option<TakeRef>,
    loaded: Option<Loaded>,
    renderer: Renderer,
    /// Hash of the session the audio thread's mix was made from, and when it changed.
    rendered: Option<u64>,
    unsaved_since: Option<Instant>,
    mix: Option<Arc<Mix>>,
    next_request_check: Instant,
}

fn sides(rate: u32, params: Arc<PitchParams>, shared: Arc<Shared>) -> (AudioSide, Worker) {
    let (sample_tx, sample_rx) = RingBuffer::new(SAMPLE_RING_SECONDS * rate as usize);
    let (tempo_tx, tempo_rx) = RingBuffer::new(TEMPO_RING);
    let (mix_tx, mix_rx) = RingBuffer::new(MIX_RING);
    let (retired_tx, retired_rx) = RingBuffer::new(MIX_RING);
    let audio = AudioSide { rate, samples: sample_tx, tempo: tempo_tx, incoming: mix_rx, retired: retired_tx, mix: None, was_capturing: false, inside: None };
    let worker = Worker {
        rate,
        params,
        shared,
        samples: sample_rx,
        tempo: tempo_rx,
        tempo_blocks: Vec::new(),
        outgoing: mix_tx,
        retired: retired_rx,
        builder: TakeBuilder::default(),
        followed: None,
        loaded: None,
        renderer: Renderer::default(),
        rendered: None,
        unsaved_since: None,
        mix: None,
        next_request_check: Instant::now(),
    };
    (audio, worker)
}

pub fn start(rate: u32, params: Arc<PitchParams>, shared: Arc<Shared>) -> (AudioSide, EngineThread) {
    let (audio, mut worker) = sides(rate, params, shared);
    // Load the saved take and its mix before the first block: an offline render can finish before the
    // thread's first pass, and activate() is allowed to take time.
    worker.follow_state();
    if polish_ui::editor::demo_mode("PITCH").is_some_and(|demo| demo.starts_with("editor")) && worker.loaded.is_none() {
        worker.install_demo();
    }
    worker.render_if_changed();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let handle = std::thread::Builder::new()
        .name("polish-pitch-engine".into())
        .spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                // A bug in one step must not stop capturing and rendering for good: report it and go on.
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| worker.step())).is_err() {
                    worker.shared.report("Polish Pitch hit an internal error; the last edit may not play. Please report it.");
                    worker.rendered = None;
                }
                std::thread::sleep(STEP_EVERY);
            }
        })
        .expect("engine thread starts");
    (audio, EngineThread { stop, handle: Some(handle) })
}

fn session_hash(session: &Session) -> u64 {
    let mut hasher = DefaultHasher::new();
    serde_json::to_string(session).unwrap_or_default().hash(&mut hasher);
    hasher.finish()
}

impl Worker {
    fn step(&mut self) {
        let ended = self.shared.ended.swap(false, Ordering::Acquire);
        self.drain();
        if ended && let Some(take) = self.builder.finish(self.rate) {
            // Finding a long take's pitch takes a while (≈ 0.1 s per second of audio); say so meanwhile.
            self.shared.rendering.store(true, Ordering::Relaxed);
            self.keep(take);
            self.shared.rendering.store(false, Ordering::Relaxed);
        }
        if let Some(request) = self.load_request() {
            self.shared.rendering.store(true, Ordering::Relaxed);
            self.load_file(request);
            self.shared.rendering.store(false, Ordering::Relaxed);
        }
        self.follow_state();
        self.render_if_changed();
        self.save_mix_when_idle();
        self.draw_a_clip_waveform();
        while self.retired.pop().is_ok() {}
    }

    fn drain(&mut self) {
        while let Ok((position, sample)) = self.samples.pop() {
            self.builder.write(position, sample);
        }
        while let Ok(block) = self.tempo.pop() {
            self.tempo_blocks.push(block);
        }
        if self.shared.capturing.load(Ordering::Relaxed) {
            self.shared.capture_seconds.store(self.builder.len() as f32 / self.rate as f32, Ordering::Relaxed);
        }
    }

    /// A finished capture: sung over the current take (edits elsewhere stay), or a new take when there is
    /// none or SHIFT-CAPTURE asked for one.
    fn keep(&mut self, take: Take) {
        let replace = self.shared.replace_take.swap(false, Ordering::Relaxed);
        if !replace && let Some(loaded) = &self.loaded {
            let old = Take { start: loaded.reference.start_at(self.rate), rate: self.rate, samples: loaded.original.as_ref().clone() };
            let old_f0 = loaded.source.f0.clone();
            let old_grid = loaded.reference.grid.clone();
            self.add_to_take(old, old_f0, old_grid, take);
            return;
        }
        let grid = self.captured_grid(take.start, take.rate);
        self.start_new_take(take, grid);
    }

    /// LOAD WAV…'s file, or a clip the REAPER script handed over while this window is open.
    fn load_request(&mut self) -> Option<import::Request> {
        if let Some(request) = self.shared.load.lock().unwrap().take() {
            return Some(request);
        }
        if !self.shared.editor_open.load(Ordering::Relaxed) || Instant::now() < self.next_request_check {
            return None;
        }
        self.next_request_check = Instant::now() + REQUEST_CHECK_EVERY;
        match import::claim_request(&import::request_path()?, std::time::SystemTime::now())? {
            Ok(request) => Some(request),
            Err(error) => {
                self.shared.report(format!("Couldn't read the clip from REAPER ({error})."));
                None
            }
        }
    }

    /// A new take from a file: placed where the request says, or at the host's cursor (with its tempo).
    fn load_file(&mut self, mut request: import::Request) {
        if request.position.is_none() {
            let known = self.shared.host_position_known.load(Ordering::Relaxed);
            let at = if known { self.shared.host_position.load(Ordering::Relaxed) as f64 / self.rate as f64 } else { 0.0 };
            request.position = Some(at);
            let tempo = self.shared.host_tempo.load(Ordering::Relaxed);
            if tempo > 0.0 {
                request.tempo = Some(tempo);
                request.beats = Some(self.shared.host_beats.load(Ordering::Relaxed));
            }
        }
        let (take, grid) = match import::read_take(&request, request.position.unwrap_or_default()) {
            Ok(read) => read,
            Err(error) => return self.shared.report(format!("Couldn't load {error}.")),
        };
        let name = request.path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let loading = Loading { name, seconds: take.samples.len() as f64 / take.rate as f64, peaks: import::peaks(&take.samples, LOADING_PEAKS), started: Instant::now() };
        self.shared.cancel_load.store(false, Ordering::Relaxed);
        *self.shared.loading.lock().unwrap() = Some(Arc::new(loading));
        self.tempo_blocks.clear();
        self.start_new_take(take, grid);
        *self.shared.loading.lock().unwrap() = None;
        self.shared.cancel_load.store(false, Ordering::Relaxed);
    }

    /// One clip's waveform for the start screen per step, so the cards fill in while the window stays live.
    fn draw_a_clip_waveform(&mut self) {
        let clips = self.shared.clips.lock().unwrap().clone().unwrap_or_default();
        let missing = {
            let peaks = self.shared.clip_peaks.lock().unwrap();
            clips.into_iter().find(|clip| clip.can_open() && !peaks.contains_key(&clip.key()))
        };
        let Some(clip) = missing else {
            return;
        };
        let request = clip.request();
        let peaks = import::read_take(&request, clip.position).map_or_else(|_| Vec::new(), |(take, _)| import::peaks(&take.samples, CARD_PEAKS));
        self.shared.clip_peaks.lock().unwrap().insert(clip.key(), Arc::new(peaks));
    }

    /// The tempo map this capture saw, counted from `start`; the next capture starts a new one.
    fn captured_grid(&mut self, start: i64, rate: u32) -> Option<take::Grid> {
        let grid = take::Grid::from_blocks(&self.tempo_blocks, start, rate);
        self.tempo_blocks.clear();
        grid
    }

    fn save_take(&self, reference: &TakeRef, take: &Take, f0: &[f64]) {
        match take::takes_folder() {
            Some(folder) => match take::save(&folder, &reference.id, take).and_then(|()| take::save_f0(&folder, &reference.id, f0)) {
                Ok(()) => self.shared.report(""),
                Err(error) => self.shared.report(format!("Couldn't save the take ({error}); it plays until REAPER closes.")),
            },
            None => self.shared.report("No data folder for takes; the take plays until REAPER closes."),
        }
    }

    /// `new` sung over `old`: its stretch replaces the audio there, pitch is found again only there (plus
    /// 100 ms each side for Harvest), the lead's notes there are found again, and every other note keeps its edits.
    fn add_to_take(&mut self, old: Take, old_f0: Vec<f64>, old_grid: Option<take::Grid>, new: Take) {
        let rate = self.rate;
        let (merged, shifted) = take::merge(&old, &new);
        let frame_of = |sample: i64| (sample - merged.start) as f64 / rate as f64 / FRAME_SECONDS;
        let frames = 1 + (merged.samples.len() as f64 / rate as f64 / FRAME_SECONDS) as usize;
        let mut f0 = vec![0.0; frames];
        for (index, &hz) in old_f0.iter().enumerate() {
            if let Some(slot) = f0.get_mut(index + shifted) {
                *slot = hz;
            }
        }
        let first = (frame_of(new.start).floor() as usize).min(frames);
        let last = (frame_of(new.start + new.samples.len() as i64).ceil() as usize).min(frames);
        // Harvest on the new stretch with a margin, starting on an even frame so it starts on a whole sample.
        let from = first.saturating_sub(HARVEST_MARGIN_FRAMES) / 2 * 2;
        let to = (last + HARVEST_MARGIN_FRAMES).min(frames);
        let sample_at = |frame: usize| ((frame as f64 * FRAME_SECONDS * rate as f64).round() as usize).min(merged.samples.len());
        let part: Vec<f64> = merged.samples[sample_at(from)..sample_at(to)].iter().map(|&x| x as f64).collect();
        let part_f0 = notes::pitch_curve(&part, rate);
        for (frame, slot) in f0.iter_mut().enumerate().take(last).skip(first) {
            *slot = part_f0.get(frame - from).copied().unwrap_or(0.0);
        }
        notes::fix_octave_errors(&mut f0);
        let levels = notes::frame_levels(&merged.samples, rate, f0.len());
        let found = notes::find_notes(&f0, &levels);
        {
            let mut session = self.params.session.write().unwrap();
            session.shift_frames(shifted);
            session.replace_range(first..last, &found);
        }
        let moved_seconds = (old.start - merged.start) as f64 / rate as f64;
        let grid = old_grid
            .map(|grid| grid.starting_earlier(moved_seconds))
            .or_else(|| self.captured_grid(merged.start, rate));
        self.tempo_blocks.clear();
        let reference = TakeRef { id: take::new_id(), start: merged.start, rate, grid };
        self.save_take(&reference, &merged, &f0);
        *self.params.take.write().unwrap() = Some(reference.clone());
        self.followed = Some(reference.clone());
        self.install(reference, merged, f0);
    }

    /// A new take: save it, find its notes, start a new session on it.
    fn start_new_take(&mut self, take: Take, grid: Option<take::Grid>) {
        let reference = TakeRef { id: take::new_id(), start: take.start, rate: take.rate, grid };
        let input: Vec<f64> = take.samples.iter().map(|&x| x as f64).collect();
        let Some(f0) = notes::pitch_curve_in_parts(&input, take.rate, &self.shared.load_progress, &self.shared.cancel_load) else {
            self.shared.report("Loading cancelled.");
            return;
        };
        self.save_take(&reference, &take, &f0);
        let levels = notes::frame_levels(&take.samples, take.rate, f0.len());
        *self.params.session.write().unwrap() = Session::from_notes(&notes::find_notes(&f0, &levels));
        *self.params.take.write().unwrap() = Some(reference.clone());
        self.followed = Some(reference.clone());
        self.install(reference, take, f0);
    }

    /// The project was opened (or a preset loaded): load the take its state names.
    fn follow_state(&mut self) {
        let wanted = self.params.take.read().unwrap().clone();
        if wanted == self.followed {
            return;
        }
        self.followed = wanted.clone();
        let Some(reference) = wanted else {
            return;
        };
        let Some(folder) = take::takes_folder() else {
            self.shared.report("No data folder for takes: capture again.");
            return;
        };
        let take = match take::load(&folder, &reference) {
            Ok(take) => {
                take::touch(&folder, &reference.id);
                take
            }
            Err(error) => {
                self.shared.report(format!("The take's audio file is missing ({error}): capture it again."));
                return;
            }
        };
        let f0 = take::load_f0(&folder, &reference.id).unwrap_or_else(|_| {
            let input: Vec<f64> = take.samples.iter().map(|&x| x as f64).collect();
            let f0 = notes::pitch_curve(&input, take.rate);
            let _ = take::save_f0(&folder, &reference.id, &f0);
            f0
        });
        if self.params.session.read().unwrap().voices.is_empty() {
            let levels = notes::frame_levels(&take.samples, take.rate, f0.len());
            *self.params.session.write().unwrap() = Session::from_notes(&notes::find_notes(&f0, &levels));
        }
        self.shared.report("");
        self.install(reference, take, f0);
        self.load_saved_mix();
    }

    /// Makes `take` the one being edited: resampled to the running rate, its view published.
    fn install(&mut self, reference: TakeRef, take: Take, f0: Vec<f64>) {
        let levels = notes::frame_levels(&take.samples, take.rate, f0.len());
        // REAPER may render at the project rate while the device runs at another.
        let take = take::at_rate(take, self.rate);
        *self.shared.view.lock().unwrap() = Some(Arc::new(View { grid: reference.grid.clone(), f0: f0.clone(), levels, start: take.start, rate: take.rate }));
        *self.shared.current_id.lock().unwrap() = Some(reference.id.clone());
        let original = Arc::new(take.samples);
        let source = Source { samples: original.clone(), rate: take.rate, f0 };
        self.loaded = Some(Loaded { reference, original, source });
        self.renderer = Renderer::default();
        self.rendered = None;
    }

    fn render_if_changed(&mut self) {
        let Some(loaded) = &self.loaded else {
            return;
        };
        let session = self.params.session.read().unwrap().clone();
        let hash = session_hash(&session);
        if self.rendered == Some(hash) {
            return;
        }
        self.shared.rendering.store(true, Ordering::Relaxed);
        let mut mix = self.renderer.mix(&loaded.source, &loaded.original, loaded.reference.start_at(self.rate), &session);
        mix.original = loaded.original.clone();
        self.shared.rendering.store(false, Ordering::Relaxed);
        self.rendered = Some(hash);
        self.unsaved_since = Some(Instant::now());
        self.publish(mix);
    }

    fn publish(&mut self, mix: Mix) {
        let mix = Arc::new(mix);
        self.mix = Some(mix.clone());
        let _ = self.outgoing.push(mix);
    }

    /// The mix next to the take, named by the session's hash, so opening the project (or rendering it
    /// offline) plays the edits at once.
    fn save_mix_when_idle(&mut self) {
        let (Some(since), Some(loaded), Some(mix), Some(hash)) = (self.unsaved_since, &self.loaded, &self.mix, self.rendered) else {
            return;
        };
        if since.elapsed() < SAVE_MIX_AFTER || loaded.reference.id == DEMO_ID {
            return;
        }
        self.unsaved_since = None;
        if let Some(folder) = take::takes_folder() {
            let _ = take::save_mix(&folder, &loaded.reference.id, hash, mix);
        }
    }

    /// `POLISH_PITCH_DEMO=editor` or `editor-tuning` (debug builds): the mock-up's phrase with a 3rd above and below.
    fn install_demo(&mut self) {
        let samples = crate::demo::sung_at(self.rate, &crate::demo::MOCK_UP_PHRASE);
        let input: Vec<f64> = samples.iter().map(|&x| x as f64).collect();
        let f0 = notes::pitch_curve(&input, self.rate);
        let found = notes::find_notes(&f0, &notes::frame_levels(&samples, self.rate, f0.len()));
        let mut session = Session::from_notes(&found);
        for (name, steps, pan) in [("3rd above", 2, -0.3), ("3rd below", -2, 0.3)] {
            let index = session.add_harmony(name, steps, 0, &[]);
            session.voices[index].pan = pan;
        }
        *self.params.session.write().unwrap() = session;
        let rate = self.rate;
        // The mock-up's phrase at 120 bpm from beat 0, so QUANTIZE TIME has a grid.
        let grid = Some(take::Grid::constant(120.0, 0.0));
        self.install(TakeRef { id: DEMO_ID.into(), start: 0, rate, grid }, Take { start: 0, rate, samples }, f0);
    }

    fn load_saved_mix(&mut self) {
        let (Some(loaded), Some(folder)) = (&self.loaded, take::takes_folder()) else {
            return;
        };
        let hash = session_hash(&self.params.session.read().unwrap());
        if let Ok(mut mix) = take::load_mix(&folder, &loaded.reference.id, hash, loaded.reference.start_at(self.rate), self.rate) {
            mix.original = loaded.original.clone();
            self.rendered = Some(hash);
            self.publish(mix);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const BLOCK: usize = 256;

    struct Rig {
        audio: AudioSide,
        worker: Worker,
        shared: Arc<Shared>,
    }

    /// The two ends without the thread, so a test can step the worker itself.
    fn rig() -> Rig {
        let shared = Arc::new(Shared::default());
        let (audio, worker) = sides(RATE, Arc::new(PitchParams::default()), shared.clone());
        Rig { audio, worker, shared }
    }

    /// Runs one block at `position` with a ramp input (sample value = its timeline position / 1e6).
    fn block(rig: &mut Rig, position: i64, playing: bool) -> Vec<f32> {
        let input: Vec<f32> = (0..BLOCK).map(|n| (position + n as i64) as f32 / 1e6).collect();
        let (mut left, mut right) = (input.clone(), input);
        rig.audio.process(&mut left, &mut right, Some(position), Some((120.0, position as f64 / 24_000.0)), playing, &rig.shared);
        left
    }

    fn remove_sidecars(reference: &TakeRef) {
        if let Some(folder) = take::takes_folder() {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                if entry.file_name().to_string_lossy().starts_with(&reference.id) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }

    #[test]
    fn captures_by_song_position_and_plays_back_in_sync_after_a_jump() {
        let mut rig = rig();
        rig.shared.armed.store(true, Ordering::Relaxed);
        let start = 10 * BLOCK as i64;
        for index in 0..8 {
            block(&mut rig, start + index * BLOCK as i64, true);
        }
        // Host stops: capture ends and disarms.
        block(&mut rig, start + 8 * BLOCK as i64, false);
        assert!(!rig.shared.armed.load(Ordering::Relaxed));
        rig.worker.step();
        let reference = rig.worker.params.take.read().unwrap().clone().expect("take saved in state");
        remove_sidecars(&reference);
        assert_eq!(reference.start, start);
        // 120 bpm at 48 kHz: 24 000 samples per beat, as the blocks said.
        assert_eq!(reference.grid, Some(take::Grid::constant(120.0, start as f64 / 24_000.0)));

        // Play from the middle of the take with silence as input: the take's own samples come out,
        // aligned to the song position.
        let jump = start + 3 * BLOCK as i64 + 17;
        let (mut left, mut right) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
        rig.audio.process(&mut left, &mut right, Some(jump), None, true, &rig.shared);
        for (offset, sample) in left.iter().enumerate() {
            assert_eq!(*sample, (jump + offset as i64) as f32 / 1e6, "offset {offset}");
        }
        assert_eq!(left, right);

        // Past the end of the take the input passes through.
        let after = start + 8 * BLOCK as i64;
        let output = block(&mut rig, after, true);
        assert_eq!(output[0], after as f32 / 1e6);
    }

    #[test]
    fn capturing_again_sings_over_the_take_and_keeps_edits_elsewhere() {
        let mut rig = rig();
        rig.shared.armed.store(true, Ordering::Relaxed);
        let start = 48_000;
        for index in 0..80 {
            block(&mut rig, start + index * BLOCK as i64, true);
        }
        block(&mut rig, 0, false);
        rig.worker.step();
        let first = rig.worker.params.take.read().unwrap().clone().unwrap();
        // An edited note at 200–300 ms of the take, after the stretch sung again.
        let note = crate::notes::Note { start: 40, end: 60, pitch: 60.0 };
        let mut session = Session::from_notes(std::slice::from_ref(&note));
        session.voices[0].notes[0].edit.shift = 2.0;
        *rig.worker.params.session.write().unwrap() = session;
        // Sing again 50 ms before the take for 100 ms.
        rig.shared.armed.store(true, Ordering::Relaxed);
        for index in 0..19 {
            block(&mut rig, start - 2_400 + index * BLOCK as i64, true);
        }
        block(&mut rig, 0, false);
        rig.worker.step();
        let second = rig.worker.params.take.read().unwrap().clone().unwrap();
        remove_sidecars(&first);
        remove_sidecars(&second);
        assert_ne!(first.id, second.id);
        assert_eq!(second.start, start - 2_400);
        // 50 ms earlier = 10 frames; the edited note moved with its audio and kept its edit.
        let session = rig.worker.params.session.read().unwrap().clone();
        let kept = &session.voices[0].notes;
        assert_eq!((kept.len(), kept[0].note.start, kept[0].edit.shift), (1, 50, 2.0), "{kept:?}");
        // Old audio plays where it was not sung over.
        let late = start + 70 * BLOCK as i64;
        let (mut left, mut right) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
        rig.audio.process(&mut left, &mut right, Some(late), None, true, &rig.shared);
        assert_eq!(left[0], late as f32 / 1e6);
    }

    #[test]
    fn a_block_running_past_the_hosts_loop_end_wraps_to_the_loop_start() {
        let mut rig = rig();
        rig.shared.armed.store(true, Ordering::Relaxed);
        for index in 0..8 {
            block(&mut rig, index * BLOCK as i64, true);
        }
        block(&mut rig, 0, false);
        rig.worker.step();
        remove_sidecars(&rig.worker.params.take.read().unwrap().clone().unwrap());
        // Loop 0..1000; the block starts at 900, so its sample 100 is song position 0 again.
        let (mut left, mut right) = (vec![9.0; BLOCK], vec![9.0; BLOCK]);
        rig.audio.process_looped(&mut left, &mut right, Some(900), None, Some((0, 1_000)), true, &rig.shared);
        assert_eq!((left[99], left[100], left[101]), (999.0 / 1e6, 0.0, 1.0 / 1e6));
    }

    #[test]
    fn plays_and_loops_on_its_own_while_the_host_is_stopped() {
        let mut rig = rig();
        rig.shared.armed.store(true, Ordering::Relaxed);
        for index in 0..8 {
            block(&mut rig, index * BLOCK as i64, true);
        }
        block(&mut rig, 0, false);
        rig.worker.step();
        remove_sidecars(&rig.worker.params.take.read().unwrap().clone().unwrap());
        rig.audio.process(&mut [0.0; 1], &mut [0.0; 1], Some(0), None, false, &rig.shared);

        rig.shared.play.store(true, Ordering::Relaxed);
        rig.shared.looping.store(true, Ordering::Relaxed);
        rig.shared.loop_start.store(100, Ordering::Relaxed);
        rig.shared.loop_end.store(300, Ordering::Relaxed);
        let (mut left, mut right) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
        rig.audio.process(&mut left, &mut right, Some(5_000), None, false, &rig.shared);
        // Starts at the loop start (the playhead was outside the loop), wraps after 200 samples.
        assert_eq!(left[0], 100.0 / 1e6);
        assert_eq!(left[199], 299.0 / 1e6);
        assert_eq!(left[200], 100.0 / 1e6);
        // A click on the grid moves the playing playhead.
        rig.shared.looping.store(false, Ordering::Relaxed);
        rig.shared.seek.store(1_000, Ordering::Relaxed);
        rig.shared.seeking.store(true, Ordering::Release);
        rig.audio.process(&mut left, &mut right, Some(5_000), None, false, &rig.shared);
        assert_eq!(left[0], 1_000.0 / 1e6);
    }

    #[test]
    fn nothing_is_captured_without_a_song_position() {
        let mut rig = rig();
        rig.shared.armed.store(true, Ordering::Relaxed);
        let (mut left, mut right) = (vec![0.1; BLOCK], vec![0.1; BLOCK]);
        rig.audio.process(&mut left, &mut right, None, None, true, &rig.shared);
        assert!(rig.shared.no_position.load(Ordering::Relaxed));
        rig.worker.step();
        assert!(rig.worker.params.take.read().unwrap().is_none());
    }
}
