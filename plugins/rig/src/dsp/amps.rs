//! Six amps, each built from its circuit values (RESEARCH.md "Amps" lists every value and its source):
//! tube stages as a static clipping curve at the grid and the stage's linear gain after it (Pakarinen &
//! Yeh 2009: the real-time route), the passive networks between stages (coupling caps, volume pots,
//! bright caps, mixers, tone stacks) solved from their parts in `network`, then a push-pull power stage
//! whose headroom is the power tubes' grid bias and sags with the supply.
//! Signal level: 1.0 = 1 V. Runs at the oversampled rate.

use super::network::{GROUND, Network};
use polish_dsp::filters::{Filter, audio_taper};
use nice_plug::prelude::Enum;
#[cfg(test)]
use std::f64::consts::TAU;

// 12AX7 typical operation (RCA): µ and plate resistance; the Child-law constant from Ia = 1.2 mA at
// Va = 250 V, Vg = −2 V.
const MU: f64 = 100.0;
const PLATE_OHMS: f64 = 62.5e3;
const CHILD_K: f64 = 1.2e-3 / 0.353_553_390_593_273_8; // 1.2 mA / 0.5^1.5
/// Preamp supply: the Top Boost's 290 V node (OS/010), used for every preamp (others not in our sources).
const PREAMP_SUPPLY: f64 = 290.0;
/// Grid stopper and guitar cable: the networks' input sees about this much.
const INPUT_SOURCE_OHMS: f64 = 1e3;
/// Cathode follower output impedance (Yeh & Smith: about 1 kΩ load on the stack's input).
const CATHODE_FOLLOWER_OHMS: f64 = 1e3;
const GRID_LEAK_OHMS: f64 = 1e6;
/// Supply sag: depth at full power and its time constants (research_notes amps_round3.md "Supply sag").
const TUBE_RECTIFIER_SAG: f64 = 0.15;
const SOLID_STATE_SAG: f64 = 0.11;
const SAG_ATTACK_S: f64 = 0.0038;
const SAG_RELEASE_S: f64 = 0.16;
/// Full power reads this far under 0 dBFS, so a cranked amp leaves room for the pedals after it.
const FULL_POWER_DBFS: f64 = -6.0;
const STAGES: usize = 4;
/// The Hiwatt-style follower's output impedance (Ampbooks, Hiwatt phase inverter page: ≈ 617 Ω).
const HIWATT_FOLLOWER_OHMS: f64 = 617.0;
/// The tweed's follower as the stack's source (Robinette, TMB tone stack page: 1.3 kΩ for the 5F6-A).
const TWEED_FOLLOWER_OHMS: f64 = 1.3e3;
/// Default volume: where the blackface amp measures 1.5 % multitone distortion, under polish-dsp's 3 %
/// "heavy" line (presets.rs `print_multitone_by_volume`).
pub const CLEAN_VOLUME: f64 = 0.2;

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum AmpModel {
    /// '59 tweed bass amp (5F6-A).
    #[name = "Honey 59"]
    Honey,
    /// Blackface 1x12 with reverb (AB763).
    #[name = "Blackline"]
    Blackline,
    /// Late-60s 100 W lead head, bright channel.
    #[name = "Gold Panel"]
    GoldPanel,
    /// Early-80s master-volume lead head.
    #[name = "Eighty Lead"]
    EightyLead,
    /// 4×EL84 combo with the treble-and-bass boost unit.
    #[name = "Chime 30"]
    Chime30,
    /// 2×EL84 combo with a pentode front end.
    #[name = "Chime 15"]
    Chime15,
    /// 4×EL34 head with deep feedback and a fixed-bias inverter: loud and clean. Appended last: saved
    /// projects store the position.
    #[name = "Studio 100"]
    Studio100,
}

/// Which knobs the real front panel has (the editor shows only these).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Knob {
    Volume,
    Treble,
    Middle,
    Bass,
    Master,
    Cut,
}

