//! Zero-latency (minimum-phase) EQ: each band's cascade runs on its own part of the stereo signal,
//! in band order. Dynamic bands follow their band-passed level and move their gain by up to the range.

use crate::filters::{BandDesign, BandFilter, MAX_SECTIONS, Placement, Coefficients, BiquadState};
use polish_dsp::compressor::{CompressorSettings, GainReductionFollower, level_db};

pub const BAND_COUNT: usize = 12;
/// The engine also runs the graphic EQ, which needs a bell per third-octave band.
pub const ENGINE_BANDS: usize = crate::graphic::BAND_COUNT;
const STEREO: usize = 2;
/// Dynamic bands are redesigned this often; fast enough to follow the 5 ms attack.
const DYNAMIC_UPDATE_INTERVAL: u32 = 16;
/// Detector settings from Polish Mastering's dynamic EQ (RESEARCH.md "Dynamic bands").
const DYNAMIC_RATIO: f32 = 4.0;
const DYNAMIC_ATTACK_MS: f32 = 5.0;
const DYNAMIC_RELEASE_MS: f32 = 100.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dynamics {
    pub threshold_db: f32,
    /// Most the gain moves when loud: negative cuts, positive boosts.
    pub range_db: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandSettings {
    pub design: BandDesign,
    pub dynamics: Option<Dynamics>,
}

#[derive(Default)]
struct DynamicState {
    detector: Option<(f32, f32, Coefficients)>,
    detector_state: BiquadState,
    follower: GainReductionFollower,
}

struct Band {
    settings: Option<BandSettings>,
    filter: BandFilter,
    state: [[BiquadState; MAX_SECTIONS]; STEREO],
    dynamic: DynamicState,
    /// Current dynamic gain change in dB, for the GUI.
    dynamic_gain_db: f32,
}

impl Default for Band {
    fn default() -> Self {
        Self {
            settings: None,
            filter: BandFilter::IDENTITY,
            state: [[BiquadState::default(); MAX_SECTIONS]; STEREO],
            dynamic: DynamicState::default(),
            dynamic_gain_db: 0.0,
        }
    }
}

impl Band {
    fn is_active(&self) -> bool {
        self.settings.is_some_and(|settings| !settings.design.is_neutral() || settings.dynamics.is_some())
    }

    fn run(&mut self, channel: usize, input: f64) -> f64 {
        let mut sample = input;
        for (section, state) in self.filter.sections().iter().zip(&mut self.state[channel]) {
            sample = state.process(sample, section);
        }
        sample
    }

    /// Feeds the detector one sample of what this band sees; returns the dynamic gain change in dB.
    fn detect(&mut self, input: f64, dynamics: &Dynamics, design: &BandDesign, sample_rate: f32) -> f32 {
        let detector = match self.dynamic.detector {
            Some((frequency, q, section)) if frequency == design.frequency_hz && q == design.q => section,
            _ => {
                let section = Coefficients::band_pass(design.frequency_hz as f64, design.q as f64, sample_rate as f64);
                self.dynamic.detector = Some((design.frequency_hz, design.q, section));
                section
            }
        };
        let detected = self.dynamic.detector_state.process(input, &detector);
        let settings = CompressorSettings {
            threshold_db: dynamics.threshold_db,
            ratio: DYNAMIC_RATIO,
            attack_ms: DYNAMIC_ATTACK_MS,
            release_ms: DYNAMIC_RELEASE_MS,
            makeup_db: 0.0,
        };
        let amount = self.dynamic.follower.next(level_db(detected), &settings, sample_rate);
        amount.min(dynamics.range_db.abs()) * dynamics.range_db.signum()
    }
}

pub struct ZeroLatencyEq {
    sample_rate: f32,
    bands: [Band; ENGINE_BANDS],
    samples_until_dynamic_update: u32,
}

impl ZeroLatencyEq {
    pub fn new(sample_rate: f32) -> Self {
        Self { sample_rate, bands: Default::default(), samples_until_dynamic_update: 0 }
    }

    /// Redesigns a band only when its settings changed.
    pub fn set_band(&mut self, index: usize, settings: BandSettings) {
        let band = &mut self.bands[index];
        if band.settings == Some(settings) {
            return;
        }
        let was_active = band.is_active();
        band.settings = Some(settings);
        band.filter = BandFilter::design(&settings.design, self.sample_rate);
        if settings.dynamics.is_none() {
            band.dynamic_gain_db = 0.0;
        }
        if band.is_active() && !was_active {
            // No click from state left over from before the band was off.
            band.state = [[BiquadState::default(); MAX_SECTIONS]; STEREO];
        }
    }

    pub fn dynamic_gains_db(&self) -> [f32; BAND_COUNT] {
        std::array::from_fn(|index| self.bands[index].dynamic_gain_db)
    }

    pub fn process(&mut self, frame: [f32; STEREO]) -> [f32; STEREO] {
        let redesign = self.samples_until_dynamic_update == 0;
        if redesign {
            self.samples_until_dynamic_update = DYNAMIC_UPDATE_INTERVAL;
        }
        self.samples_until_dynamic_update -= 1;

        let [mut left, mut right] = frame.map(f64::from);
        for band in &mut self.bands {
            if !band.is_active() {
                continue;
            }
            let settings = band.settings.expect("active bands have settings");
            let design = settings.design;
            if let Some(dynamics) = settings.dynamics {
                let seen = match design.placement {
                    Placement::Stereo | Placement::Mid => 0.5 * (left + right),
                    Placement::Left => left,
                    Placement::Right => right,
                    Placement::Side => 0.5 * (left - right),
                };
                band.dynamic_gain_db = band.detect(seen, &dynamics, &design, self.sample_rate);
                if redesign {
                    let moved = BandDesign { gain_db: design.gain_db + band.dynamic_gain_db, ..design };
                    band.filter = BandFilter::design(&moved, self.sample_rate);
                }
            }
            match design.placement {
                Placement::Stereo => {
                    left = band.run(0, left);
                    right = band.run(1, right);
                }
                Placement::Left => left = band.run(0, left),
                Placement::Right => right = band.run(1, right),
                Placement::Mid | Placement::Side => {
                    let (mut mid, mut side) = (0.5 * (left + right), 0.5 * (left - right));
                    if design.placement == Placement::Mid {
                        mid = band.run(0, mid);
                    } else {
                        side = band.run(0, side);
                    }
                    (left, right) = (mid + side, mid - side);
                }
            }
        }
        [left as f32, right as f32]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::BandType;
    use crate::filters::tests::{RATE, band};

    fn settings(design: BandDesign) -> BandSettings {
        BandSettings { design, dynamics: None }
    }

    /// Per-channel RMS gain (dB) for a sine fed as `input(sine)` → [left, right].
    fn gains_db(eq: &mut ZeroLatencyEq, frequency_hz: f64, input: impl Fn(f32) -> [f32; 2]) -> [f32; 2] {
        let (settle, measure) = (RATE as usize, RATE as usize);
        let mut power_in = [0.0f64; 2];
        let mut power_out = [0.0f64; 2];
        for n in 0..settle + measure {
            let sine = (std::f64::consts::TAU * frequency_hz * n as f64 / RATE as f64).sin() as f32;
            let frame = input(sine);
            let output = eq.process(frame);
            if n >= settle {
                for channel in 0..2 {
                    power_in[channel] += (frame[channel] as f64).powi(2);
                    power_out[channel] += (output[channel] as f64).powi(2);
                }
            }
        }
        std::array::from_fn(|channel| (10.0 * (power_out[channel] / power_in[channel]).log10()) as f32)
    }

    fn eq_with(placement: Placement) -> ZeroLatencyEq {
        let mut eq = ZeroLatencyEq::new(RATE);
        let design = BandDesign { placement, ..band(BandType::Bell, 1_000.0, -6.0, 1.0) };
        eq.set_band(0, settings(design));
        eq
    }

    #[test]
    fn left_and_right_bands_touch_only_their_channel() {
        let both = |sine: f32| [sine, sine];
        let [left, right] = gains_db(&mut eq_with(Placement::Left), 1_000.0, both);
        assert!((left + 6.0).abs() < 0.1 && right.abs() < 0.01, "{left} {right}");
        let [left, right] = gains_db(&mut eq_with(Placement::Right), 1_000.0, both);
        assert!(left.abs() < 0.01 && (right + 6.0).abs() < 0.1, "{left} {right}");
    }

    #[test]
    fn mid_band_leaves_side_alone_and_side_band_leaves_mid_alone() {
        let mono = |sine: f32| [sine, sine];
        let side_only = |sine: f32| [sine, -sine];
        let [mid_gain, _] = gains_db(&mut eq_with(Placement::Mid), 1_000.0, mono);
        assert!((mid_gain + 6.0).abs() < 0.1, "{mid_gain}");
        let [untouched, _] = gains_db(&mut eq_with(Placement::Mid), 1_000.0, side_only);
        assert!(untouched.abs() < 0.01, "{untouched}");
        let [side_gain, _] = gains_db(&mut eq_with(Placement::Side), 1_000.0, side_only);
        assert!((side_gain + 6.0).abs() < 0.1, "{side_gain}");
        let [untouched, _] = gains_db(&mut eq_with(Placement::Side), 1_000.0, mono);
        assert!(untouched.abs() < 0.01, "{untouched}");
    }

    #[test]
    fn dynamic_band_cuts_loud_and_leaves_quiet() {
        let dynamic = |eq: &mut ZeroLatencyEq| {
            let design = band(BandType::Bell, 2_000.0, 0.0, 1.5);
            eq.set_band(0, BandSettings { design, dynamics: Some(Dynamics { threshold_db: -30.0, range_db: -6.0 }) });
        };
        let mut loud = ZeroLatencyEq::new(RATE);
        dynamic(&mut loud);
        let [gain, _] = gains_db(&mut loud, 2_000.0, |sine| [sine, sine]);
        assert!((gain + 6.0).abs() < 0.3, "loud {gain}");
        let mut quiet = ZeroLatencyEq::new(RATE);
        dynamic(&mut quiet);
        let [gain, _] = gains_db(&mut quiet, 2_000.0, |sine| [0.005 * sine, 0.005 * sine]);
        assert!(gain.abs() < 0.05, "quiet {gain}");
    }
}
