//! Polish Distortion's pedal circuits (shared with Polish Rig), each as linear filters fitted to its published analysis around static
//! clipping curves (Yeh, Abel & Smith DAFx-07). Component values and sources: RESEARCH.md.
//! Signal level: 1.0 = 1 V at the pedal input. Every circuit runs at the oversampled rate.

use crate::filters::{Cascade, Filter, audio_taper, log_sweep};
use crate::units::db_to_gain;
use crate::lofi::{Crush, Telephone};
use crate::shaper::{Clipper, Curve};
use crate::character::tape::{Tape, TapeSettings};
use std::f64::consts::TAU;


/// Every circuit, whatever the source (Polish Distortion's guitar, bass and vocal models).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Chief,
    Mice,
    YellowDrive,
    TubeLouder,
    BigQuilt,
    GritBox,
    Obsidian,
    BigPillow,
    Cramped,
    MiceBass,
    WarmTube,
    Tape,
    Telephone,
    FuzzCrush,
}

const SILICON_VOLTS: f64 = 0.6;
const GERMANIUM_VOLTS: f64 = 0.3;
/// 9 V pedals bias their op amps at 4.5 V, so outputs clip at ±4.5 V.
const RAIL_VOLTS: f64 = 4.5;
/// Op-amp gain-bandwidth (LM308 with 30 pF, LM741): ~1 MHz.
const GAIN_BANDWIDTH_HZ: f64 = 1.0e6;
/// Treble shelf on the bass and vocal models: ±12 dB at 5 kHz (B7K / bass preamp treble range).
const TREBLE_SHELF_HZ: f64 = 5_000.0;
const TREBLE_RANGE_DB: f64 = 12.0;
const BUTTERWORTH_Q: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// What the Tone knob does in a circuit.
#[derive(Clone, Copy, Debug)]
enum ToneShape {
    /// Passive fade between a low-pass and a high-pass (DS-1, Big Muff): a mid scoop at noon.
    Fade { low_pass_hz: f64, high_pass_hz: f64 },
    /// A first-order low-pass whose cutoff moves on a log scale (TS-style).
    Sweep { low_hz: f64, high_hz: f64 },
    /// RAT filter: (1.5k + 100k audio pot) with 3.3 nF.
    RatFilter,
    /// ±12 dB shelf at 5 kHz.
    Treble,
}

#[derive(Clone, Copy, Debug)]
struct Tone {
    shape: ToneShape,
    first: Filter,
    second: Filter,
    fade: f64,
}

impl Tone {
    fn new(shape: ToneShape) -> Self {
        Self { shape, first: Filter::default(), second: Filter::default(), fade: 0.0 }
    }

    fn configure(&mut self, tone: f64, rate: f64) {
        match self.shape {
            ToneShape::Fade { low_pass_hz, high_pass_hz } => {
                self.first.retune(Filter::low_pass_1(low_pass_hz, rate));
                self.second.retune(Filter::high_pass_1(high_pass_hz, rate));
                self.fade = tone;
            }
            ToneShape::Sweep { low_hz, high_hz } => self.first.retune(Filter::low_pass_1(log_sweep(tone, low_hz, high_hz), rate)),
            ToneShape::RatFilter => {
                let resistance = 1.5e3 + 100e3 * audio_taper(1.0 - tone);
                self.first.retune(Filter::low_pass_1(1.0 / (TAU * resistance * 3.3e-9), rate));
            }
            ToneShape::Treble => {
                self.first.retune(Filter::high_shelf(TREBLE_SHELF_HZ, (tone - 0.5) * 2.0 * TREBLE_RANGE_DB, rate))
            }
        }
    }

    fn process(&mut self, x: f64) -> f64 {
        match self.shape {
            ToneShape::Fade { .. } => (1.0 - self.fade) * self.first.process(x) + self.fade * self.second.process(x),
            _ => self.first.process(x),
        }
    }
}

/// DS-1: BJT booster, op-amp gain stage, RC low-pass into silicon diodes to ground, LP/HP fade.
#[derive(Clone, Copy, Debug)]
pub struct Chief {
    booster: Filter,
    op_amp: Filter,
    rails: Clipper,
    clipper_low_pass: Filter,
    diodes: Clipper,
    tone: Tone,
}

