//! The mono pedals: overdrive and drive (Polish Distortion's circuits), wah, auto-wah, compressor and the
//! 7-band graphic EQ. Numbers and sources: RESEARCH.md "Pedals". Signal level: 1.0 = 1 V.

use nice_plug::prelude::Enum;
use polish_dsp::biquad::Coefficients;
use polish_dsp::circuits::{Circuit, Model};
use polish_dsp::filters::Filter;
use polish_dsp::units::{db_to_gain, gain_to_db, one_pole};

/// Graphic EQ: the GE-7's centres and range (Boss specification); the top band is a shelf.
pub const EQ_BANDS_HZ: [f64; 7] = [100.0, 200.0, 400.0, 800.0, 1_600.0, 3_200.0, 6_400.0];
pub const EQ_RANGE_DB: f64 = 15.0;
/// One-octave bands: Q = 1 / (2 sinh(ln 2 / 2)) (no Q in the specification; derived).
const EQ_Q: f64 = 1.414;
const SHELF_Q: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// Wah: Holters & Zölzer's Cry Baby (DAFx-11) peaks from ≈ 440 Hz (+25 dB) to ≈ 2.2 kHz (+19 dB).
pub const WAH_LOW_HZ: f64 = 440.0;
pub const WAH_HIGH_HZ: f64 = 2_200.0;
const WAH_LOW_PEAK_DB: f64 = 25.0;
const WAH_HIGH_PEAK_DB: f64 = 19.0;
/// Q of the 500 mH inductor with the 10 nF cap across the 33 kΩ R7: R·√(C/L) (derived from Table 1).
const WAH_Q: f64 = 4.7;
/// The pedal's peak gain is for small signals; at a 0 dB level its gain falls about 13 dB (Holters &
/// Zölzer fig. 5). The wah's output is turned down by that much so a full-strength chord doesn't jump.
const WAH_LARGE_SIGNAL_DB: f64 = -13.0;

/// Auto-wah envelope: attack and release (best available: a Beigel-type unit's 5 ms–2.5 s attack and
/// 10 ms–5 s decay ranges, and the generic 5–20 ms / 100–500 ms description; no original-unit numbers).
const AUTO_WAH_ATTACK_MS: f64 = 10.0;
/// Guitar peaks at about 0.25 V; the sensitivity knob is the envelope's gain into the sweep, dB.
const AUTO_WAH_REFERENCE_VOLTS: f64 = 0.25;

/// Compressor (OTA style): attack from Dunlop's CSP-202 data sheet (5 ms; recovery 50 ms–1 s). Ratio is
/// not published for any OTA pedal; 4:1 sits in the 3–10:1 recalled for feedback compressors.
const COMPRESSOR_ATTACK_MS: f64 = 5.0;
const COMPRESSOR_RATIO: f64 = 4.0;
/// The level the sustain knob is measured from: a typical guitar peak, 0.25 V (−12 dBV).
const COMPRESSOR_REFERENCE_DBV: f64 = -12.0;
/// Sustain 1 puts the threshold this far under the reference.
const COMPRESSOR_SUSTAIN_RANGE_DB: f64 = 30.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqSettings {
    pub enabled: bool,
    pub bands_db: [f64; 7],
    pub level_db: f64,
}

impl Default for EqSettings {
    fn default() -> Self {
        Self { enabled: false, bands_db: [0.0; 7], level_db: 0.0 }
    }
}

pub struct GraphicEq {
    bands: [Filter; 7],
    current: Option<EqSettings>,
}

impl Default for GraphicEq {
    fn default() -> Self {
        Self { bands: [Filter::IDENTITY; 7], current: None }
    }
}

impl GraphicEq {

    pub fn configure(&mut self, s: &EqSettings, rate: f64) {
        if self.current == Some(*s) {
            return;
        }
        self.current = Some(*s);
        for (index, band) in self.bands.iter_mut().enumerate() {
            let (hz, db) = (EQ_BANDS_HZ[index], s.bands_db[index].clamp(-EQ_RANGE_DB, EQ_RANGE_DB));
            band.retune(if index == 6 { Filter::from(Coefficients::high_shelf(hz, SHELF_Q, db, rate)) } else { Filter::bell(hz, EQ_Q, db, rate) });
        }
    }

    pub fn process(&mut self, x: f64) -> f64 {
        let gain = self.current.map_or(1.0, |s| db_to_gain(s.level_db));
        gain * self.bands.iter_mut().fold(x, |signal, band| band.process(signal))
    }
}

/// Resonant band-pass swept from 440 Hz to 2.2 kHz, with the measured peak gains.
pub struct WahFilter {
    filter: Filter,
    rate: f64,
    position: f64,
    gain: f64,
}

impl WahFilter {
    pub fn new(rate: f64) -> Self {
        let mut wah = Self { filter: Filter::IDENTITY, rate, position: -1.0, gain: 1.0 };
        wah.tune(0.5);
        wah
    }