impl AmpModel {
    pub fn knobs(self) -> &'static [Knob] {
        use Knob::*;
        match self {
            Self::Honey => &[Volume, Treble, Bass, Middle],
            Self::Blackline => &[Volume, Treble, Bass],
            Self::GoldPanel => &[Volume, Treble, Middle, Bass],
            Self::EightyLead => &[Volume, Master, Treble, Middle, Bass],
            Self::Chime30 => &[Volume, Treble, Bass, Cut],
            Self::Chime15 => &[Volume, Cut],
            Self::Studio100 => &[Volume, Treble, Middle, Bass, Master],
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Honey => "Tweed bass amp: loose, warm breakup, 4×10 era.",
            Self::Blackline => "Blackface 1×12: scooped, clean, sags when pushed.",
            Self::GoldPanel => "100 W lead head: bright channel, crunch when loud.",
            Self::EightyLead => "Master-volume head: cold-clipper stage, tight distortion.",
            Self::Chime30 => "4×EL84 combo, boost unit: chime, no feedback.",
            Self::Chime15 => "2×EL84 combo, pentode input: early, warm breakup.",
            Self::Studio100 => "4×EL34 head, deep feedback: huge clean headroom.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AmpSettings {
    pub enabled: bool,
    pub model: AmpModel,
    pub volume: f64,
    pub treble: f64,
    pub middle: f64,
    pub bass: f64,
    pub master: f64,
    pub cut: f64,
}

impl Default for AmpSettings {
    /// Tone knobs at noon (the tone-stack papers' reference setting), volume clean, the amp on.
    fn default() -> Self {
        Self { enabled: true, model: AmpModel::Blackline, volume: CLEAN_VOLUME, treble: 0.5, middle: 0.5, bass: 0.5, master: 0.5, cut: 0.5 }
    }
}

/// Common-cathode triode (or pentode) stage: where it clips at the grid, its gain, and its output impedance.
#[derive(Clone, Copy, Debug)]
struct Tube {
    /// Grid volts to grid conduction (positive) and to cutoff (negative side), both > 0.
    positive: f64,
    negative: f64,
    gain: Filter,
    output_ohms: f64,
}

/// A 12AX7 stage from its plate load, cathode resistor and bypass cap (0 = unbypassed): the operating point
/// by the Child law, then A(s) = µ·Rl / (Rl + ra + (µ+1)·Zk(s)) and Zout = Rl ∥ ra (amps_round3.md).
fn triode(load: f64, cathode: f64, bypass: f64, rate: f64) -> Tube {
    triode_of(TWELVE_AX7, load, cathode, bypass, rate)
}

/// A triode type: µ, plate resistance and the Child-law constant (data sheet typical operation).
#[derive(Clone, Copy, Debug)]
struct Triode {
    mu: f64,
    plate_ohms: f64,
    child_k: f64,
}

const TWELVE_AX7: Triode = Triode { mu: MU, plate_ohms: PLATE_OHMS, child_k: CHILD_K };
/// 12AY7 (RCA): µ = 44, rₐ = 25 kΩ; Ia = 3 mA at 250 V, −4 V. The tweed's first stage (Ampbooks 5F6-A).
const TWELVE_AY7: Triode = Triode { mu: 44.0, plate_ohms: 25e3, child_k: 3e-3 / 2.177_454 };

fn triode_of(tube: Triode, load: f64, cathode: f64, bypass: f64, rate: f64) -> Tube {
    let Triode { mu, plate_ohms, .. } = tube;
    let current = operating_current(tube, load, cathode);
    let plate_volts = PREAMP_SUPPLY - current * load;
    // Zk = Rk / (1 + s·Rk·Ck): A(s) = µRl(1 + sRkCk) / ((Rl + ra + (µ+1)Rk) + s(Rl + ra)RkCk).
    let tau = cathode * bypass;
    let numerator = [mu * load, mu * load * tau, 0.0, 0.0];
    let denominator = [load + plate_ohms + (mu + 1.0) * cathode, (load + plate_ohms) * tau, 0.0, 0.0];
    let gain = Filter::analog(numerator, denominator, 1, rate);
    let mid_gain = mu * load / (load + plate_ohms + if bypass > 0.0 { 0.0 } else { (mu + 1.0) * cathode });
    Tube {
        positive: current * cathode,
        // The plate can rise only to the supply before the tube cuts off.
        negative: ((PREAMP_SUPPLY - plate_volts) / mid_gain).max(0.05),
        gain,
        output_ohms: load * plate_ohms / (load + plate_ohms),
    }
}

/// Plate current where the Child law meets the load line: Ia = K·(Vg + Va/µ)^1.5, Va = B+ − Ia·Rl, Vg = −Ia·Rk.
fn operating_current(tube: Triode, load: f64, cathode: f64) -> f64 {
    let (mut low, mut high) = (0.0, PREAMP_SUPPLY / load);
    for _ in 0..60 {
        let current = 0.5 * (low + high);
        let drive = (-current * cathode + (PREAMP_SUPPLY - current * load) / tube.mu).max(0.0);
        if tube.child_k * drive.powf(1.5) > current { low = current } else { high = current }
    }
    0.5 * (low + high)
}

/// The Chime 15's EF86 pentode (Ampbooks AC15): 220 kΩ plate at ~90 V from 291 V, 2.2 kΩ cathode with 25 µF,
/// gain ≈ 180 with that load (EF86 data sheet, resistance-coupled table).
fn pentode(rate: f64) -> Tube {
    const SUPPLY: f64 = 291.0;
    const PLATE_VOLTS: f64 = 90.0;
    const LOAD: f64 = 220e3;
    const CATHODE: f64 = 2.2e3;
    const BYPASS: f64 = 25e-6;
    const GAIN: f64 = 180.0;
    let transconductance = GAIN / LOAD;
    let current = (SUPPLY - PLATE_VOLTS) / LOAD;
    // A(s) = gm·Rl / (1 + gm·Zk(s)).
    let tau = CATHODE * BYPASS;
    let numerator = [GAIN, GAIN * tau, 0.0, 0.0];
    let denominator = [1.0 + transconductance * CATHODE, tau, 0.0, 0.0];
    Tube { positive: current * CATHODE, negative: (SUPPLY - PLATE_VOLTS) / GAIN, gain: Filter::analog(numerator, denominator, 1, rate), output_ohms: LOAD }
}

/// Asymmetric soft clip with first-order ADAA: knee `positive` above zero and `negative` below.
#[derive(Clone, Copy, Debug, Default)]
struct GridClip {
    positive: f64,
    negative: f64,
    previous: f64,
}

fn log_cosh(x: f64) -> f64 {
    let a = x.abs();
    a + (-2.0 * a).exp().ln_1p() - std::f64::consts::LN_2
}

impl GridClip {
    fn knee(&self, x: f64) -> f64 {
        if x >= 0.0 { self.positive } else { self.negative }
    }

