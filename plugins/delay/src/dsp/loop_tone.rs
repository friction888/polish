//! The loop tone lives in polish-dsp (shared with Polish Rig); its tests stay here.

pub use polish_dsp::loop_tone::*;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::test_signals::{RATE, rms_db, sine};

    fn gain_db(settings: &ToneSettings, hz: f64, amplitude: f64) -> f64 {
        let mut tone = LoopTone::new(RATE);
        tone.configure(settings);
        let input: Vec<f64> = (0..RATE as usize).map(|n| sine(hz, amplitude, n)).collect();
        let output: Vec<f64> = input.iter().map(|&x| tone.process(x)).collect();
        let settled = RATE as usize / 2..;
        rms_db(&output[settled.clone()]) - rms_db(&input[settled])
    }

    #[test]
    fn filters_thin_and_darken_each_pass() {
        let s = ToneSettings::default();
        let (low, mid, high) = (gain_db(&s, 50.0, 0.1), gain_db(&s, 1_000.0, 0.1), gain_db(&s, 12_000.0, 0.1));
        println!("one pass: 50 Hz {low:.1} dB, 1 kHz {mid:.2} dB, 12 kHz {high:.1} dB");
        // Two octaves below 200 Hz and ~1.4 octaves above 4.5 kHz on 12 dB/oct slopes.
        assert!(low < -22.0 && high < -15.0, "{low} {high}");
        assert!(mid.abs() < 0.5, "{mid}");
    }

    #[test]
    fn drive_rounds_loud_echoes_and_leaves_quiet_ones() {
        let wide = ToneSettings { low_cut_hz: 20.0, high_cut_hz: 20_000.0, drive: 0.0 };
        let mut clean = LoopTone::new(RATE);
        clean.configure(&wide);
        let mut plain = LoopTone::new(RATE);
        plain.configure(&wide);
        assert!((0..1_000).all(|n| clean.process(sine(1_000.0, 0.5, n)) == plain.process(sine(1_000.0, 0.5, n))));
        let driven = ToneSettings { drive: 1.0, ..wide };
        let quiet = gain_db(&driven, 1_000.0, 0.001);
        let loud = gain_db(&driven, 1_000.0, 0.5);
        println!("drive 100 %: quiet {quiet:+.2} dB, loud {loud:+.1} dB");
        assert!(quiet.abs() < 0.1, "{quiet}");
        assert!(loud < -6.0, "{loud}");
    }
}