impl Chief {
    const BOOSTER_GAIN_DB: f64 = 36.0;
    const BOOSTER_HIGH_PASS_HZ: f64 = 600.0;
    const CLIPPER_LOW_PASS_HZ: f64 = 1.0 / (TAU * 2.2e3 * 10e-9);

    fn new() -> Self {
        Self {
            booster: Filter::default(),
            op_amp: Filter::default(),
            rails: Clipper::new(Curve::Hard, RAIL_VOLTS),
            clipper_low_pass: Filter::default(),
            diodes: Clipper::new(Curve::Tanh, SILICON_VOLTS),
            tone: Tone::new(ToneShape::Fade { low_pass_hz: 320.0, high_pass_hz: 1_160.0 }),
        }
    }

    fn configure(&mut self, drive: f64, tone: f64, rate: f64) {
        self.booster.retune(Filter::high_pass_1(Self::BOOSTER_HIGH_PASS_HZ, rate));
        // Yeh eq. 16: Rt = D·100k, Rb = (1 − D)·100k + 4.7k, Cz = 1 µF, Cc = 250 pF.
        let d = drive.clamp(1e-3, 1.0);
        let (top, bottom) = (d * 100e3, (1.0 - d) * 100e3 + 4.7e3);
        let (p, q) = (1.0 / (top * 250e-12), 1.0 / (bottom * 1e-6));
        let numerator = [p * q, p + q + 1.0 / (bottom * 250e-12), 1.0, 0.0];
        self.op_amp.retune(Filter::analog(numerator, [p * q, p + q, 1.0, 0.0], 2, rate));
        self.clipper_low_pass.retune(Filter::low_pass_1(Self::CLIPPER_LOW_PASS_HZ, rate));
        self.tone.configure(tone, rate);
    }

    fn process(&mut self, x: f64) -> f64 {
        let boosted = db_to_gain(Self::BOOSTER_GAIN_DB) * self.booster.process(x);
        let amplified = self.rails.process(self.op_amp.process(boosted));
        let clipped = self.diodes.process(self.clipper_low_pass.process(amplified));
        self.tone.process(clipped)
    }
}

/// RAT: LM308 with two RC legs to ground (1.5 kHz and 60 Hz), limited gain-bandwidth, silicon
/// diodes to ground, then the Filter control.
#[derive(Clone, Copy, Debug)]
pub struct Mice {
    upper_leg: Filter,
    lower_leg: Filter,
    gain_bandwidth: Filter,
    distortion_ohms: f64,
    rails: Clipper,
    diodes: Clipper,
    tone: Tone,
}

impl Mice {
    fn new() -> Self {
        Self {
            upper_leg: Filter::default(),
            lower_leg: Filter::default(),
            gain_bandwidth: Filter::default(),
            distortion_ohms: 0.0,
            rails: Clipper::new(Curve::Hard, RAIL_VOLTS),
            diodes: Clipper::new(Curve::Tanh, SILICON_VOLTS),
            tone: Tone::new(ToneShape::RatFilter),
        }
    }

    fn configure(&mut self, drive: f64, tone: f64, rate: f64) {
        self.distortion_ohms = 100e3 * audio_taper(drive);
        self.upper_leg.retune(Filter::high_pass_1(1.0 / (TAU * 47.0 * 2.2e-6), rate));
        self.lower_leg.retune(Filter::high_pass_1(1.0 / (TAU * 560.0 * 4.7e-6), rate));
        let closed_loop_hz = GAIN_BANDWIDTH_HZ / (1.0 + self.distortion_ohms / 47.0);
        let feedback_cap_hz = 1.0 / (TAU * self.distortion_ohms.max(1.0) * 100e-12);
        self.gain_bandwidth.retune(Filter::low_pass_1(closed_loop_hz.min(feedback_cap_hz), rate));
        self.tone.configure(tone, rate);
    }

