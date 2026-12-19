//! Tone: high-pass + three-band EQ, and saturation (2× oversampled). Numbers: RESEARCH.md "Modules".

use super::{EqSettings, SaturationSettings, SaturationStyle};
use polish_dsp::filters::{Cascade, Delay, Filter};
use polish_dsp::lofi::{Crush, Telephone};
use polish_dsp::oversampling::{FACTOR, LATENCY_SAMPLES, Oversampler};

/// 4th-order Butterworth as two biquads.
const BUTTERWORTH_4_Q: [f64; 2] = [0.541_196_1, 1.306_563];
const BELL_Q: f64 = 1.0;
/// The oversampler's state depends only on its last 2 × 48 inputs (up history, then down history), so after
/// this many samples it is exactly as if it had never stopped.
const OVERSAMPLER_WARM_UP: usize = 2 * (LATENCY_SAMPLES + 1);

pub struct Equalizer {
    rate: f64,
    settings: Option<EqSettings>,
    high_pass: [Cascade<2>; 2],
    body: [Filter; 2],
    presence: [Filter; 2],
    air: [Filter; 2],
}

impl Equalizer {
    pub fn new(rate: f64) -> Self {
        Self {
            rate,
            settings: None,
            high_pass: Default::default(),
            body: Default::default(),
            presence: Default::default(),
            air: Default::default(),
        }
    }

    pub fn configure(&mut self, s: &EqSettings) {
        if self.settings == Some(*s) {
            return;
        }
        self.settings = Some(*s);
        let rate = self.rate;
        let high_pass = Cascade { stages: BUTTERWORTH_4_Q.map(|q| Filter::high_pass(s.high_pass_hz, q, rate)) };
        for channel in 0..2 {
            self.high_pass[channel].retune(high_pass);
            self.body[channel].retune(Filter::bell(s.body_hz, BELL_Q, s.body_db, rate));
            self.presence[channel].retune(Filter::bell(s.presence_hz, BELL_Q, s.presence_db, rate));
            self.air[channel].retune(Filter::high_shelf(s.air_hz, s.air_db, rate));
        }
    }

    /// `air_share` 0…1 scales the air shelf's effect (dynamic air); 1 is the drawn curve.
    pub fn process(&mut self, frame: [f64; 2], air_share: f64) -> [f64; 2] {
        std::array::from_fn(|c| {
            let x = self.high_pass[c].process(frame[c]);
            let shaped = self.presence[c].process(self.body[c].process(x));
            let aired = self.air[c].process(shaped);
            shaped + air_share * (aired - shaped)
        })
    }

    /// The drawn curve at `hz`, dB.
    pub fn magnitude_db(s: &EqSettings, hz: f64, rate: f64) -> f64 {
        let high_pass: f64 = BUTTERWORTH_4_Q.iter().map(|&q| Filter::high_pass(s.high_pass_hz, q, rate).magnitude_db(hz, rate)).sum();
        high_pass
            + Filter::bell(s.body_hz, BELL_Q, s.body_db, rate).magnitude_db(hz, rate)
            + Filter::bell(s.presence_hz, BELL_Q, s.presence_db, rate).magnitude_db(hz, rate)
            + Filter::high_shelf(s.air_hz, s.air_db, rate).magnitude_db(hz, rate)
    }
}

/// The air shelf is gone at this much de-essing (the de-esser's range default).
const AIR_GONE_AT_DEESS_DB: f64 = 6.0;

/// Share of the air shelf left while the de-esser reduces by `deess_reduction_db` (dynamic air):
/// an "s" gets no extra brightness on top of what the de-esser takes away.
pub fn air_share(deess_reduction_db: f64) -> f64 {
    (1.0 - deess_reduction_db / AIR_GONE_AT_DEESS_DB).clamp(0.0, 1.0)
}