    fn shape(&self, x: f64) -> f64 {
        let k = self.knee(x);
        k * (x / k).tanh()
    }

    fn antiderivative(&self, x: f64) -> f64 {
        let k = self.knee(x);
        k * k * log_cosh(x / k)
    }

    fn process(&mut self, x: f64) -> f64 {
        let difference = x - self.previous;
        let y = if difference.abs() < 1e-6 { self.shape(0.5 * (x + self.previous)) } else { (self.antiderivative(x) - self.antiderivative(self.previous)) / difference };
        self.previous = x;
        y
    }
}

/// One tube and the network after it.
#[derive(Clone, Copy, Debug)]
struct Stage {
    clip: GridClip,
    gain: Filter,
    /// Common-cathode stages invert; a buffer (cathode follower) is gain 1, unclipped.
    buffer: bool,
    after: Filter,
}

impl Stage {
    fn process(&mut self, x: f64) -> f64 {
        let amplified = if self.buffer { x } else { -self.gain.process(self.clip.process(x)) };
        self.after.process(amplified)
    }
}

/// A Fender/Marshall TMB stack (Yeh & Smith fig. 1 topology). Nodes: 1 input, 2 treble pot top, 3 treble
/// wiper (output), 4 treble pot bottom / bass top, 5 slope junction, 6 mid pot top, 7 mid wiper (to the mid
/// cap). Bass is a variable resistor; the mid pot's wiper takes the mid cap, which gives Yeh & Smith's m²
/// terms (use m = 1 with a fixed resistor).
#[allow(clippy::too_many_arguments)]
pub fn fender_stack(c1: f64, c2: f64, c3: f64, r1: f64, r2: f64, r3: f64, r4: f64, source: f64, t: f64, m: f64, l: f64) -> Network {
    Network::new(7, source, 3)
        .capacitor(1, 2, c1)
        .pot(2, 3, 4, r1, t)
        .resistor(1, 5, r4)
        .capacitor(5, 4, c2)
        .capacitor(5, 7, c3)
        .variable(4, 6, r2, l)
        .pot(6, 7, GROUND, r3, m)
}

/// Coupling cap into a volume pot (audio taper), optional bright cap across the pot's top half; output at the
/// wiper. Nodes: 1 input, 2 pot top, 3 wiper.
fn volume(source: f64, coupling: f64, pot: f64, rotation: f64, bright: Option<f64>) -> Network {
    let network = Network::new(3, source, 3).capacitor(1, 2, coupling).pot(2, 3, GROUND, pot, audio_taper(rotation));
    match bright {
        Some(farads) => network.capacitor(2, 3, farads),
        None => network,
    }
}

/// Coupling cap into the next grid's leak resistor.
fn coupling(source: f64, farads: f64, grid: f64) -> Network {
    Network::new(2, source, 2).capacitor(1, 2, farads).resistor(2, GROUND, grid)
}

/// What the power section is built from (RESEARCH.md "Amps").
#[derive(Clone, Copy, Debug)]
struct PowerSpec {
    /// Phase inverter's gain to each power-tube grid.
    inverter_gain: f64,
    /// Power tubes' grid bias, V: the grid swing that reaches full power.
    bias_volts: f64,
    tube_rectifier: bool,
    /// Volts fed back to the inverter at full power: 0 for no feedback.
    feedback_volts: f64,
}

/// Long-tail pair gain to each side: µ·Rl/(Rl + rₐ), halved because each side gets half (derived).
fn long_tail_gain(mu: f64, plate_ohms: f64, load: f64) -> f64 {
    0.5 * mu * load / (load + plate_ohms)
}

/// The usual inverter: a 12AX7 with 100 kΩ plate loads.
fn twelve_ax7_inverter() -> f64 {
    long_tail_gain(MU, PLATE_OHMS, 100e3)
}

/// 12AT7 / ECC81 (data sheet typical operation): µ = 60, rₐ ≈ 15 kΩ at a long-tail pair's current.
const ECC81_MU: f64 = 60.0;
const ECC81_PLATE_OHMS: f64 = 15e3;

/// Feedback from the speaker tap through `feedback_ohms` into the inverter's `tail_ohms`, at full power
/// (`watts` into `tap_ohms`): the tap's peak voltage √(2·P·R) times the divider.
fn feedback_volts(feedback_ohms: f64, tail_ohms: f64, watts: f64, tap_ohms: f64) -> f64 {
    (2.0 * watts * tap_ohms).sqrt() * tail_ohms / (feedback_ohms + tail_ohms)
}

/// Power section: the phase inverter's gain, the push-pull pair clipping at the grid bias (both halves
/// alike), global negative feedback around both, and the supply sag shrinking the headroom as the amp
/// works harder.
#[derive(Clone, Copy, Debug)]
struct Power {
    inverter_gain: f64,
    spec: PowerSpec,
    sag_depth: f64,
    sag: f64,
    sag_attack: f64,
    sag_release: f64,
    /// Last solution of the feedback loop (Newton's starting point).
    previous: f64,
    headroom: f64,
}

const NEWTON_STEPS: usize = 4;

impl Power {
    fn new(spec: PowerSpec, rate: f64) -> Self {
        let inverter_gain = spec.inverter_gain;
        let coefficient = |seconds: f64| (-1.0 / (seconds * rate)).exp();
        Self {
            inverter_gain,
            spec,
            sag_depth: if spec.tube_rectifier { TUBE_RECTIFIER_SAG } else { SOLID_STATE_SAG },
            sag: 0.0,
            sag_attack: coefficient(SAG_ATTACK_S),
            sag_release: coefficient(SAG_RELEASE_S),
            previous: 0.0,
            headroom: spec.bias_volts,
        }
    }