    fn process(&mut self, x: f64) -> f64 {
        let legs = self.upper_leg.process(x) / 47.0 + self.lower_leg.process(x) / 560.0;
        let amplified = x + self.gain_bandwidth.process(self.distortion_ohms * legs);
        let clipped = self.diodes.process(self.rails.process(amplified));
        self.tone.process(clipped)
    }
}

/// Distortion+: 741 with a 47 nF leg (high-pass rises with gain), germanium diodes behind 10k / 1 nF.
#[derive(Clone, Copy, Debug)]
pub struct YellowDrive {
    leg: Filter,
    gain: f64,
    gain_bandwidth: Filter,
    rails: Clipper,
    clipper_low_pass: Filter,
    diodes: Clipper,
    tone: Tone,
}

impl YellowDrive {
    const CLIPPER_LOW_PASS_HZ: f64 = 1.0 / (TAU * 10e3 * 1e-9);

    fn new() -> Self {
        Self {
            leg: Filter::default(),
            gain: 0.0,
            gain_bandwidth: Filter::default(),
            rails: Clipper::new(Curve::Hard, RAIL_VOLTS),
            clipper_low_pass: Filter::default(),
            diodes: Clipper::new(Curve::Soft, GERMANIUM_VOLTS),
            // The real pedal has no tone control; fully up is the original sound.
            tone: Tone::new(ToneShape::Sweep { low_hz: 1_500.0, high_hz: Self::CLIPPER_LOW_PASS_HZ }),
        }
    }

    fn configure(&mut self, drive: f64, tone: f64, rate: f64) {
        let ground_leg_ohms = 4.7e3 + 1e6 * audio_taper(1.0 - drive);
        self.gain = 1e6 / ground_leg_ohms;
        self.leg.retune(Filter::high_pass_1(1.0 / (TAU * ground_leg_ohms * 47e-9), rate));
        self.gain_bandwidth.retune(Filter::low_pass_1(GAIN_BANDWIDTH_HZ / (1.0 + self.gain), rate));
        self.clipper_low_pass.retune(Filter::low_pass_1(Self::CLIPPER_LOW_PASS_HZ, rate));
        self.tone.configure(tone, rate);
    }

    fn process(&mut self, x: f64) -> f64 {
        let amplified = self.rails.process(x + self.gain_bandwidth.process(self.gain * self.leg.process(x)));
        let clipped = self.diodes.process(self.clipper_low_pass.process(amplified));
        self.tone.process(clipped)
    }
}

/// Tube Screamer: the input plus a clipped, high-passed (720 Hz) and amplified copy, then a low-pass tone.
#[derive(Clone, Copy, Debug)]
pub struct TubeLouder {
    leg: Filter,
    feedback_low_pass: Filter,
    gain: f64,
    diodes: Clipper,
    tone: Tone,
}

impl TubeLouder {
    fn new() -> Self {
        Self {
            leg: Filter::default(),
            feedback_low_pass: Filter::default(),
            gain: 0.0,
            diodes: Clipper::new(Curve::Soft, SILICON_VOLTS),
            tone: Tone::new(ToneShape::Sweep { low_hz: 723.0, high_hz: 6_000.0 }),
        }
    }

    fn configure(&mut self, drive: f64, tone: f64, rate: f64) {
        let feedback_ohms = 51e3 + 500e3 * audio_taper(drive);
        self.gain = feedback_ohms / 4.7e3;
        self.leg.retune(Filter::high_pass_1(1.0 / (TAU * 4.7e3 * 47e-9), rate));
        self.feedback_low_pass.retune(Filter::low_pass_1(1.0 / (TAU * feedback_ohms * 51e-12), rate));
        self.tone.configure(tone, rate);
    }

    fn process(&mut self, x: f64) -> f64 {
        let branch = self.feedback_low_pass.process(self.gain * self.leg.process(x));
        self.tone.process(x + self.diodes.process(branch))
    }
}