/// Drive 0…1 → −18…+6 dB into the curve. Measured on the multitone (−14 dBFS RMS): −18 dB gives
/// 0.1 % (tube) / 0.04 % (tape), −6 dB 1.7 / 0.6 %, +6 dB 19 / 8 % (`print_saturation`).
const MIN_DRIVE_DB: f64 = -18.0;
const DRIVE_SPAN_DB: f64 = 24.0;
/// Offset that makes the tube curve asymmetric (even harmonics).
const TUBE_BIAS: f64 = 0.25;
/// Removes the DC the asymmetric curve leaves.
const DC_BLOCK_HZ: f64 = 10.0;

fn drive_gain(drive: f64) -> f64 {
    10f64.powf((MIN_DRIVE_DB + drive.clamp(0.0, 1.0) * DRIVE_SPAN_DB) / 20.0)
}

/// The curve, scaled so quiet signals pass at unity (level stays put as drive rises).
fn shape(x: f64, style: SaturationStyle, gain: f64) -> f64 {
    match style {
        SaturationStyle::Tube => {
            let offset = (gain * TUBE_BIAS).tanh();
            let slope = gain * (1.0 - offset * offset);
            ((gain * (x + TUBE_BIAS)).tanh() - offset) / slope
        }
        // The lo-fi styles have their own processors; this curve only serves Tube and Tape.
        _ => (gain * x).tanh() / gain,
    }
}

/// Lo-fi modes' Tone knob, left in the middle (flat).
const LOFI_TONE: f64 = 0.5;

/// The two lo-fi voices of one channel, set up for one sample rate.
#[derive(Clone, Copy, Default)]
struct LoFi {
    telephone: Telephone,
    crush: Crush,
    drive: f64,
}

impl LoFi {
    fn configure(&mut self, drive: f64, rate: f64) {
        if drive != self.drive || self.drive.is_nan() {
            self.drive = drive;
            self.telephone.configure(drive, LOFI_TONE, rate);
            self.crush.configure(drive, LOFI_TONE, rate);
        }
    }
}

/// Keeps the oversampler's latency while mixing whether it is on or off, so the latency stays fixed.
/// While off it runs a plain delay of the same length (the round trip is a pure delay in the passband)
/// and leaves the oversampler idle. Switching on refills the oversampler (unshaped, output from the delay)
/// for a warm-up first, then behaves exactly as if it had always been running: the switch comes 2 ms
/// later at 48 kHz. Switching off keeps the oversampler running unshaped for the same time, so the edge is
/// the filtered one it always was.
/// Telephone and Fuzz/crush run inside the oversampled stream too (zero latency of their own).
pub struct Saturation {
    rate: f64,
    oversamplers: [Oversampler; 2],
    bypass: [Delay<LATENCY_SAMPLES>; 2],
    /// Consecutive samples the oversampler has run (capped at the warm-up).
    warm: usize,
    /// Consecutive samples with saturation off (capped at the warm-up).
    idle: usize,
    dc_block: [Filter; 2],
    /// Lo-fi voices at the 2× rate (mixing) and at the host rate (RECORDING).
    lofi_oversampled: [LoFi; 2],
    lofi_direct: [LoFi; 2],
}

impl Saturation {
    pub fn new(rate: f64) -> Self {
        let unset = LoFi { drive: f64::NAN, ..LoFi::default() };
        Self {
            rate,
            oversamplers: Default::default(),
            bypass: Default::default(),
            // A fresh oversampler holds silence, exactly as if it had run on silence.
            warm: OVERSAMPLER_WARM_UP,
            idle: 0,
            dc_block: [Filter::high_pass_1(DC_BLOCK_HZ, rate); 2],
            lofi_oversampled: [unset; 2],
            lofi_direct: [unset; 2],
        }
    }