    /// Output scaled so full power is ±1. With headroom h and bias b, the grid sees u·h where
    /// u = G·x/h − (G·F/b)·tanh(u): the feedback is solved in the same sample (Newton), not delayed.
    fn process(&mut self, x: f64) -> f64 {
        let drive = self.inverter_gain * x / self.headroom;
        let loop_gain = self.inverter_gain * self.spec.feedback_volts / self.spec.bias_volts;
        let mut u = self.previous;
        for _ in 0..NEWTON_STEPS {
            let t = u.tanh();
            u -= (u + loop_gain * t - drive) / (1.0 + loop_gain * (1.0 - t * t));
        }
        self.previous = u;
        let out = u.tanh() * self.headroom / self.spec.bias_volts;
        let power = out * out;
        let coefficient = if power > self.sag { self.sag_attack } else { self.sag_release };
        self.sag = power + (self.sag - power) * coefficient;
        self.headroom = self.spec.bias_volts * (1.0 - self.sag_depth * self.sag.min(1.0));
        out
    }
}

pub struct Amp {
    model: AmpModel,
    stages: [Stage; STAGES],
    count: usize,
    /// Before the first tube (the Chime 30's input volume).
    input: Filter,
    /// After the phase inverter (cut controls).
    output: Filter,
    power: Power,
    full_power_gain: f64,
    settings: Option<AmpSettings>,
}

impl Amp {
    pub fn new(rate: f64) -> Self {
        let mut amp = Self {
            model: AmpModel::Blackline,
            stages: [EMPTY; STAGES],
            count: 0,
            input: Filter::default(),
            output: Filter::default(),
            power: Power::new(PowerSpec { inverter_gain: twelve_ax7_inverter(), bias_volts: 1.0, tube_rectifier: false, feedback_volts: 0.0 }, rate),
            full_power_gain: 10f64.powf(FULL_POWER_DBFS / 20.0),
            settings: None,
        };
        amp.configure(&AmpSettings::default(), rate);
        amp
    }

    /// Rebuilds the networks when a knob moves; filter states and the sag carry over.
    pub fn configure(&mut self, s: &AmpSettings, rate: f64) {
        if self.settings == Some(*s) {
            return;
        }
        let model_changed = self.settings.is_none_or(|old| old.model != s.model);
        self.settings = Some(*s);
        let ((stages, count), input, output, power) = design(s, rate);
        for (index, stage) in stages[..count].iter().enumerate() {
            let target = &mut self.stages[index];
            if model_changed {
                *target = *stage;
            } else {
                target.clip.positive = stage.clip.positive;
                target.clip.negative = stage.clip.negative;
                target.gain.retune(stage.gain);
                target.after.retune(stage.after);
            }
        }
        self.count = count;
        self.input.retune(input);
        self.output.retune(output);
        if model_changed {
            self.model = s.model;
            self.power = Power::new(power, rate);
        }
    }

    pub fn process(&mut self, x: f64) -> f64 {
        let mut signal = self.input.process(x);
        for stage in &mut self.stages[..self.count] {
            signal = stage.process(signal);
        }
        self.full_power_gain * self.power.process(self.output.process(signal))
    }