/// Big Muff: input booster, two band-limited transistor clipping stages, LP/HP fade tone.
#[derive(Clone, Copy, Debug)]
pub struct BigQuilt {
    booster: Cascade<2>,
    first: Cascade<2>,
    second: Cascade<2>,
    sustain: f64,
    first_clipper: Clipper,
    second_clipper: Clipper,
    booster_high_pass_hz: f64,
    tone: Tone,
}

impl BigQuilt {
    const BOOSTER_GAIN_DB: f64 = 16.7;
    const FIRST_STAGE_GAIN_DB: f64 = 23.4;
    const SECOND_STAGE_GAIN_DB: f64 = 25.2;
    const GUITAR_HIGH_PASS_HZ: f64 = 90.0;
    /// The bass version lets the low end into the clipping stages.
    const BASS_HIGH_PASS_HZ: f64 = 30.0;

    fn new(booster_high_pass_hz: f64) -> Self {
        Self {
            booster: Cascade::default(),
            first: Cascade::default(),
            second: Cascade::default(),
            sustain: 0.0,
            first_clipper: Clipper::new(Curve::Tanh, SILICON_VOLTS),
            second_clipper: Clipper::new(Curve::Tanh, SILICON_VOLTS),
            booster_high_pass_hz,
            tone: Tone::new(ToneShape::Fade { low_pass_hz: 408.0, high_pass_hz: 1_800.0 }),
        }
    }

    fn configure(&mut self, drive: f64, tone: f64, rate: f64) {
        let band = |low_hz, high_hz| Cascade { stages: [Filter::high_pass_1(low_hz, rate), Filter::low_pass_1(high_hz, rate)] };
        self.booster.retune(band(self.booster_high_pass_hz, 1_200.0));
        self.first.retune(band(55.0, 1_780.0));
        self.second.retune(band(94.0, 1_170.0));
        // Sustain is a linear pot dividing the signal into the first clipping stage.
        self.sustain = drive.max(0.01);
        self.tone.configure(tone, rate);
    }

    fn process(&mut self, x: f64) -> f64 {
        let boosted = db_to_gain(Self::BOOSTER_GAIN_DB) * self.booster.process(x);
        let first = self.first_clipper.process(db_to_gain(Self::FIRST_STAGE_GAIN_DB) * self.sustain * self.first.process(boosted));
        let second = self.second_clipper.process(db_to_gain(Self::SECOND_STAGE_GAIN_DB) * self.second.process(first));
        self.tone.process(second)
    }
}

/// What follows the clipping curve in a [`Drive`].
#[derive(Clone, Copy, Debug)]
enum PostFilter {
    None,
    /// Speaker emulation: second-order low-pass.
    LowPass(f64),
    /// A fixed bell (Hz, dB).
    Bell(f64, f64),
}

/// Gain into one curve, a fixed post filter and a treble shelf: the bass drives and the warm vocal.
#[derive(Clone, Copy, Debug)]
pub struct Drive {
    max_gain_db: f64,
    gain: f64,
    clipper: Clipper,
    post_filter: PostFilter,
    post: Filter,
    tone: Tone,
}

impl Drive {
    fn new(max_gain_db: f64, curve: Curve, volts: f64, post_filter: PostFilter) -> Self {
        Self {
            max_gain_db,
            gain: 1.0,
            clipper: Clipper::new(curve, volts),
            post_filter,
            post: Filter::default(),
            tone: Tone::new(ToneShape::Treble),
        }
    }

    fn configure(&mut self, drive: f64, tone: f64, rate: f64) {
        self.gain = db_to_gain(self.max_gain_db * drive);
        match self.post_filter {
            PostFilter::None => {}
            PostFilter::LowPass(hz) => self.post.retune(Filter::low_pass(hz, BUTTERWORTH_Q, rate)),
            PostFilter::Bell(hz, gain_db) => self.post.retune(Filter::bell(hz, BUTTERWORTH_Q, gain_db, rate)),
        }
        self.tone.configure(tone, rate);
    }

    fn process(&mut self, x: f64) -> f64 {
        let clipped = self.clipper.process(self.gain * x);
        self.tone.process(self.post.process(clipped))
    }
}

