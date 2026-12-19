//! Lo-fi voices shared by Polish Distortion and Polish Vocal: a phone line and a fuzz-into-bit-crusher.
//! Both are filters, an ADAA clipper (`shaper`) and sample-by-sample quantising: no buffers, so zero
//! latency. Polish Distortion runs them oversampled; Polish Vocal runs them at the host rate.

use crate::filters::{Cascade, Filter, log_sweep};
use crate::units::db_to_gain;
use crate::shaper::{Clipper, Curve};

/// The Tone knob on both: ±12 dB shelf at 5 kHz.
const TREBLE_SHELF_HZ: f64 = 5_000.0;
const TREBLE_RANGE_DB: f64 = 12.0;
/// Fourth-order Butterworth as two sections.
const BUTTERWORTH_4_Q: [f64; 2] = [0.541, 1.307];
/// Clipping level of both (vocal level at the input: 1.0 = full scale).
const CLIP_LEVEL: f64 = 0.5;

fn treble(tone: f64, rate: f64) -> Filter {
    Filter::high_shelf(TREBLE_SHELF_HZ, (tone - 0.5) * 2.0 * TREBLE_RANGE_DB, rate)
}

/// Phone line: 300–3400 Hz (ITU-T G.712), a clipped earpiece, 8-bit µ-law (G.711).
#[derive(Clone, Copy, Debug)]
pub struct Telephone {
    band: Cascade<4>,
    gain: f64,
    clipper: Clipper,
    tone: Filter,
}

impl Default for Telephone {
    fn default() -> Self {
        Self { band: Cascade::default(), gain: 1.0, clipper: Clipper::new(Curve::Tanh, CLIP_LEVEL), tone: Filter::default() }
    }
}

impl Telephone {
    const LOW_HZ: f64 = 300.0;
    const HIGH_HZ: f64 = 3_400.0;
    const MAX_GAIN_DB: f64 = 24.0;
    const MU: f64 = 255.0;
    /// 8-bit µ-law: 7 bits of magnitude plus sign.
    const LEVELS: f64 = 127.0;

    /// `drive` and `tone` 0–1.
    pub fn configure(&mut self, drive: f64, tone: f64, rate: f64) {
        let [q1, q2] = BUTTERWORTH_4_Q;
        self.band.retune(Cascade {
            stages: [
                Filter::high_pass(Self::LOW_HZ, q1, rate),
                Filter::high_pass(Self::LOW_HZ, q2, rate),
                Filter::low_pass(Self::HIGH_HZ, q1, rate),
                Filter::low_pass(Self::HIGH_HZ, q2, rate),
            ],
        });
        self.gain = db_to_gain(Self::MAX_GAIN_DB * drive);
        self.tone.retune(treble(tone, rate));
    }

    pub fn process(&mut self, x: f64) -> f64 {
        let clipped = self.clipper.process(self.gain * self.band.process(x));
        self.tone.process(mu_law_8_bit(clipped, Self::MU, Self::LEVELS))
    }
}

/// G.711 µ-law companding round trip at 8 bits.
fn mu_law_8_bit(x: f64, mu: f64, levels: f64) -> f64 {
    let x = x.clamp(-1.0, 1.0);
    let compressed = (mu * x.abs()).ln_1p() / mu.ln_1p();
    let quantized = (compressed * levels).round() / levels;
    x.signum() * ((1.0 + mu).powf(quantized) - 1.0) / mu
}

/// Fuzz into a bit crusher and sample-and-hold; both get rougher as Drive rises.
#[derive(Clone, Copy, Debug)]
pub struct Crush {
    gain: f64,
    clipper: Clipper,
    step: f64,
    hold_increment: f64,
    hold_phase: f64,
    held: f64,
    tone: Filter,
}

impl Default for Crush {
    fn default() -> Self {
        Self {
            gain: 1.0,
            clipper: Clipper::new(Curve::Hard, CLIP_LEVEL),
            step: 0.0,
            hold_increment: 1.0,
            // Full phase: the first sample after a reset is captured at once, not one hold period in.
            hold_phase: 1.0,
            held: 0.0,
            tone: Filter::default(),
        }
    }
}

