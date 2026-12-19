# REAPER regression check

Checks that Polish loads in a real host and that host, Polish and an independent meter agree on the
loudness of what Polish outputs. Driven by an agent through the TwelveTake REAPER MCP bridge.

## Setup
- REAPER with `Scripts/__startup.lua` starting `reaper_mcp_bridge.lua` (already configured on this machine).
- Start REAPER on a fresh project so no real project is touched: `reaper -new`.
- Build: `cargo xtask bundle polish-mastering --release` (bundles symlinked into ~/.clap, ~/.vst3) and
  `cargo build --release -p polish-cli` (for `polish-measure`).

## Steps (Mastering only, 2026-11-03; the all-plugin run below uses `tools/regression_song.py` and
`tools/regression_renders.py`)
1. Generate a test song (24-bit stereo, 20 s; any WAV works).
2. MCP: `insert_track`, `insert_audio_file` (track 0, position 0), `track_fx_add_by_name("CLAP: Polish")`.
3. MCP: set "Maximizer Gain" (param 123 in 0.1.0; check with `track_fx_get_param_name`) to 0.5 = +12 dB.
4. MCP: `measure_loudness` on the master → REAPER's integrated LUFS and true peak.
5. MCP: `render_project(<path>.wav, skip_postprocessing=true)`.
6. `target/release/polish-measure <path>.wav` and
   `ffmpeg -i <path>.wav -af ebur128=peak=true -f null -` on the render.
7. Pass: integrated within 0.1 LU and true peak within 0.2 dB of REAPER's readings; true peak at or
   below the ceiling (-1 dBTP) within the 0.2 dB EBU meter tolerance.

## Results

### 2026-11-03 — Polish 0.1.0, REAPER on Linux (CachyOS, NVIDIA, Wayland/XWayland), project 44.1 kHz
Test song: −23.5 LUFS, −10.0 dBTP; Polish defaults + Maximizer Gain +12 dB, ceiling −1 dBTP.

| Meter | Integrated | True peak |
|---|---|---|
| REAPER loudness window (master) | −11.63 LUFS | −0.99 dBTP |
| polish-measure (ebur128) on render | −11.56 LUFS | −0.81 dBTP |
| ffmpeg ebur128 on render | −11.6 LUFS | −0.8 dBFS |

PASS: 0.07 LU and 0.18 dB apart. Polish loaded as "CLAP: Polish (Polish)" with 132 parameters, ran at
44.1 kHz (tests otherwise use 48 kHz), and held the ceiling in a real host.
Not covered: VST3 in REAPER, Bitwig, opening the GUI inside the host, latency changes, Eco quality.

### 2026-11-25 — all nine plugins, Polish 0.2.0 (592ebb4 + Vocal "cents"), REAPER on Linux, 44.1 kHz
Agent-run on a fresh project (`reaper -new`). Test song from `tools/regression_song.py`: silence, one
click at exactly 1.000 s, then 15 s of kick, bass, chords and hats (−14.85 LUFS, −0.78 dBTP). Each plugin
alone on the track at its defaults, rendered with `skip_postprocessing`, then measured with
`tools/regression_renders.py` (non-finite samples, level, polish-measure loudness, where the click lands).

| Plugin (CLAP) | Finite | LUFS | True peak | Click vs 1.000 s |
|---|---|---|---|---|
| (dry) | yes | −14.85 | −0.78 | 0.00 ms |
| Mastering | yes | −14.86 | −1.16 | 0.00 ms |
| EQ | yes | −14.85 | −0.78 | 0.00 ms |
| Vocal | yes | −20.37 | −5.82 | 0.00 ms |
| Reverb | yes | −15.23 | −1.15 | 0.00 ms |
| Distortion | yes | −15.46 | −5.86 | +0.11 ms |
| Dynamics | yes | −14.74 | **+0.72** | 0.00 ms |
| Delay | yes | −14.81 | −1.04 | 0.00 ms |
| Modulation | yes | −17.22 | −1.99 | 0.00 ms |
| Analyzer | yes | −14.85 | −0.78 | 0.00 ms (bit-identical to dry, max diff 1.2e-7) |
| All nine as VST3 in one chain | yes | −16.13 | −6.54 | +0.20 ms |

PASS: every plugin loads as CLAP and VST3, no render has a non-finite sample or silence, and REAPER's
delay compensation lines the click up in every plugin (Mastering, Vocal, Distortion and Dynamics report
latency). Distortion's +0.11 ms (5 samples) is the default cabinet's own rise, not a latency error:
`latency_is_71_samples_in_both_qualities` puts the clean path's impulse peak exactly on 71 samples.
For Pierre to judge (defaults on a hot, non-vocal mix):
- Dynamics: the default compressor with AUTO makeup lets transients through before it reacts and then
  lifts them, so a −0.78 dBTP input came out at +0.72 dBTP (sample peak at 0 dBFS).
- Vocal: 5.5 LU quieter than the input (its chain expects a voice at about −18 dBFS RMS).
- Modulation: 2.4 LU quieter (the default chorus at 39 % mix combs the dry sound; level-matched bypass
  covers comparisons).
Not covered: the GUI inside REAPER, other sample rates, latency changes while playing, automation.

Follow-up (same day, unit-test measurements):
- Vocal: also 3.3 dB quieter on the −18 dBFS RMS test voice, so a real default bug: the compressor's
  average reduction is 6.3 dB, the makeup was 3 dB. Makeup is now 6 dB (voice −0.3 dB);
  `defaults_keep_the_voice_level` guards it. The rest of the 5.5 LU on the song is the 80 Hz high-pass
  removing its 55 Hz bass, correct for a vocal.
- Modulation: no change. White noise keeps its level (−0.28 dB, equal-power law); a 55 Hz sine loses
  4.5 dB because it sits next to the chorus comb's first notch (1 / (2 × 5.5…8.5 ms) = 59–90 Hz). The test
  song's bass is a pure 55 Hz sine, which is what read −2.4 LU.
- Dynamics: drum hits (crest 18 dB) at the design level gain about 6 dB of peak with the defaults (Attack
  10 ms lets the hit through, auto makeup then restores the loudness). Pierre chose to keep the loudness
  (2026-11-25): no change; the OVER meter shows it and Output trims it.