/// polish-dsp's tape model (anchored to real tape distortion levels).
pub struct TapeMode {
    tape: Tape,
    rate: f64,
    settings: TapeSettings,
    tone: Tone,
}

impl TapeMode {
    const MAX_DRIVE_DB: f64 = 18.0;

    fn configure(&mut self, drive: f64, tone: f64, rate: f64) {
        if self.rate != rate {
            self.tape = Tape::new(rate as f32);
            self.rate = rate;
        }
        self.settings.drive_db = (Self::MAX_DRIVE_DB * drive) as f32;
        self.tone.configure(tone, rate);
    }

    fn process(&mut self, x: f64) -> f64 {
        let sample = x as f32;
        self.tone.process(self.tape.process([sample, sample], &self.settings)[0] as f64)
    }
}

/// One channel's circuit; the variant follows the selected model.
pub enum Circuit {
    Chief(Chief),
    Mice(Mice),
    YellowDrive(YellowDrive),
    TubeLouder(TubeLouder),
    BigQuilt(BigQuilt),
    Drive(Drive),
    Tape(TapeMode),
    Telephone(Telephone),
    Crush(Crush),
}

impl Circuit {
    /// Never allocates, so the audio thread can switch models.
    pub fn new(model: Model) -> Self {
        let volts_bass = 1.0;
        match model {
            Model::Chief => Self::Chief(Chief::new()),
            Model::Mice | Model::MiceBass => Self::Mice(Mice::new()),
            Model::YellowDrive => Self::YellowDrive(YellowDrive::new()),
            Model::TubeLouder => Self::TubeLouder(TubeLouder::new()),
            Model::BigQuilt => Self::BigQuilt(BigQuilt::new(BigQuilt::GUITAR_HIGH_PASS_HZ)),
            Model::BigPillow => Self::BigQuilt(BigQuilt::new(BigQuilt::BASS_HIGH_PASS_HZ)),
            Model::GritBox => Self::Drive(Drive::new(40.0, Curve::Tube, volts_bass, PostFilter::LowPass(5_000.0))),
            // CMOS inverters on 9 V clip softly and later than diodes.
            Model::Obsidian => Self::Drive(Drive::new(46.0, Curve::Tanh, 1.5, PostFilter::None)),
            // SVT "Ultra Lo": about −10 dB at 500 Hz.
            Model::Cramped => Self::Drive(Drive::new(30.0, Curve::Tube, volts_bass, PostFilter::Bell(500.0, -10.0))),
            // Vocals run hotter than an instrument at the pedal input: twice the headroom.
            Model::WarmTube => Self::Drive(Drive::new(24.0, Curve::Tube, 2.0 * volts_bass, PostFilter::None)),
            Model::Tape => Self::Tape(TapeMode {
                tape: Tape::new(48_000.0),
                rate: 48_000.0,
                settings: TapeSettings { color: 0.5, ..Default::default() },
                tone: Tone::new(ToneShape::Treble),
            }),
            Model::Telephone => Self::Telephone(Telephone::default()),
            Model::FuzzCrush => Self::Crush(Crush::default()),
        }
    }

    pub fn configure(&mut self, drive: f64, tone: f64, rate: f64) {
        match self {
            Self::Chief(c) => c.configure(drive, tone, rate),
            Self::Mice(c) => c.configure(drive, tone, rate),
            Self::YellowDrive(c) => c.configure(drive, tone, rate),
            Self::TubeLouder(c) => c.configure(drive, tone, rate),
            Self::BigQuilt(c) => c.configure(drive, tone, rate),
            Self::Drive(c) => c.configure(drive, tone, rate),
            Self::Tape(c) => c.configure(drive, tone, rate),
            Self::Telephone(c) => c.configure(drive, tone, rate),
            Self::Crush(c) => c.configure(drive, tone, rate),
        }
    }