    /// Sweep position 0 (heel, 440 Hz) … 1 (toe, 2.2 kHz), log-spaced.
    pub fn tune(&mut self, position: f64) {
        let position = position.clamp(0.0, 1.0);
        if (position - self.position).abs() < 1e-4 {
            return;
        }
        self.position = position;
        let hz = WAH_LOW_HZ * (WAH_HIGH_HZ / WAH_LOW_HZ).powf(position);
        self.filter.retune(Filter::from(Coefficients::band_pass(hz, WAH_Q, self.rate)));
        // Peak gain falls from 25 to 19 dB across the sweep (linear in log frequency).
        self.gain = db_to_gain(WAH_LOW_PEAK_DB + (WAH_HIGH_PEAK_DB - WAH_LOW_PEAK_DB) * position + WAH_LARGE_SIGNAL_DB);
    }

    pub fn process(&mut self, x: f64) -> f64 {
        self.gain * self.filter.process(x)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WahSettings {
    pub enabled: bool,
    /// 0 heel … 1 toe.
    pub position: f64,
}

impl Default for WahSettings {
    fn default() -> Self {
        Self { enabled: false, position: 0.5 }
    }
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sweep {
    /// Playing harder opens the filter.
    Up,
    /// Playing harder closes it.
    Down,
    /// A steady LFO instead of the envelope.
    #[name = "LFO"]
    Lfo,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoWahSettings {
    pub enabled: bool,
    pub sweep: Sweep,
    /// Envelope gain into the sweep, dB.
    pub sensitivity_db: f64,
    pub release_ms: f64,
    pub rate_hz: f64,
}

impl Default for AutoWahSettings {
    /// Sensitivity: a 0.25 V peak sweeps the whole range. Release: the middle of the generic 100–500 ms.
    fn default() -> Self {
        Self { enabled: false, sweep: Sweep::Up, sensitivity_db: 0.0, release_ms: 300.0, rate_hz: 1.0 }
    }
}

pub struct AutoWah {
    filter: WahFilter,
    envelope: f64,
    phase: f64,
    rate: f64,
    attack: f64,
}

impl AutoWah {
    pub fn new(rate: f64) -> Self {
        Self { filter: WahFilter::new(rate), envelope: 0.0, phase: 0.0, rate, attack: one_pole(AUTO_WAH_ATTACK_MS, rate) }
    }

    pub fn process(&mut self, x: f64, s: &AutoWahSettings) -> f64 {
        let level = x.abs();
        let coefficient = if level > self.envelope { self.attack } else { one_pole(s.release_ms, self.rate) };
        self.envelope = level + (self.envelope - level) * coefficient;
        let opened = (self.envelope / AUTO_WAH_REFERENCE_VOLTS * db_to_gain(s.sensitivity_db)).min(1.0);
        let position = match s.sweep {
            Sweep::Up => opened,
            Sweep::Down => 1.0 - opened,
            Sweep::Lfo => {
                self.phase = (self.phase + s.rate_hz / self.rate).fract();
                0.5 - 0.5 * (std::f64::consts::TAU * self.phase).cos()
            }
        };
        self.filter.tune(position);
        self.filter.process(x)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompressorSettings {
    pub enabled: bool,
    /// 0–1: how far under a typical peak the threshold sits.
    pub sustain: f64,
    pub release_ms: f64,
    pub level_db: f64,
}

impl Default for CompressorSettings {
    /// Release: the geometric middle of the CSP-202's 50 ms–1 s recovery.
    fn default() -> Self {
        Self { enabled: false, sustain: 0.5, release_ms: 224.0, level_db: 0.0 }
    }
}

impl CompressorSettings {
    fn threshold_dbv(&self) -> f64 {
        COMPRESSOR_REFERENCE_DBV - COMPRESSOR_SUSTAIN_RANGE_DB * self.sustain.clamp(0.0, 1.0)
    }

    /// Gain reduction a steady level gets, dB (positive).
    fn reduction_db(&self, level_dbv: f64) -> f64 {
        (level_dbv - self.threshold_dbv()).max(0.0) * (1.0 - 1.0 / COMPRESSOR_RATIO)
    }

    /// Makeup: what the reference peak loses, so a typical note comes out at the level it went in.
    fn makeup_db(&self) -> f64 {
        self.reduction_db(COMPRESSOR_REFERENCE_DBV)
    }
}

pub struct Compressor {
    envelope: f64,
    rate: f64,
    attack: f64,
}

impl Compressor {
    pub fn new(rate: f64) -> Self {
        Self { envelope: 0.0, rate, attack: one_pole(COMPRESSOR_ATTACK_MS, rate) }
    }

    pub fn process(&mut self, x: f64, s: &CompressorSettings) -> f64 {
        let level = x.abs();
        let coefficient = if level > self.envelope { self.attack } else { one_pole(s.release_ms, self.rate) };
        self.envelope = level + (self.envelope - level) * coefficient;
        let reduction = s.reduction_db(gain_to_db(self.envelope.max(1e-9)));
        x * db_to_gain(s.makeup_db() - reduction + s.level_db)
    }
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveModel {
    /// DS-1-style distortion.
    Chief,
    /// RAT-style distortion.
    Mice,
    #[name = "Yellow Drive"]
    YellowDrive,
    /// Big Muff-style fuzz.
    #[name = "Big Quilt"]
    BigQuilt,
}

impl From<DriveModel> for Model {
    fn from(model: DriveModel) -> Self {
        match model {
            DriveModel::Chief => Model::Chief,
            DriveModel::Mice => Model::Mice,
            DriveModel::YellowDrive => Model::YellowDrive,
            DriveModel::BigQuilt => Model::BigQuilt,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DriveSettings {
    pub enabled: bool,
    pub drive: f64,
    pub tone: f64,
    pub level_db: f64,
}

impl Default for DriveSettings {
    /// Polish Distortion's defaults: drive and tone at noon.
    fn default() -> Self {
        Self { enabled: false, drive: 0.5, tone: 0.5, level_db: 0.0 }
    }
}

/// One of Polish Distortion's circuits with a level knob; runs at the oversampled rate.
pub struct Pedal {
    circuit: Circuit,
    model: Model,
    current: Option<(DriveSettings, f64)>,
    level: f64,
}

impl Pedal {
    pub fn new(model: Model) -> Self {
        Self { circuit: Circuit::new(model), model, current: None, level: 1.0 }
    }

    pub fn configure(&mut self, model: Model, s: &DriveSettings, rate: f64) {
        if model != self.model {
            self.circuit = Circuit::new(model);
            self.model = model;
            self.current = None;
        }
        if self.current == Some((*s, rate)) {
            return;
        }
        self.current = Some((*s, rate));
        self.circuit.configure(s.drive, s.tone, rate);
        self.level = db_to_gain(s.level_db);
    }

    pub fn process(&mut self, x: f64) -> f64 {
        self.level * self.circuit.process(x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    const RATE: f64 = 48_000.0;

    fn peak_after<F: FnMut(f64) -> f64>(mut process: F, hz: f64, amplitude: f64) -> f64 {
        let samples = (0.4 * RATE) as usize;
        (0..samples).map(|n| process(amplitude * (TAU * hz * n as f64 / RATE).sin())).skip(samples / 2).fold(0.0, |peak, y| peak.max(y.abs()))
    }

    #[test]
    fn eq_bands_land_on_the_ge7_centres() {
        let mut eq = GraphicEq::default();
        let mut bands = [0.0; 7];
        bands[2] = 15.0;
        eq.configure(&EqSettings { enabled: true, bands_db: bands, level_db: 0.0 }, RATE);
        let gain = 20.0 * peak_after(|x| eq.process(x), 400.0, 0.01).log10() + 40.0;
        assert!((gain - 15.0).abs() < 0.3, "{gain:.2}");
        let neighbour = 20.0 * peak_after(|x| eq.process(x), 1_600.0, 0.01).log10() + 40.0;
        assert!(neighbour < 3.0, "{neighbour:.2}");
    }

    #[test]
    fn wah_peak_moves_from_heel_to_toe() {
        for (position, hz) in [(0.0, WAH_LOW_HZ), (1.0, WAH_HIGH_HZ)] {
            let mut wah = WahFilter::new(RATE);
            wah.tune(position);
            let at_peak = peak_after(|x| wah.process(x), hz, 0.01);
            let mut wah = WahFilter::new(RATE);
            wah.tune(position);
            let octave_away = peak_after(|x| wah.process(x), if position == 0.0 { hz * 2.0 } else { hz / 2.0 }, 0.01);
            assert!(at_peak > 3.0 * octave_away, "{position}: {at_peak} vs {octave_away}");
        }
    }

    #[test]
    fn compressor_keeps_a_typical_note_level_and_squeezes_a_loud_one() {
        let settings = CompressorSettings { enabled: true, ..Default::default() };
        let mut compressor = Compressor::new(RATE);
        let typical = peak_after(|x| compressor.process(x, &settings), 440.0, 0.25);
        assert!((gain_to_db(typical / 0.25)).abs() < 1.0, "{:.2}", gain_to_db(typical / 0.25));
        let mut compressor = Compressor::new(RATE);
        let loud = peak_after(|x| compressor.process(x, &settings), 440.0, 1.0);
        // 12 dB louder in, 3 dB louder out at 4:1.
        assert!((gain_to_db(loud / typical) - 3.0).abs() < 1.0, "{:.2}", gain_to_db(loud / typical));
    }
}
