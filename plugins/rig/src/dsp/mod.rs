//! The pedalboard: sixteen blocks in an order the player sets. Mono blocks (everything up to and including
//! the cabinet) work on the sum of both channels, like a guitar rig before its stereo effects; the
//! modulation, delays and reverbs are stereo. The three blocks that distort run at twice the sample rate
//! with their own short halfband filters, so the whole board has a fixed latency in any order.

pub mod amps;
pub mod cabinet;
pub mod echo;
pub mod network;
pub mod pedals;
pub mod spring;

use amps::{Amp, AmpSettings};
use cabinet::Cabinet;
use echo::{Echo, EchoSettings};
use nice_plug::prelude::Enum;
use pedals::{AutoWah, AutoWahSettings, Compressor, CompressorSettings, DriveModel, DriveSettings, EqSettings, GraphicEq, Pedal, WahFilter, WahSettings};
use polish_dsp::circuits::Model;
use polish_dsp::filters::{Cascade, Filter};
use polish_dsp::gate::{Gate, GateSettings};
use polish_dsp::impulse::ImpulseResponse;
use polish_dsp::modulation::comb::{ChorusSettings, Comb, FlangerSettings};
use polish_dsp::modulation::phaser::{Phaser, PhaserSettings};
use polish_dsp::oversampling::HalfbandOversampler;
use polish_dsp::reverb;
use polish_dsp::units::db_to_gain;
use spring::{SpringReverb, SpringSettings};

pub type Frame = [f64; 2];

/// Halfband branch length: 47 taps at the 2× rate, 23 samples of latency per up-and-down pair.
const BRANCH: usize = 24;
/// Kaiser beta of the short halfbands (~80 dB stopband; Distortion's long ones use 10).
const KAISER_BETA: f64 = 8.0;
/// Three oversampled blocks (overdrive, drive, amp): 69 samples = 1.44 ms at 48 kHz, inside the 1.5 ms
/// live-play target.
pub const LATENCY_SAMPLES: usize = 3 * HalfbandOversampler::<BRANCH>::LATENCY;
const OVERSAMPLING: f64 = 2.0;
/// Guitar input: 0 dBFS = 1 V at the first pedal (DI peaks −18…−12 dBFS ≈ 0.13–0.25 V; forum-level).
pub const VOLTS_AT_FULL_SCALE: f64 = 1.0;
const DC_BLOCKER_HZ: f64 = 10.0;
/// Longest chunk `process_chunk` takes (the plugin uses 32).
pub const MAX_CHUNK: usize = 64;
/// A new block order fades the board out over this long, swaps at silence and fades back in, so moving a
/// block while playing never clicks (one instance per block can't play both orders at once) [ours]. Measured:
/// 5 and 10 ms let the blocks' settling transient through; 20 ms keeps every step under the signal's own.
const REORDER_FADE_S: f64 = 0.02;

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Block {
    Wah,
    #[name = "Auto-wah"]
    AutoWah,
    Compressor,
    Overdrive,
    Drive,
    Gate,
    #[name = "EQ"]
    Eq,
    Amp,
    Cabinet,
    Phaser,
    Flanger,
    Chorus,
    Delay,
    Echo,
    Spring,
    Reverb,
}

pub const BLOCKS: usize = 16;

