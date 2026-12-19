//! Spring reverb, from the structure in Parker (EURASIP 2011, after Välimäki, Parker & Abel 2010): a
//! feedback loop around a long delay and a chain of stretched first-order allpasses, which turns each
//! round trip into a chirp (highs arrive later: the "drip"). Only the low-chirp loop, as Parker suggests
//! (the wideband loop is at least 30 dB quieter), band-limited at 4 kHz, where little energy travels on a
//! spring (Abel et al., US 8,391,504).
//!
//! Best research available, marked as such: the papers give the structure but not the values. The loop
//! delay, allpass coefficient, stretch, section count and decay below are ours, chosen so the chirp spreads
//! over a few tens of milliseconds like the papers' plots; nothing here is fitted to a measured tank.

use polish_dsp::filters::{Filter, FractionalDelay, lr4_low, Cascade};
use polish_dsp::units::db_to_gain;

pub type Frame = [f64; 2];

/// Little energy travels above this on a spring (US 8,391,504: about 4 kHz).
const CUTOFF_HZ: f64 = 4_000.0;
/// Round trip of each spring, ms (two springs a little apart, like a two-spring tank). Not from a source.
const LOOP_MS: [f64; 2] = [33.0, 39.0];
/// Allpass sections, their stretch (samples) and coefficient. Parker's example used 100; 60 keeps the cost low.
const SECTIONS: usize = 60;
const STRETCH: usize = 2;
const ALLPASS: f64 = 0.6;
/// Spring output is low; this brings the wet level near the dry's at full mix.
const OUTPUT_GAIN_DB: f64 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringSettings {
    pub enabled: bool,
    /// T60, seconds.
    pub decay_s: f64,
    pub mix: f64,
}

impl Default for SpringSettings {
    /// Decay: Accutronics-type tanks are sold as 1.75–3 s (not confirmed in a source; round 2 gap).
    fn default() -> Self {
        Self { enabled: false, decay_s: 2.0, mix: 0.25 }
    }
}

struct Spring {
    band: Cascade<2>,
    chain: [[f64; 2 * STRETCH]; SECTIONS],
    position: usize,
    line: FractionalDelay,
    delay_samples: f64,
    damping: Filter,
    last: f64,
}

impl Spring {
    fn new(rate: f64, loop_ms: f64) -> Self {
        let total = loop_ms * 1e-3 * rate;
        // The allpass chain itself delays by about SECTIONS · STRETCH samples at low frequencies.
        let delay_samples = (total - (SECTIONS * STRETCH) as f64).max(1.0);
        Self {
            band: lr4_low(CUTOFF_HZ, rate),
            chain: [[0.0; 2 * STRETCH]; SECTIONS],
            position: 0,
            line: FractionalDelay::new(delay_samples.ceil() as usize + 4),
            delay_samples,
            damping: Filter::low_pass_1(CUTOFF_HZ, rate),
            last: 0.0,
        }
    }

    /// One sample through the loop; `feedback` from the decay time.
    fn process(&mut self, x: f64, feedback: f64) -> f64 {
        let mut signal = self.band.process(x) + feedback * self.damping.process(self.last);
        // Each section: y[n] = a·x[n] + x[n−k] − a·y[n−k], with x and y histories in one ring.
        let slot = self.position % STRETCH;
        for section in &mut self.chain {
            let (old_x, old_y) = (section[slot], section[STRETCH + slot]);
            let y = ALLPASS * signal + old_x - ALLPASS * old_y;
            section[slot] = signal;
            section[STRETCH + slot] = y;
            signal = y;
        }
        self.position = self.position.wrapping_add(1);
        self.line.push(signal);
        self.last = self.line.read(self.delay_samples);
        self.last
    }
}

pub struct SpringReverb {
    springs: [Spring; 2],
    rate: f64,
}

impl SpringReverb {
    pub fn new(rate: f64) -> Self {
        Self { springs: LOOP_MS.map(|ms| Spring::new(rate, ms)), rate }
    }

    pub fn process(&mut self, input: Frame, s: &SpringSettings) -> Frame {
        let mono = 0.5 * (input[0] + input[1]);
        let (dry, wet) = polish_dsp::modulation::lfo::mix_gains(s.mix);
        let output_gain = db_to_gain(OUTPUT_GAIN_DB);
        std::array::from_fn(|channel| {
            let spring = &mut self.springs[channel];
            // −60 dB after decay_s: g = 10^(−3·loop/T60).
            let loop_s = (spring.delay_samples + (SECTIONS * STRETCH) as f64) / self.rate;
            let feedback = 10f64.powf(-3.0 * loop_s / s.decay_s.max(0.1));
            dry * input[channel] + wet * output_gain * spring.process(mono, feedback)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_rings_for_about_its_decay_time_and_stays_finite() {
        let rate = 48_000.0;
        let settings = SpringSettings { enabled: true, decay_s: 2.0, mix: 1.0 };
        let mut spring = SpringReverb::new(rate);
        let out: Vec<f64> = (0..(3.0 * rate) as usize).map(|n| spring.process([if n == 0 { 1.0 } else { 0.0 }; 2], &settings)[0]).collect();
        let energy = |from: f64, to: f64| out[(from * rate) as usize..(to * rate) as usize].iter().map(|x| x * x).sum::<f64>();
        let early = energy(0.0, 0.2);
        let late = energy(1.0, 1.2);
        let drop_db = 10.0 * (early / late).log10();
        // About 30 dB per second for a 2 s T60.
        assert!((20.0..40.0).contains(&drop_db), "{drop_db:.1} dB");
        assert!(out.iter().all(|x| x.is_finite()));
    }
}