    pub fn process(&mut self, x: f64) -> f64 {
        match self {
            Self::Chief(c) => c.process(x),
            Self::Mice(c) => c.process(x),
            Self::YellowDrive(c) => c.process(x),
            Self::TubeLouder(c) => c.process(x),
            Self::BigQuilt(c) => c.process(x),
            Self::Drive(c) => c.process(x),
            Self::Tape(c) => c.process(x),
            Self::Telephone(c) => c.process(x),
            Self::Crush(c) => c.process(x),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 192_000.0;

    /// Small-signal gain (dB) of a circuit at `hz`: a tiny sine, so no clipping.
    fn small_signal_gain_db(model: Model, drive: f64, tone: f64, hz: f64) -> f64 {
        let mut circuit = Circuit::new(model);
        circuit.configure(drive, tone, RATE);
        let amplitude = 1e-6;
        let samples = (0.2 * RATE) as usize;
        let mut peak: f64 = 0.0;
        for n in 0..samples {
            let y = circuit.process(amplitude * (TAU * hz * n as f64 / RATE).sin());
            if n > samples / 2 {
                peak = peak.max(y.abs());
            }
        }
        20.0 * (peak / amplitude).log10()
    }

    #[test]
    fn tube_louder_boosts_mids_more_than_bass_like_the_circuit() {
        // HP part gain R2/R1 = 10.9 at minimum drive: mids get ~+21 dB, 100 Hz only what leaks
        // through the first-order 720 Hz high-pass (~+6 dB).
        let bass = small_signal_gain_db(Model::TubeLouder, 0.0, 1.0, 100.0);
        let mids = small_signal_gain_db(Model::TubeLouder, 0.0, 1.0, 1_500.0);
        assert!((4.0..7.0).contains(&bass), "100 Hz {bass:.1} dB");
        assert!((15.0..22.0).contains(&mids), "1.5 kHz {mids:.1} dB");
    }

    #[test]
    fn mice_reaches_the_rats_gain() {
        // 1 + 100k/47 = 67 dB at full distortion above 1.5 kHz, before gain-bandwidth and tone.
        let mut mice = Mice::new();
        mice.configure(1.0, 1.0, RATE);
        assert!((20.0 * (1.0 + mice.distortion_ohms / 47.0).log10() - 66.6).abs() < 0.5);
        let gain = small_signal_gain_db(Model::Mice, 0.5, 1.0, 400.0);
        assert!(gain > 30.0, "mid drive at 400 Hz: {gain:.1} dB");
    }

    #[test]
    fn yellow_drive_tops_out_at_46_db() {
        let gain = small_signal_gain_db(Model::YellowDrive, 1.0, 1.0, 2_000.0);
        assert!((40.0..47.0).contains(&gain), "{gain:.1} dB");
    }

    #[test]
    fn muff_tone_scoops_the_mids_at_noon() {
        let mut tone = Tone::new(ToneShape::Fade { low_pass_hz: 408.0, high_pass_hz: 1_800.0 });
        tone.configure(0.5, RATE);
        let level = |hz: f64| {
            let mut t = tone;
            let (mut peak, samples) = (0.0f64, (0.1 * RATE) as usize);
            for n in 0..samples {
                let y = t.process((TAU * hz * n as f64 / RATE).sin());
                if n > samples / 2 {
                    peak = peak.max(y.abs());
                }
            }
            20.0 * peak.log10()
        };
        // ElectroSmash: about −13.5 dB at 1 kHz with the tone at noon.
        let notch = level(1_000.0);
        assert!((-16.0..-11.0).contains(&notch), "1 kHz {notch:.1} dB");
        assert!(level(100.0) > notch + 5.0 && level(8_000.0) > notch + 5.0);
    }

    #[test]
    fn every_model_limits_a_loud_input() {
        use super::Model::*;
        for model in [Chief, Mice, YellowDrive, TubeLouder, BigQuilt, GritBox, Obsidian, BigPillow, Cramped, MiceBass, WarmTube, Tape, Telephone, FuzzCrush] {
            let mut circuit = Circuit::new(model);
            circuit.configure(1.0, 0.5, RATE);
            let peak = (0..20_000).map(|n| circuit.process(2.0 * (TAU * 220.0 * n as f64 / RATE).sin()).abs()).fold(0.0, f64::max);
            assert!(peak.is_finite() && peak < 6.0, "{model:?}: {peak}");
        }
    }
}