    pub fn model(&self) -> AmpModel {
        self.model
    }
}

fn tube_stage(tube: Tube, after: Network, rate: f64) -> Stage {
    Stage { clip: GridClip { positive: tube.positive, negative: tube.negative, previous: 0.0 }, gain: tube.gain, buffer: false, after: after.filter(rate) }
}

fn buffer(after: Network, rate: f64) -> Stage {
    Stage { clip: GridClip { positive: 1.0, negative: 1.0, previous: 0.0 }, gain: Filter::default(), buffer: true, after: after.filter(rate) }
}

/// Every amp's circuit: its stages with the networks between them, the input and cut networks, the power
/// section. Values: RESEARCH.md "Amps".
type Stages = ([Stage; STAGES], usize);

const EMPTY: Stage = Stage { clip: GridClip { positive: 1.0, negative: 1.0, previous: 0.0 }, gain: Filter::IDENTITY, buffer: true, after: Filter::IDENTITY };

/// Fixed-size list: knob moves rebuild the stages on the audio thread, so no allocation.
fn fill<const N: usize>(items: [Stage; N]) -> Stages {
    let mut stages = [EMPTY; STAGES];
    stages[..N].copy_from_slice(&items);
    (stages, N)
}

fn design(s: &AmpSettings, rate: f64) -> (Stages, Filter, Filter, PowerSpec) {
    let none = Filter::default();
    match s.model {
        AmpModel::Honey => {
            // Ampbooks 5F6-A: a 12AY7 first stage, 820 Ω and 250 µF shared, 31 dB unloaded and 20 kΩ out
            // (which a 100 kΩ plate gives), 0.02 µF coupling; Robinette: the stack sees 1.3 kΩ.
            let first = triode_of(TWELVE_AY7, 100e3, 820.0, 250e-6, rate);
            let second = triode(100e3, 820.0, 0.0, rate);
            let stack = fender_stack(250e-12, 20e-9, 20e-9, 250e3, 1e6, 25e3, 56e3, TWEED_FOLLOWER_OHMS, s.treble, s.middle, audio_taper(s.bass))
                .resistor(3, GROUND, GRID_LEAK_OHMS);
            let stages = fill([
                tube_stage(first, volume(first.output_ohms, 0.02e-6, 1e6, s.volume, None), rate),
                tube_stage(second, coupling(second.output_ohms, 0.02e-6, GRID_LEAK_OHMS), rate),
                buffer(stack, rate),
            ]);
            // 56 kΩ feedback (Robinette) into the 5 kΩ presence pot, 40 W into the 2 Ω tap; 6L6 at −52 V.
            (stages, none, none, PowerSpec { inverter_gain: twelve_ax7_inverter(), bias_volts: 52.0, tube_rectifier: true, feedback_volts: feedback_volts(56e3, 5e3, 40.0, 2.0) })
        }
        AmpModel::Blackline => {
            let first = triode(100e3, 1.5e3, 0.0, rate);
            let second = triode(100e3, 820.0, 25e-6, rate);
            // Plate-driven stack, loaded by the 1 MΩ volume pot (wiper = node 8).
            let stack = fender_stack(250e-12, 0.1e-6, 0.02e-6, 250e3, 250e3, 6.8e3, 100e3, first.output_ohms, s.treble, 1.0, audio_taper(s.bass))
                .pot(3, 8, GROUND, 1e6, audio_taper(s.volume))
                .output_at(8, 8);
            // 0.047 µF, 220 kΩ mixing resistor, the other channel's 220 kΩ and the next grid to ground.
            let mixer = Network::new(3, second.output_ohms, 3)
                .capacitor(1, 2, 0.047e-6)
                .resistor(2, 3, 220e3)
                .resistor(3, GROUND, 220e3)
                .resistor(3, GROUND, GRID_LEAK_OHMS);
            let stages = fill([tube_stage(first, stack, rate), tube_stage(second, mixer, rate)]);
            // 820 Ω feedback (Robinette) into a 47 Ω tail resistor, 22 W into 8 Ω; 6V6 at −35 V, GZ34.
            (stages, none, none, PowerSpec { inverter_gain: twelve_ax7_inverter(), bias_volts: 35.0, tube_rectifier: true, feedback_volts: feedback_volts(820.0, 47.0, 22.0, 8.0) })
        }
        AmpModel::GoldPanel => {
            let first = triode(100e3, 2.7e3, 0.68e-6, rate);
            let second = triode(100e3, 820.0, 0.0, rate);
            // 0.0022 µF into the 1 MΩ volume; 470 kΩ mixer with its 470 pF bright cap; the normal channel's
            // 470 kΩ mixer to ground (its volume at zero).
            let into_second = volume(first.output_ohms, 0.0022e-6, 1e6, s.volume, None)
                .output_at(4, 4)
                .resistor(3, 4, 470e3)
                .capacitor(3, 4, 470e-12)
                .resistor(4, GROUND, 470e3);
            let stack = marshall_stack(s).resistor(3, GROUND, GRID_LEAK_OHMS);
            let stages = fill([
                tube_stage(first, into_second, rate),
                tube_stage(second, coupling(second.output_ohms, 0.022e-6, GRID_LEAK_OHMS), rate),
                buffer(stack, rate),
            ]);
            // 100 kΩ feedback from the 4 Ω tap into the 22 kΩ ∥ 4.7 kΩ presence network (Robinette), 100 W;
            // EL34 at −36 V, solid-state rectifier.
            (stages, none, none, PowerSpec { inverter_gain: twelve_ax7_inverter(), bias_volts: 36.0, tube_rectifier: false, feedback_volts: feedback_volts(100e3, 22e3 * 4.7e3 / 26.7e3, 100.0, 4.0) })
        }
        AmpModel::EightyLead => {
            let first = triode(100e3, 2.7e3, 0.68e-6, rate);
            let clipper = triode(100e3, 10e3, 0.0, rate);
            let third = triode(100e3, 820.0, 0.0, rate);
            // 0.022 µF into the 1 MΩ preamp volume with its 0.001 µF bright cap; 470 kΩ attenuator with the
            // 470 pF treble peaker into the cold clipper's grid.
            let into_clipper = volume(first.output_ohms, 0.022e-6, 1e6, s.volume, Some(0.001e-6))
                .output_at(4, 4)
                .resistor(3, 4, 470e3)
                .capacitor(3, 4, 470e-12)
                .resistor(4, GROUND, GRID_LEAK_OHMS);
            // Stack into the 1 MΩ master volume.
            let stack = marshall_stack(s).pot(3, 8, GROUND, 1e6, audio_taper(s.master)).output_at(8, 8);
            let stages = fill([
                tube_stage(first, into_clipper, rate),
                tube_stage(clipper, coupling(clipper.output_ohms, 0.022e-6, GRID_LEAK_OHMS), rate),
                tube_stage(third, coupling(third.output_ohms, 0.022e-6, GRID_LEAK_OHMS), rate),
                buffer(stack, rate),
            ]);
            // 100 kΩ feedback from the 4 Ω tap into the 22 kΩ ∥ 4.7 kΩ presence network (Robinette), 100 W;
            // EL34 at −36 V, solid-state rectifier.
            (stages, none, none, PowerSpec { inverter_gain: twelve_ax7_inverter(), bias_volts: 36.0, tube_rectifier: false, feedback_volts: feedback_volts(100e3, 22e3 * 4.7e3 / 26.7e3, 100.0, 4.0) })
        }
        AmpModel::Chime30 => {
            let first = triode(100e3, 1.5e3, 25e-6, rate);
            // Second stage of the normal channel: 220 kΩ plate, unbypassed (Ampbooks AC30: ~30 dB).
            let second = triode(220e3, 1.5e3, 0.0, rate);
            // Input: 500 kΩ log volume with the added 100 pF bright cap.
            let input = Network::new(2, INPUT_SOURCE_OHMS, 2)
                .pot(1, 2, GROUND, 500e3, audio_taper(s.volume))
                .capacitor(1, 2, 100e-12)
                .filter(rate);
            let stack = top_boost_stack(s).resistor(3, 4, 220e3).resistor(4, GROUND, 220e3).output_at(4, 4);
            let stages = fill([
                tube_stage(first, coupling(first.output_ohms, 0.047e-6, GRID_LEAK_OHMS), rate),
                buffer(stack, rate),
                tube_stage(second, coupling(second.output_ohms, 0.047e-6, GRID_LEAK_OHMS), rate),
            ]);
            // Cut: 220 kΩ pot in series with 4.7 nF across the inverter's outputs.
            (stages, input, cut(s.cut, 220e3, 4.7e-9).filter(rate), PowerSpec { inverter_gain: twelve_ax7_inverter(), bias_volts: 10.0, tube_rectifier: true, feedback_volts: 0.0 })
        }
        AmpModel::Chime15 => {
            let first = pentode(rate);
            // 0.01 µF into the volume (1 MΩ assumed), loaded by the inverter's 220 kΩ grid leak.
            let into_inverter = volume(first.output_ohms, 0.01e-6, 1e6, s.volume, None).resistor(3, GROUND, 220e3);
            let stages = fill([tube_stage(first, into_inverter, rate)]);
            // Top cut: 250 kΩ pot with 0.005 µF across the inverter's outputs.
            (stages, none, cut(s.cut, 250e3, 0.005e-6).filter(rate), PowerSpec { inverter_gain: twelve_ax7_inverter(), bias_volts: 13.9, tube_rectifier: true, feedback_volts: 0.0 })
        }
        AmpModel::Studio100 => {
            // Mark Huss's redraw of DR103 S/N 903 (Circuit Codex): normal channel.
            let first = triode(220e3, 1.5e3, 100e-6, rate);
            let second = triode(220e3, 2.2e3, 0.0, rate);
            let driver = triode(100e3, 2.2e3, 0.047e-6, rate);
            // 0.01 µF into the 470 kΩ volume; 470 kΩ mixer into the second stage, the other channel's
            // 470 kΩ mixer to ground through its volume.
            let into_second = volume(first.output_ohms, 0.01e-6, 470e3, s.volume, None)
                .output_at(4, 4)
                .resistor(3, 4, 470e3)
                .resistor(4, GROUND, 470e3);
            // DC-coupled into the cathode follower (its grid barely loads the plate).
            let into_follower = Network::new(1, second.output_ohms, 1).resistor(1, GROUND, 10e6);
            // Stack from the follower, 220 kΩ from the treble wiper into the 470 kΩ master.
            let stack = fender_stack(100e-12, 0.047e-6, 0.047e-6, 220e3, 470e3, 22e3, 100e3, HIWATT_FOLLOWER_OHMS, s.treble, s.middle, audio_taper(s.bass))
                .resistor(3, 8, 220e3)
                .pot(8, 9, GROUND, 470e3, audio_taper(s.master))
                .output_at(9, 9);
            // Driver to the second follower: 0.022 µF ∥ 1.8 MΩ over the 1 MΩ grid resistor.
            let into_inverter = Network::new(2, driver.output_ohms, 2).resistor(1, 2, 1.8e6).capacitor(1, 2, 0.022e-6).resistor(2, GROUND, 1e6);
            let stages = fill([
                tube_stage(first, into_second, rate),
                tube_stage(second, into_follower, rate),
                buffer(stack, rate),
                tube_stage(driver, into_inverter, rate),
            ]);
            // ECC81 long-tail pair, 82k/91k loads; 10 kΩ feedback from the 16 Ω tap into the 2.2 kΩ tail
            // leg, 100 W; EL34 at −38 V (factory Issue-3 sheet); silicon bridge rectifier.
            let power = PowerSpec {
                inverter_gain: long_tail_gain(ECC81_MU, ECC81_PLATE_OHMS, 0.5 * (82e3 + 91e3)),
                bias_volts: 38.0,
                tube_rectifier: false,
                feedback_volts: feedback_volts(10e3, 2.2e3, 100.0, 16.0),
            };
            (stages, none, none, power)
        }
    }
}

/// Marshall values on the Fender topology: 33 kΩ slope, 500 pF treble, 22 nF bass and mid caps.
fn marshall_stack(s: &AmpSettings) -> Network {
    fender_stack(500e-12, 22e-9, 22e-9, 250e3, 1e6, 25e3, 33e3, CATHODE_FOLLOWER_OHMS, s.treble, s.middle, audio_taper(s.bass))
}

/// Top Boost unit (OS/010, reconstructed from the drawing's parts; connection order unverified): 50 pF into
/// the 1 MΩ log treble pot, two 22 nF caps in series with a 100 kΩ shunt at their junction, the 1 MΩ log bass
/// pot as a variable resistor to ground through 10 kΩ, the treble wiper as output.
/// Nodes: 1 input, 2 treble top, 3 wiper, 4 treble bottom / bass path, 5 cap junction, 6 bass pot to 10 kΩ.
fn top_boost_stack(s: &AmpSettings) -> Network {
    Network::new(6, CATHODE_FOLLOWER_OHMS, 3)
        .capacitor(1, 2, 50e-12)
        .pot(2, 3, 4, 1e6, audio_taper(s.treble))
        .capacitor(1, 5, 22e-9)
        .resistor(5, GROUND, 100e3)
        .capacitor(5, 4, 22e-9)
        .variable(4, 6, 1e6, audio_taper(s.bass))
        .resistor(6, GROUND, 10e3)
}

/// A cut control: the pot in series with a cap, shunting the inverter's output (about 38 kΩ, a 100 kΩ plate
/// load ∥ rₐ). Cut 1 = the pot at its smallest = most treble shunted.
fn cut(amount: f64, pot: f64, farads: f64) -> Network {
    let source = 100e3 * PLATE_OHMS / (100e3 + PLATE_OHMS);
    Network::new(2, source, 2).resistor(1, 2, (1.0 - amount).max(0.0) * pot + 1.0).capacitor(2, GROUND, farads)
        .output_at(1, 2)
}

/// Small-signal gain (dB) at `hz` of the whole amp, for tests and the level check.
#[cfg(test)]
pub fn small_signal_db(settings: &AmpSettings, hz: f64, rate: f64) -> f64 {
    let mut amp = Amp::new(rate);
    amp.configure(settings, rate);
    let amplitude = 1e-4;
    let samples = (0.3 * rate) as usize;
    let mut peak: f64 = 0.0;
    for n in 0..samples {
        let y = amp.process(amplitude * (TAU * hz * n as f64 / rate).sin());
        if n > samples / 2 {
            peak = peak.max(y.abs());
        }
    }
    20.0 * (peak / amplitude).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 96_000.0;
    const MODELS: [AmpModel; 7] = [AmpModel::Honey, AmpModel::Blackline, AmpModel::GoldPanel, AmpModel::EightyLead, AmpModel::Chime30, AmpModel::Chime15, AmpModel::Studio100];

    #[test]
    fn triode_operating_point_matches_the_textbook_stage() {
        // 100 kΩ / 1.5 kΩ at ~290 V: about 1.4 V on the cathode (Blencowe's standard stage ≈ 1.5 V).
        let current = operating_current(TWELVE_AX7, 100e3, 1.5e3);
        assert!((1.0..1.9).contains(&(current * 1.5e3)), "Vk {:.2}", current * 1.5e3);
        let tube = triode(100e3, 1.5e3, 25e-6, RATE);
        // Fully bypassed mid-band gain µRl/(Rl+ra) = 61.5 (35.8 dB).
        assert!((tube.gain.magnitude_db(1_000.0, RATE) - 35.8).abs() < 0.3);
        // Unbypassed µRl/(Rl + ra + (µ+1)Rk) = 31.8 (30.0 dB) at the lowest frequencies.
        assert!((tube.gain.magnitude_db(0.5, RATE) - 30.0).abs() < 0.5, "bypass shelf");
    }

    #[test]
    fn tweed_first_stage_matches_ampbooks() {
        // Ampbooks 5F6-A: 31 dB unloaded, 20 kΩ output impedance.
        let tube = triode_of(TWELVE_AY7, 100e3, 820.0, 250e-6, RATE);
        assert!((tube.gain.magnitude_db(1_000.0, RATE) - 31.0).abs() < 0.3, "{:.1}", tube.gain.magnitude_db(1_000.0, RATE));
        assert!((tube.output_ohms - 20e3).abs() < 100.0);
    }

    #[test]
    fn every_amp_passes_signal_and_limits_a_loud_one() {
        for model in MODELS {
            let settings = AmpSettings { model, ..AmpSettings::default() };
            let gain = small_signal_db(&settings, 1_000.0, RATE);
            assert!(gain > -30.0 && gain < 60.0, "{model:?}: {gain:.1} dB");
            let mut amp = Amp::new(RATE);
            amp.configure(&AmpSettings { volume: 1.0, ..settings }, RATE);
            let peak = (0..40_000).map(|n| amp.process(2.0 * (TAU * 110.0 * n as f64 / RATE).sin()).abs()).fold(0.0, f64::max);
            assert!(peak.is_finite() && peak <= 1.0, "{model:?}: {peak}");
        }
    }

    #[test]
    fn treble_and_bass_knobs_move_their_bands() {
        for model in [AmpModel::Honey, AmpModel::Blackline, AmpModel::GoldPanel, AmpModel::EightyLead, AmpModel::Chime30, AmpModel::Studio100] {
            let at = |treble, bass, hz| small_signal_db(&AmpSettings { model, treble, bass, volume: 0.3, ..AmpSettings::default() }, hz, RATE);
            assert!(at(1.0, 0.5, 4_000.0) > at(0.0, 0.5, 4_000.0) + 3.0, "{model:?} treble");
            assert!(at(0.5, 1.0, 80.0) > at(0.5, 0.0, 80.0) + 3.0, "{model:?} bass");
        }
    }
}

#[cfg(test)]
pub mod measure {
    use super::*;