impl Crush {
    const MAX_GAIN_DB: f64 = 36.0;
    const BITS_CLEAN: f64 = 12.0;
    const BITS_LOST_AT_FULL_DRIVE: f64 = 6.0;
    const HOLD_HZ_CLEAN: f64 = 22_000.0;
    const HOLD_HZ_AT_FULL_DRIVE: f64 = 6_000.0;

    /// `drive` and `tone` 0–1.
    pub fn configure(&mut self, drive: f64, tone: f64, rate: f64) {
        self.gain = db_to_gain(Self::MAX_GAIN_DB * drive);
        let bits = Self::BITS_CLEAN - Self::BITS_LOST_AT_FULL_DRIVE * drive;
        self.step = 2.0 / 2f64.powf(bits);
        self.hold_increment = log_sweep(drive, Self::HOLD_HZ_CLEAN, Self::HOLD_HZ_AT_FULL_DRIVE) / rate;
        self.tone.retune(treble(tone, rate));
    }

    pub fn process(&mut self, x: f64) -> f64 {
        let clipped = self.clipper.process(self.gain * x);
        self.hold_phase += self.hold_increment;
        if self.hold_phase >= 1.0 {
            self.hold_phase -= 1.0;
            self.held = (clipped / self.step).round() * self.step;
        }
        self.tone.process(self.held)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    const RATE: f64 = 48_000.0;

    fn tone_level_db(process: &mut impl FnMut(f64) -> f64, hz: f64) -> f64 {
        let samples = RATE as usize;
        let (mut re, mut im) = (0.0, 0.0);
        for n in 0..samples {
            let t = n as f64 / RATE;
            let y = process(0.05 * (TAU * hz * t).sin());
            if n >= samples / 2 {
                re += y * (TAU * hz * t).cos();
                im += y * (TAU * hz * t).sin();
            }
        }
        20.0 * (4.0 * (re * re + im * im).sqrt() / samples as f64 / 0.05).log10()
    }

    #[test]
    fn telephone_keeps_only_the_phone_band() {
        let level = |hz| {
            let mut phone = Telephone::default();
            phone.configure(0.0, 0.5, RATE);
            tone_level_db(&mut |x| phone.process(x), hz)
        };
        let (low, mid, high) = (level(100.0), level(1_000.0), level(8_000.0));
        assert!(mid.abs() < 1.0, "1 kHz {mid:.1} dB");
        assert!(low < mid - 30.0 && high < mid - 30.0, "100 Hz {low:.1} dB, 8 kHz {high:.1} dB");
    }

    #[test]
    fn mu_law_keeps_quiet_detail() {
        // µ-law's point: small signals keep fine steps, large ones get coarse ones.
        let quiet = (mu_law_8_bit(0.001, 255.0, 127.0) - 0.001).abs();
        let loud = (mu_law_8_bit(0.801, 255.0, 127.0) - 0.801).abs();
        assert!(quiet < 1e-4 && loud < 0.02 && quiet < loud);
    }

    #[test]
    fn both_limit_a_loud_input_and_answer_at_once() {
        let mut phone = Telephone::default();
        phone.configure(1.0, 0.5, RATE);
        let mut crush = Crush::default();
        crush.configure(1.0, 0.5, RATE);
        let loud = |n: usize| 2.0 * (TAU * 220.0 * n as f64 / RATE).sin();
        let phone_peak = (0..20_000).map(|n| phone.process(loud(n)).abs()).fold(0.0, f64::max);
        let crush_peak = (0..20_000).map(|n| crush.process(loud(n)).abs()).fold(0.0, f64::max);
        for (name, peak) in [("telephone", phone_peak), ("crush", crush_peak)] {
            assert!(peak.is_finite() && peak < 2.0, "{name}: {peak}");
        }
        // No buffers: a fresh Crush captures its very first sample, even at its slowest hold rate.
        let mut crush = Crush::default();
        crush.configure(1.0, 0.5, RATE);
        assert!(crush.process(0.5).abs() > 0.0, "crush did not answer on sample 0");
    }
}