    /// One sample of the chosen style at `rate` (the lo-fi voices keep filter state per channel).
    fn shape_sample(x: f64, s: &SaturationSettings, lofi: &mut LoFi, rate: f64) -> f64 {
        let wet = match s.style {
            SaturationStyle::Tube | SaturationStyle::Tape => shape(x, s.style, drive_gain(s.drive)),
            SaturationStyle::Telephone => {
                lofi.configure(s.drive, rate);
                lofi.telephone.process(x)
            }
            SaturationStyle::Crush => {
                lofi.configure(s.drive, rate);
                lofi.crush.process(x)
            }
        };
        s.mix * wet + (1.0 - s.mix) * x
    }

    /// Zero-latency version for Recording: the same curve at the base rate, no oversampling (more
    /// aliasing at high drive, acceptable while tracking).
    pub fn process_direct(&mut self, frame: [f64; 2], s: &SaturationSettings) -> [f64; 2] {
        let rate = self.rate;
        std::array::from_fn(|c| {
            let y = Self::shape_sample(frame[c], s, &mut self.lofi_direct[c], rate);
            if s.style == SaturationStyle::Tube { self.dc_block[c].process(y) } else { y }
        })
    }

    pub fn process(&mut self, frame: [f64; 2], settings: Option<&SaturationSettings>) -> [f64; 2] {
        let delayed = std::array::from_fn(|c| self.bypass[c].process(frame[c]));
        self.idle = if settings.is_some() { 0 } else { (self.idle + 1).min(OVERSAMPLER_WARM_UP) };
        if self.idle == OVERSAMPLER_WARM_UP {
            self.warm = 0;
            return delayed;
        }
        let warmed_up = self.warm == OVERSAMPLER_WARM_UP;
        self.warm = (self.warm + 1).min(OVERSAMPLER_WARM_UP);
        let settings = if warmed_up { settings } else { None };
        let rate = self.rate * FACTOR as f64;
        let oversampled = std::array::from_fn(|c| {
            let up = self.oversamplers[c].upsample(frame[c]);
            let shaped: [f64; FACTOR] = match settings {
                Some(s) => up.map(|x| Self::shape_sample(x, s, &mut self.lofi_oversampled[c], rate)),
                None => up,
            };
            let y = self.oversamplers[c].downsample(shaped);
            if settings.is_some_and(|s| s.style == SaturationStyle::Tube) { self.dc_block[c].process(y) } else { y }
        });
        if warmed_up { oversampled } else { delayed }
    }
}

/// Multitone distortion of these settings (Tan, Moore & Zacharov; `polish_dsp::distortion`), %.
pub fn multitone_percent(settings: &SaturationSettings) -> f64 {
    let mut saturation = Saturation::new(polish_dsp::distortion::SAMPLE_RATE as f64);
    polish_dsp::distortion::multitone_percent(|[l, r]| saturation.process([l as f64, r as f64], Some(settings)).map(|x| x as f32))
}

#[cfg(test)]
mod tests {
    use super::super::test_signal::*;
    use super::*;

    /// The pre-bypass `Saturation::process`: the oversampler always runs, unshaped while off.
    fn always_oversampled(reference: &mut Saturation, x: f64, settings: Option<&SaturationSettings>) -> f64 {
        let rate = reference.rate * FACTOR as f64;
        let up = reference.oversamplers[0].upsample(x);
        let shaped = match settings {
            Some(s) => up.map(|u| Saturation::shape_sample(u, s, &mut reference.lofi_oversampled[0], rate)),
            None => up,
        };
        let y = reference.oversamplers[0].downsample(shaped);
        if settings.is_some_and(|s| s.style == SaturationStyle::Tube) { reference.dc_block[0].process(y) } else { y }
    }