    /// Level of `hz` in `signal` (Goertzel over whole cycles), as amplitude.
    pub fn tone_amplitude(signal: &[f64], hz: f64, rate: f64) -> f64 {
        let cycles = (signal.len() as f64 * hz / rate).floor();
        let length = (cycles * rate / hz) as usize;
        let (mut re, mut im) = (0.0, 0.0);
        for (n, &x) in signal[..length].iter().enumerate() {
            let phase = TAU * hz * n as f64 / rate;
            re += x * phase.cos();
            im += x * phase.sin();
        }
        2.0 * (re * re + im * im).sqrt() / length as f64
    }

    /// Total harmonic distortion (harmonics 2–10 over the fundamental), percent, of an amp at `volume`
    /// played with a 110 Hz sine at `dbfs`; and the output's fundamental level, dBFS.
    pub fn thd(settings: &AmpSettings, dbfs: f64) -> (f64, f64) {
        let rate = 96_000.0;
        let mut amp = Amp::new(rate);
        amp.configure(settings, rate);
        let amplitude = 10f64.powf(dbfs / 20.0);
        let output: Vec<f64> = (0..(1.0 * rate) as usize).map(|n| amp.process(amplitude * (TAU * 110.0 * n as f64 / rate).sin())).collect();
        let tail = &output[output.len() / 2..];
        let fundamental = tone_amplitude(tail, 110.0, rate);
        let harmonics: f64 = (2..=10).map(|k| tone_amplitude(tail, 110.0 * k as f64, rate).powi(2)).sum();
        (100.0 * harmonics.sqrt() / fundamental, 20.0 * fundamental.log10())
    }

    #[test]
    #[ignore = "prints the measurement table for RESEARCH.md"]
    fn print_amp_measurements() {
        for model in [AmpModel::Honey, AmpModel::Blackline, AmpModel::GoldPanel, AmpModel::EightyLead, AmpModel::Chime30, AmpModel::Chime15, AmpModel::Studio100] {
            for volume in [0.2, 0.5, 0.8, 1.0] {
                let settings = AmpSettings { model, volume, master: 0.5, ..AmpSettings::default() };
                let gain = small_signal_db(&settings, 1_000.0, 96_000.0);
                let (distortion, level) = thd(&settings, -12.0);
                println!("{model:?} volume {volume}: small-signal {gain:+.1} dB, −12 dBFS 110 Hz → THD {distortion:.1} %, out {level:+.1} dBFS");
            }
        }
    }
}

