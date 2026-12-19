//! The audio path must never allocate (it runs on the host's real-time thread). nice-plug's allocator
//! (on with the default `assert_process_allocs` feature) aborts the test on any allocation while it watches `configure` and `process_chunk` while the settings change the way a player changes them:
//! blocks on and off, amp models, cabinets, drive circuits and the block order.

use polish_rig::dsp::amps::AmpModel;
use polish_rig::dsp::cabinet::Cabinet;
use polish_rig::dsp::pedals::DriveModel;
use polish_rig::dsp::{BLOCKS, Block, Engine, Settings, order_from_positions};

fn every_block_on() -> Settings {
    let mut s = Settings::default();
    s.wah.enabled = true;
    s.auto_wah.enabled = true;
    s.compressor.enabled = true;
    s.overdrive.enabled = true;
    s.drive.enabled = true;
    s.gate.enabled = true;
    s.eq.enabled = true;
    s.phaser.enabled = true;
    s.flanger.enabled = true;
    s.chorus.enabled = true;
    s.delay.enabled = true;
    s.echo.enabled = true;
    s.spring.enabled = true;
    s.reverb.enabled = true;
    s
}

#[test]
fn playing_and_changing_settings_never_allocates() {
    let rate = 48_000.0;
    let mut engine = Engine::new(rate);
    let base = every_block_on();
    let models = [
        AmpModel::Honey,
        AmpModel::Blackline,
        AmpModel::GoldPanel,
        AmpModel::EightyLead,
        AmpModel::Chime30,
        AmpModel::Chime15,
        AmpModel::Studio100,
    ];
    let cabinets = [
        Cabinet::Closed4x12,
        Cabinet::Thirty,
        Cabinet::Blue,
        Cabinet::Heavy,
        Cabinet::YourIr,
    ];
    let drives = [
        DriveModel::Chief,
        DriveModel::Mice,
        DriveModel::YellowDrive,
        DriveModel::BigQuilt,
    ];
    // Warm up once with the starting settings (first-use buffers are allowed outside playing).
    engine.configure(&base);
    let mut frames = [[0.0; 2]; 32];
    engine.process_chunk(&mut frames, &base);
    let mut all_finite = true;
    nice_assert_no_alloc::assert_no_alloc(|| {
        for step in 0..400 {
            let mut s = base;
            s.amp.model = models[step % models.len()];
            s.amp.volume = (step % 10) as f64 / 10.0;
            s.cabinet = cabinets[step % cabinets.len()];
            s.drive_model = drives[step % drives.len()];
            s.wah.position = (step % 7) as f64 / 7.0;
            let positions: [i32; BLOCKS] =
                std::array::from_fn(|index| ((index + step) % BLOCKS) as i32);
            s.order = order_from_positions(positions);
            if step % 3 == 0 {
                s.amp.enabled = false;
            }
            engine.configure(&s);
            for (n, frame) in frames.iter_mut().enumerate() {
                let x = 0.3 * ((step * 32 + n) as f64 * 0.07).sin();
                *frame = [x, -x];
            }
            engine.process_chunk(&mut frames, &s);
            all_finite &= frames.iter().all(|f| f[0].is_finite() && f[1].is_finite());
        }
    });
    assert!(all_finite);
    assert!(Block::ALL.len() == BLOCKS);
}