    #[test]
    fn idle_bypass_matches_the_always_running_oversampler() {
        let rate = 48_000.0;
        let settings = SaturationSettings { on: true, drive: 0.8, mix: 1.0, style: SaturationStyle::Tube };
        let is_on = |n: usize| (2_000..4_000).contains(&n) || n >= 6_000;
        let (mut new, mut reference) = (Saturation::new(rate), Saturation::new(rate));
        let mut worst = [0.0f64; 2];
        for n in 0..8_000 {
            let x = 0.5 * (std::f64::consts::TAU * 1_000.0 * n as f64 / rate).sin();
            let y = new.process([x, x], is_on(n).then_some(&settings))[0];
            // The new path switches on after its warm-up, so the reference switches on that much later.
            let reference_on = is_on(n) && n >= OVERSAMPLER_WARM_UP && is_on(n - OVERSAMPLER_WARM_UP);
            let expected = always_oversampled(&mut reference, x, reference_on.then_some(&settings));
            let error = (y - expected).abs();
            let index = usize::from(reference_on);
            worst[index] = worst[index].max(error);
        }
        // Off: a plain delay against the filters' passband ripple. On: the very same oversampler state.
        assert!(worst[0] < 1e-4 && worst[1] < 1e-9, "off {:e}, on {:e}", worst[0], worst[1]);
    }

    #[test]
    fn high_pass_corner_and_slope() {
        let s = EqSettings { on: true, high_pass_hz: 100.0, body_db: 0.0, presence_db: 0.0, air_db: 0.0, ..super::super::Settings::default().eq };
        let corner = Equalizer::magnitude_db(&s, 100.0, RATE);
        let octave_below = Equalizer::magnitude_db(&s, 50.0, RATE);
        let fundamental = Equalizer::magnitude_db(&s, 100.0 / 0.7, RATE);
        println!("high-pass 100 Hz: {corner:.2} dB at the corner, {octave_below:.1} dB an octave below, {fundamental:.2} dB at corner/0.7");
        assert!((corner + 3.01).abs() < 0.05);
        assert!((octave_below + 24.1).abs() < 0.5);
        assert!(fundamental > -0.3);
        // The running filter matches the drawn curve.
        let mut eq = Equalizer::new(RATE);
        eq.configure(&s);
        let out: Vec<f64> = (0..RATE as usize).map(|n| eq.process([sine(50.0, 1.0, n); 2], 1.0)[0]).collect();
        assert!((tone_db(&out[(RATE / 2.0) as usize..], 50.0) - octave_below).abs() < 0.3);
    }

    #[test]
    fn bells_land_where_drawn() {
        let s = EqSettings { body_db: -4.0, presence_db: 3.0, air_db: 2.0, ..super::super::Settings::default().eq };
        assert!((Equalizer::magnitude_db(&s, 300.0, RATE) + 4.0).abs() < 0.2);
        assert!((Equalizer::magnitude_db(&s, 3_000.0, RATE) - 3.0).abs() < 0.2);
        assert!((Equalizer::magnitude_db(&s, 18_000.0, RATE) - 2.0).abs() < 0.3);
    }

    #[test]
    fn saturation_amount_rises_with_drive_and_quiet_level_stays() {
        for style in [SaturationStyle::Tube, SaturationStyle::Tape] {
            let mut previous = 0.0;
            for drive in [0.0, 0.3, 0.6, 1.0] {
                let percent = multitone_percent(&SaturationSettings { on: true, style, drive, mix: 1.0 });
                println!("saturation {style:?} drive {drive:.1}: {percent:.2} % multitone");
                assert!(percent >= previous * 0.9, "{style:?} drive {drive}: {percent:.2} %");
                previous = percent;
            }
            assert!(multitone_percent(&SaturationSettings { on: true, style, drive: 0.3, mix: 1.0 }) < 3.0, "default drive must not be heavy");
            // A quiet tone (−40 dBFS) keeps its level at full drive.
            let mut saturation = Saturation::new(RATE);
            let s = SaturationSettings { on: true, style, drive: 1.0, mix: 1.0 };
            let out: Vec<f64> = (0..RATE as usize).map(|n| saturation.process([sine(1_000.0, 0.01, n); 2], Some(&s))[0]).collect();
            let change = tone_db(&out[(RATE / 2.0) as usize..], 1_000.0) + 40.0;
            assert!(change.abs() < 0.5, "{style:?}: quiet level changed {change:.2} dB");
        }
    }
}

