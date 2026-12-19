//! The gate lives in polish-dsp (shared with Polish Rig); its tests run here against the whole engine.

pub use polish_dsp::gate::*;
#[cfg(test)]
use polish_dsp::units::db_to_gain;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::test_signals::{RATE, hits, peak_db, rms_db, sine};
    use crate::dsp::{Engine, Settings};

    fn on() -> GateSettings {
        GateSettings { enabled: true, ..Default::default() }
    }

    #[test]
    fn closes_on_quiet_signal_by_the_range() {
        let mut gate = Gate::new(RATE);
        // Release is a linear-gain time constant (exponential decay, like a drum's): reaching a 40 dB
        // floor takes about 4.6 × Release, so measure after 1.5 s.
        let quiet = sine(1_000.0, db_to_gain(-60.0), 2.0);
        let output: Vec<Frame> = quiet.iter().map(|f| gate.process(*f, *f, &on()).0).collect();
        let cut = rms_db(&quiet[72_000..]) - rms_db(&output[72_000..]);
        assert!((cut - 40.0).abs() < 0.1, "cut {cut:.2} dB");
    }

    /// Through the whole engine (2 ms look-ahead): the gate is fully open when each hit reaches it,
    /// and the gaps between hits fall by the range.
    #[test]
    fn opens_before_the_hit_and_keeps_its_peak() {
        let period = 24_000;
        let input = hits(4, period, 2_000.0, 0.5);
        let mut settings = Settings::default();
        settings.compressor.enabled = false;
        settings.gate = GateSettings { hold_ms: 10.0, release_ms: 20.0, ..on() };
        let mut engine = Engine::new(RATE);
        let mut output: Vec<Frame> = input.iter().map(|f| engine.process(*f, None, &settings).0).collect();
        output.drain(..engine.latency());
        for hit in 1..4 {
            let start = hit * period;
            let lost = peak_db(&input[start..start + 480]) - peak_db(&output[start..start + 480]);
            assert!(lost < 0.5, "hit {hit} lost {lost:.2} dB at its start");
        }
        let tail = |frames: &[Frame]| rms_db(&frames[period + 18_000..period + 21_000]);
        assert!(tail(&input) - tail(&output) > 20.0, "decay tail not gated");
    }

    /// A tone wobbling ±2 dB around the threshold opens once and stays open.
    #[test]
    fn does_not_chatter_at_the_threshold() {
        let mut gate = Gate::new(RATE);
        let mut toggles = 0;
        let mut was_open = false;
        for n in 0..(2.0 * RATE) as usize {
            let wobble_db = 2.0 * (std::f64::consts::TAU * 3.0 * n as f64 / RATE).sin();
            let x = db_to_gain(-40.0 + wobble_db) * (std::f64::consts::TAU * 200.0 * n as f64 / RATE).sin();
            let (_, _, open) = gate.process([x; 2], [x; 2], &on());
            toggles += usize::from(open != was_open);
            was_open = open;
        }
        assert_eq!(toggles, 1);
    }

    #[test]
    fn hold_keeps_it_open_after_the_signal_stops() {
        let settings = GateSettings { hold_ms: 100.0, ..on() };
        let mut gate = Gate::new(RATE);
        for frame in sine(1_000.0, 0.5, 0.2) {
            gate.process(frame, frame, &settings);
        }
        // Key falls under threshold − hysteresis after ~85 ms (20 ms release from −6 to −44 dBFS).
        let open_after = |ms: f64, gate: &mut Gate| (0..(ms * 1e-3 * RATE) as usize).map(|_| gate.process([0.0; 2], [0.0; 2], &settings).2).last().unwrap();
        assert!(open_after(150.0, &mut gate), "closed before the hold ended");
        assert!(!open_after(100.0, &mut gate), "still open after the hold");
    }

    #[test]
    fn key_high_pass_ignores_bass_bleed() {
        let settings = GateSettings { key_high_pass_hz: 500.0, ..on() };
        let mut gate = Gate::new(RATE);
        let bass = sine(60.0, db_to_gain(-30.0), 0.5);
        let open = bass.iter().map(|f| gate.process(*f, *f, &settings).2).last().unwrap();
        assert!(!open);
    }
}