impl Block {
    /// Default order: wah → compressor → drives → gate → amp → cabinet → modulation → delays → reverbs
    /// (general practice; pedals.md section 9). The enum lists them in that order.
    pub const ALL: [Block; BLOCKS] = [
        Block::Wah,
        Block::AutoWah,
        Block::Compressor,
        Block::Overdrive,
        Block::Drive,
        Block::Gate,
        Block::Eq,
        Block::Amp,
        Block::Cabinet,
        Block::Phaser,
        Block::Flanger,
        Block::Chorus,
        Block::Delay,
        Block::Echo,
        Block::Spring,
        Block::Reverb,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&block| block == self).unwrap_or(0)
    }

    pub fn name(self) -> &'static str {
        Self::variants()[self.index()]
    }

    /// Stereo blocks keep left and right apart; the rest work on their sum.
    pub fn stereo(self) -> bool {
        matches!(self, Block::Phaser | Block::Flanger | Block::Chorus | Block::Delay | Block::Echo | Block::Spring | Block::Reverb)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReverbSettings {
    pub enabled: bool,
    pub room: reverb::Settings,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub order: [Block; BLOCKS],
    pub input_db: f64,
    pub output_db: f64,
    pub wah: WahSettings,
    pub auto_wah: AutoWahSettings,
    pub compressor: CompressorSettings,
    pub overdrive: DriveSettings,
    pub drive_model: DriveModel,
    pub drive: DriveSettings,
    pub gate: GateSettings,
    pub eq: EqSettings,
    pub amp: AmpSettings,
    pub cabinet_on: bool,
    pub cabinet: Cabinet,
    pub phaser: PhaserSettings,
    pub flanger: FlangerSettings,
    pub chorus: ChorusSettings,
    pub delay: EchoSettings,
    pub echo: EchoSettings,
    pub spring: SpringSettings,
    pub reverb: ReverbSettings,
}

impl Default for Settings {
    /// Amp and cabinet on, every pedal off with its own researched defaults.
    fn default() -> Self {
        Self {
            order: Block::ALL,
            input_db: 0.0,
            output_db: 0.0,
            wah: WahSettings::default(),
            auto_wah: AutoWahSettings::default(),
            compressor: CompressorSettings::default(),
            overdrive: DriveSettings::default(),
            drive_model: DriveModel::Chief,
            drive: DriveSettings::default(),
            gate: GateSettings::default(),
            eq: EqSettings::default(),
            amp: AmpSettings::default(),
            cabinet_on: true,
            cabinet: Cabinet::Closed4x12,
            phaser: PhaserSettings::default(),
            flanger: FlangerSettings::default(),
            chorus: ChorusSettings { enabled: false, ..ChorusSettings::default() },
            delay: EchoSettings::DELAY,
            echo: EchoSettings::TAPE,
            spring: SpringSettings::default(),
            reverb: ReverbSettings { enabled: false, room: reverb::Settings { space: reverb::Space::Room, ..reverb::Settings::default() } },
        }
    }
}

impl Settings {
    pub fn enabled(&self, block: Block) -> bool {
        match block {
            Block::Wah => self.wah.enabled,
            Block::AutoWah => self.auto_wah.enabled,
            Block::Compressor => self.compressor.enabled,
            Block::Overdrive => self.overdrive.enabled,
            Block::Drive => self.drive.enabled,
            Block::Gate => self.gate.enabled,
            Block::Eq => self.eq.enabled,
            Block::Amp => self.amp.enabled,
            Block::Cabinet => self.cabinet_on,
            Block::Phaser => self.phaser.enabled,
            Block::Flanger => self.flanger.enabled,
            Block::Chorus => self.chorus.enabled,
            Block::Delay => self.delay.enabled,
            Block::Echo => self.echo.enabled,
            Block::Spring => self.spring.enabled,
            Block::Reverb => self.reverb.enabled,
        }
    }
}

/// Sorts blocks by position; ties (e.g. from automation) keep the default order. Always a permutation.
pub fn order_from_positions(positions: [i32; BLOCKS]) -> [Block; BLOCKS] {
    let mut order = Block::ALL;
    // Unstable sort never allocates (audio thread); the index breaks ties the same way every time.
    order.sort_unstable_by_key(|block| (positions[block.index()], block.index()));
    order
}

/// A 2× section: up, the block's own processing, down. Always runs, on or off, so the latency never changes.
struct Oversampled {
    up: HalfbandOversampler<BRANCH>,
    down: HalfbandOversampler<BRANCH>,
}

impl Oversampled {
    fn new() -> Self {
        Self { up: HalfbandOversampler::with_kaiser_beta(KAISER_BETA), down: HalfbandOversampler::with_kaiser_beta(KAISER_BETA) }
    }

    fn run(&mut self, x: f64, mut process: impl FnMut(f64) -> f64) -> f64 {
        let [a, b] = self.up.upsample(x);
        self.down.downsample([process(a), process(b)])
    }
}

pub struct Engine {
    rate: f64,
    wah: WahFilter,
    auto_wah: AutoWah,
    compressor: Compressor,
    overdrive: Pedal,
    drive: Pedal,
    oversampled: [Oversampled; 3],
    gate: Gate,
    eq: GraphicEq,
    amp: Amp,
    cabinet: (Cabinet, Cascade<{ cabinet::STAGES }>, f64),
    phaser: Phaser,
    flanger: Comb,
    chorus: Comb,
    delay: Echo,
    echo: Echo,
    spring: SpringReverb,
    reverb: Box<reverb::Engine>,
    dc_blocker: [Filter; 2],
    /// The player's cabinet IR, if one is loaded.
    impulse: Option<ImpulseResponse>,
    /// The order the board plays now, the gain of the reorder fade and its step per sample.
    order: [Block; BLOCKS],
    fade: f64,
    fade_step: f64,
}

impl Engine {
    pub fn new(rate: f64) -> Self {
        let (cascade, makeup) = cabinet::design(Cabinet::Closed4x12, rate);
        Self {
            rate,
            wah: WahFilter::new(rate),
            auto_wah: AutoWah::new(rate),
            compressor: Compressor::new(rate),
            overdrive: Pedal::new(Model::TubeLouder),
            drive: Pedal::new(Model::Chief),
            oversampled: [Oversampled::new(), Oversampled::new(), Oversampled::new()],
            gate: Gate::new(rate),
            eq: GraphicEq::default(),
            amp: Amp::new(OVERSAMPLING * rate),
            cabinet: (Cabinet::Closed4x12, cascade, makeup),
            phaser: Phaser::new(rate),
            flanger: Comb::new(rate),
            chorus: Comb::new(rate),
            delay: Echo::new(rate, false),
            echo: Echo::new(rate, true),
            spring: SpringReverb::new(rate),
            reverb: Box::new(reverb::Engine::new(rate)),
            dc_blocker: [Filter::high_pass_1(DC_BLOCKER_HZ, rate); 2],
            impulse: None,
            order: Block::ALL,
            fade: 1.0,
            fade_step: 1.0 / (REORDER_FADE_S * rate),
        }
    }

    /// Once per block of samples: retunes whatever changed (no allocation).
    pub fn configure(&mut self, s: &Settings) {
        let fast = OVERSAMPLING * self.rate;
        self.overdrive.configure(Model::TubeLouder, &s.overdrive, fast);
        self.drive.configure(s.drive_model.into(), &s.drive, fast);
        self.eq.configure(&s.eq, self.rate);
        self.amp.configure(&s.amp, fast);
        if s.cabinet != self.cabinet.0 {
            let (cascade, makeup) = cabinet::design(s.cabinet, self.rate);
            self.cabinet.1.retune(cascade);
            self.cabinet = (s.cabinet, self.cabinet.1, makeup);
        }
        self.reverb.settings = s.reverb.room;
    }

    /// Swaps in a new cabinet IR; the old one comes back so it is freed off the audio thread.
    pub fn replace_impulse(&mut self, impulse: Option<ImpulseResponse>) -> Option<ImpulseResponse> {
        std::mem::replace(&mut self.impulse, impulse)
    }

    /// One frame (tests and measurements).
    pub fn process(&mut self, input: Frame, s: &Settings) -> Frame {
        let mut frames = [input];
        self.process_chunk(&mut frames, s);
        frames[0]
    }

    /// Up to `MAX_CHUNK` frames in place, block by block in the board's order (so an IR can convolve a
    /// whole chunk at once).
    pub fn process_chunk(&mut self, frames: &mut [Frame], s: &Settings) {
        debug_assert!(frames.len() <= MAX_CHUNK);
        let gain = db_to_gain(s.input_db) * VOLTS_AT_FULL_SCALE;
        frames.iter_mut().for_each(|frame| *frame = [frame[0] * gain, frame[1] * gain]);
        // Silent between the fade-out and the fade-in: take the new order now.
        if self.fade <= 0.0 {
            self.order = s.order;
        }
        let order = self.order;
        for block in order {
            if block == Block::Cabinet && s.cabinet_on && s.cabinet == Cabinet::YourIr {
                self.convolve(frames);
            } else {
                frames.iter_mut().for_each(|frame| *frame = self.block(block, *frame, s));
            }
        }
        let output = db_to_gain(s.output_db);
        let fading_out = self.order != s.order;
        for frame in frames.iter_mut() {
            self.fade = if fading_out { (self.fade - self.fade_step).max(0.0) } else { (self.fade + self.fade_step).min(1.0) };
            let gain = output * self.fade;
            *frame = std::array::from_fn(|channel| gain * self.dc_blocker[channel].process(frame[channel]));
        }
    }

    /// The cabinet as the player's IR (mono, like the other cabinets); no IR loaded passes the sound through.
    fn convolve(&mut self, frames: &mut [Frame]) {
        let Some(impulse) = self.impulse.as_mut() else {
            return;
        };
        let length = frames.len();
        let input: [f32; MAX_CHUNK] = std::array::from_fn(|i| frames.get(i).map_or(0.0, |f| (0.5 * (f[0] + f[1])) as f32));
        let mut output = [0.0f32; MAX_CHUNK];
        if impulse.convolvers[0].process(&input[..length], &mut output[..length]).is_ok() {
            for (frame, &y) in frames.iter_mut().zip(&output) {
                *frame = [y as f64; 2];
            }
        }
    }

    fn block(&mut self, block: Block, frame: Frame, s: &Settings) -> Frame {
        let on = s.enabled(block);
        if block.stereo() {
            if !on {
                return frame;
            }
            return match block {
                Block::Phaser => self.phaser.process(frame, &s.phaser),
                Block::Flanger => self.flanger.process(frame, &(&s.flanger).into()),
                Block::Chorus => self.chorus.process(frame, &(&s.chorus).into()),
                Block::Delay => self.delay.process(frame, &s.delay),
                Block::Echo => self.echo.process(frame, &s.echo),
                Block::Spring => self.spring.process(frame, &s.spring),
                _ => self.reverb.process_frame(frame),
            };
        }
        if block == Block::Gate {
            return if on { self.gate.process(frame, frame, &s.gate).0 } else { frame };
        }
        let x = 0.5 * (frame[0] + frame[1]);
        let y = match block {
            Block::Overdrive => {
                let pedal = &mut self.overdrive;
                self.oversampled[0].run(x, |x| if on { pedal.process(x) } else { x })
            }
            Block::Drive => {
                let pedal = &mut self.drive;
                self.oversampled[1].run(x, |x| if on { pedal.process(x) } else { x })
            }
            Block::Amp => {
                let amp = &mut self.amp;
                self.oversampled[2].run(x, |x| if on { amp.process(x) } else { x })
            }
            _ if !on => x,
            Block::Wah => {
                self.wah.tune(s.wah.position);
                self.wah.process(x)
            }
            Block::AutoWah => self.auto_wah.process(x, &s.auto_wah),
            Block::Compressor => self.compressor.process(x, &s.compressor),
            Block::Eq => self.eq.process(x),
            _ => self.cabinet.2 * self.cabinet.1.process(x),
        };
        [y, y]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    const RATE: f64 = 48_000.0;

    #[test]
    fn latency_fits_the_live_play_target() {
        assert_eq!(LATENCY_SAMPLES, 69);
        assert!(LATENCY_SAMPLES as f64 / RATE <= 0.0015);
    }

    /// Everything off: the board is a pure delay of `LATENCY_SAMPLES`.
    #[test]
    fn everything_off_is_a_clean_delay_of_the_reported_latency() {
        let mut settings = Settings::default();
        settings.amp.enabled = false;
        settings.cabinet_on = false;
        let mut engine = Engine::new(RATE);
        engine.configure(&settings);
        let hz = 1_000.0;
        let input: Vec<f64> = (0..48_000).map(|n| 0.25 * (TAU * hz * n as f64 / RATE).sin()).collect();
        let output: Vec<f64> = input.iter().map(|&x| engine.process([x, x], &settings)[0]).collect();
        let error = (24_000..48_000).map(|n| (output[n] - input[n - LATENCY_SAMPLES]).abs()).fold(0.0, f64::max);
        // The 10 Hz DC blocker shifts a 1 kHz tone by ~0.01 rad: 1 % of the amplitude.
        assert!(error < 0.004, "{error}");
    }

    /// A unit IR as the cabinet, everything else off: the board is still a clean delay.
    #[test]
    fn your_ir_convolves_in_chunks() {
        let mut settings = Settings::default();
        settings.amp.enabled = false;
        settings.cabinet = Cabinet::YourIr;
        let mut engine = Engine::new(RATE);
        engine.replace_impulse(ImpulseResponse::from_samples("unit".into(), vec![1.0], RATE).ok());
        engine.configure(&settings);
        let input: Vec<f64> = (0..9_600).map(|n| 0.25 * (TAU * 1_000.0 * n as f64 / RATE).sin()).collect();
        let mut output = Vec::new();
        for chunk in input.chunks(32) {
            let mut frames: Vec<Frame> = chunk.iter().map(|&x| [x, x]).collect();
            engine.process_chunk(&mut frames, &settings);
            output.extend(frames.iter().map(|f| f[0]));
        }
        let error = (4_800..9_600).map(|n| (output[n] - input[n - LATENCY_SAMPLES]).abs()).fold(0.0, f64::max);
        assert!(error < 0.004, "{error}");
    }

    /// Moving a block mid-note: no sample-to-sample step bigger than either order's own steady steps, and
    /// the new order plays within a few milliseconds.
    #[test]
    fn reordering_while_playing_does_not_click() {
        let mut settings = Settings::default();
        settings.spring.enabled = true;
        settings.spring.mix = 0.5;
        let mut moved = settings;
        let mut positions: [i32; BLOCKS] = std::array::from_fn(|index| index as i32);
        positions[Block::Spring.index()] = -1;
        moved.order = order_from_positions(positions);
        let input = |n: usize| 0.25 * (TAU * 220.0 * n as f64 / RATE).sin();
        // Largest step in the second half-second; the order changes (or not) at its start.
        let largest_step = |first_half: &Settings, second_half: &Settings| {
            let mut engine = Engine::new(RATE);
            let (mut previous, mut largest) = (0.0f64, 0.0f64);
            for start in (0..48_000).step_by(32) {
                let settings = if start < 24_000 { first_half } else { second_half };
                engine.configure(settings);
                let mut frames: Vec<Frame> = (start..start + 32).map(|n| [input(n); 2]).collect();
                engine.process_chunk(&mut frames, settings);
                for frame in frames {
                    if start >= 24_000 {
                        largest = largest.max((frame[0] - previous).abs());
                    }
                    previous = frame[0];
                }
            }
            (largest, engine.order, engine.fade)
        };
        let (old_order, ..) = largest_step(&settings, &settings);
        let (new_order, ..) = largest_step(&moved, &moved);
        let (during, order, fade) = largest_step(&settings, &moved);
        let own = old_order.max(new_order);
        assert!(during <= 1.05 * own, "step {during:.4} vs the notes' own {own:.4}");
        assert_eq!(order[0], Block::Spring);
        assert_eq!(fade, 1.0);
    }

    #[test]
    fn order_follows_positions_and_stays_a_permutation() {
        let mut positions: [i32; BLOCKS] = std::array::from_fn(|index| index as i32);
        positions.swap(Block::Amp.index(), Block::Wah.index());
        let order = order_from_positions(positions);
        assert_eq!(order[0], Block::Amp);
        assert_eq!(order[Block::Amp.index()], Block::Wah);
        let order = order_from_positions([0; BLOCKS]);
        assert_eq!(order, Block::ALL);
    }

    #[test]
    fn moving_the_amp_after_the_reverb_changes_the_sound() {
        let mut settings = Settings::default();
        settings.reverb.enabled = true;
        settings.amp.volume = 1.0;
        let render = |settings: &Settings| {
            let mut engine = Engine::new(RATE);
            engine.configure(settings);
            (0..24_000).map(|n| engine.process([0.25 * (TAU * 220.0 * n as f64 / RATE).sin(); 2], settings)[0]).collect::<Vec<f64>>()
        };
        let before = render(&settings);
        let mut positions: [i32; BLOCKS] = std::array::from_fn(|index| index as i32);
        positions[Block::Amp.index()] = 99;
        settings.order = order_from_positions(positions);
        let after = render(&settings);
        let difference = before.iter().zip(&after).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        assert!(difference > 0.01, "{difference}");
    }
}

#[cfg(test)]
mod alias {
    use super::*;
    use std::f64::consts::TAU;

    /// Amplitude of `hz` over `signal` (single-bin DFT).
    fn level(signal: &[f64], hz: f64, rate: f64) -> f64 {
        let (re, im) = signal.iter().enumerate().fold((0.0, 0.0), |(re, im), (n, &x)| {
            let phase = TAU * hz * n as f64 / rate;
            (re + x * phase.cos(), im + x * phase.sin())
        });
        2.0 * (re * re + im * im).sqrt() / signal.len() as f64
    }

    /// Worst alias (dB under the fundamental) of the hottest amp at full volume, 1.3 kHz input, read
    /// between the harmonics below 18 kHz (LESSONS 2026-11-04: skip the halfband's fold near Nyquist).
    #[test]
    fn hottest_amp_aliases_stay_low() {
        let rate = 48_000.0;
        let mut settings = Settings::default();
        settings.cabinet_on = false;
        settings.amp.model = amps::AmpModel::EightyLead;
        settings.amp.volume = 1.0;
        let mut engine = Engine::new(rate);
        engine.configure(&settings);
        let hz = 1_300.0;
        let samples = 24_000;
        let output: Vec<f64> = (0..2 * samples).map(|n| engine.process([0.25 * (TAU * hz * n as f64 / rate).sin(); 2], &settings)[0]).skip(samples).collect();
        let window: Vec<f64> = output.iter().enumerate().map(|(n, x)| x * (0.5 - 0.5 * (TAU * n as f64 / samples as f64).cos())).collect();
        let fundamental = level(&window, hz, rate);
        // Every 25 Hz bin from 100 Hz to 18 kHz that isn't within 100 Hz of a harmonic.
        let worst = (4..720)
            .map(|bin| bin as f64 * 25.0)
            .filter(|&f| (f / hz - (f / hz).round()).abs() * hz > 100.0)
            .map(|f| level(&window, f, rate))
            .fold(0.0, f64::max);
        let db = 20.0 * (worst / fundamental).log10();
        println!("worst alias {db:.1} dB");
        // Measured −40.2 dB; Polish Distortion's 4× path reads −41.8 dB on the same test.
        assert!(db < -38.0, "{db:.1} dB");
    }
}

/// Test input: a strummed guitar, made with Karplus-Strong plucked strings (no recording needed).
#[cfg(test)]
pub mod test_signals {
    /// Open E major (E2 B2 E3 G#3 B3 E4), strummed down over 30 ms, once a second, peaks near −12 dBFS
    /// (a DI at the level research_notes calls typical).
    pub fn strum(rate: f64, seconds: f64) -> Vec<f64> {
        const STRINGS_HZ: [f64; 6] = [82.41, 123.47, 164.81, 207.65, 246.94, 329.63];
        const STRUM_GAP_S: f64 = 0.006;
        const DAMPING: f64 = 0.996;
        let length = (seconds * rate) as usize;
        let mut out = vec![0.0; length];
        let mut seed: u32 = 0x1234_5678;
        let mut noise = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f64 / u32::MAX as f64 * 2.0 - 1.0
        };
        for strum in 0..seconds.floor() as usize {
            for (string, hz) in STRINGS_HZ.iter().enumerate() {
                let start = ((strum as f64 + string as f64 * STRUM_GAP_S) * rate) as usize;
                let period = (rate / hz).round() as usize;
                let mut line: Vec<f64> = (0..period).map(|_| noise()).collect();
                let mut index = 0;
                for n in start..(start + rate as usize).min(length) {
                    let next = (index + 1) % period;
                    let sample = line[index];
                    line[index] = DAMPING * 0.5 * (line[index] + line[next]);
                    out[n] += sample;
                    index = next;
                }
            }
        }
        let peak = out.iter().fold(0.0f64, |p, x| p.max(x.abs()));
        let target = 10f64.powf(-12.0 / 20.0);
        out.iter().map(|x| x * target / peak).collect()
    }

    pub fn rms_db(signal: &[f64]) -> f64 {
        10.0 * (signal.iter().map(|x| x * x).sum::<f64>() / signal.len() as f64).log10()
    }
}

#[cfg(test)]
mod cost {
    use super::*;

    #[test]
    #[ignore = "prints the CPU cost; run in release"]
    fn print_cpu_cost() {
        let rate = 48_000.0;
        let mut settings = Settings::default();
        for block in Block::ALL {
            match block {
                Block::Wah => settings.wah.enabled = true,
                Block::AutoWah => settings.auto_wah.enabled = true,
                Block::Compressor => settings.compressor.enabled = true,
                Block::Overdrive => settings.overdrive.enabled = true,
                Block::Drive => settings.drive.enabled = true,
                Block::Gate => settings.gate.enabled = true,
                Block::Eq => settings.eq.enabled = true,
                Block::Phaser => settings.phaser.enabled = true,
                Block::Flanger => settings.flanger.enabled = true,
                Block::Chorus => settings.chorus.enabled = true,
                Block::Delay => settings.delay.enabled = true,
                Block::Echo => settings.echo.enabled = true,
                Block::Spring => settings.spring.enabled = true,
                Block::Reverb => settings.reverb.enabled = true,
                Block::Amp | Block::Cabinet => {}
            }
        }
        for (label, settings) in [("defaults (amp + cabinet)", Settings::default()), ("every block on", settings)] {
            let mut engine = Engine::new(rate);
            let seconds = 10.0;
            let start = std::time::Instant::now();
            for n in 0..(seconds * rate) as usize {
                if n % 32 == 0 {
                    engine.configure(&settings);
                }
                std::hint::black_box(engine.process([0.1 * ((n as f64) * 0.05).sin(); 2], &settings));
            }
            let used = start.elapsed().as_secs_f64();
            println!("{label}: {:.1} % of one core", 100.0 * used / seconds);
        }
    }
}
