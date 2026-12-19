# Polish

Audio plugins for Linux that help you mix and master without being a sound engineer. Each plugin
listens to your track and suggests settings, or starts from presets, and every default comes from audio
research or a measurement rather than someone's ears. CLAP, VST3 and standalone, written in Rust.
Linux x86_64 only for now, tested in REAPER.

> **Made by an amateur.** I'm a layman, not a sound engineer or any kind of audio professional. I made
> Polish because I wanted an easy fix for my own small DIY projects. The plugins and their assistants
> can in no way measure up to a real professional. If your music needs a professional result, hire one.

<!-- Click a screenshot to see it full size. -->
<table>
  <tr>
    <td align="center" width="33%"><a href="docs/Polish_Master_01.png"><img src="docs/Polish_Master_01.png" alt="Polish Mastering"></a><br><sub>Mastering</sub></td>
    <td align="center" width="33%"><a href="docs/Polish_Master_02.png"><img src="docs/Polish_Master_02.png" alt="Polish Mastering: assistant"></a><br><sub>Mastering: assistant</sub></td>
    <td align="center" width="33%"><a href="docs/Polish_Vocal.png"><img src="docs/Polish_Vocal.png" alt="Polish Vocal"></a><br><sub>Vocal</sub></td>
  </tr>
  <tr>
    <td align="center" width="33%"><a href="docs/Polish_EQ.png"><img src="docs/Polish_EQ.png" alt="Polish EQ"></a><br><sub>EQ</sub></td>
    <td align="center" width="33%"><a href="docs/Polish_Reverb.png"><img src="docs/Polish_Reverb.png" alt="Polish Reverb"></a><br><sub>Reverb</sub></td>
    <td align="center" width="33%"><a href="docs/Polish_Distortion.png"><img src="docs/Polish_Distortion.png" alt="Polish Distortion"></a><br><sub>Distortion</sub></td>
  </tr>
  <tr>
    <td align="center" width="33%"><a href="docs/Polish_Dynamics.png"><img src="docs/Polish_Dynamics.png" alt="Polish Dynamics"></a><br><sub>Dynamics</sub></td>
    <td align="center" width="33%"><a href="docs/Polish_Delay.png"><img src="docs/Polish_Delay.png" alt="Polish Delay"></a><br><sub>Delay</sub></td>
    <td align="center" width="33%"><a href="docs/Polish_Modulation.png"><img src="docs/Polish_Modulation.png" alt="Polish Modulation"></a><br><sub>Modulation</sub></td>
  </tr>
  <tr>
    <td align="center" width="33%"><a href="docs/Polish_Analyzer.png"><img src="docs/Polish_Analyzer.png" alt="Polish Analyzer"></a><br><sub>Analyzer</sub></td>
    <td align="center" width="33%"><a href="docs/Polish_Rig.png"><img src="docs/Polish_Rig.png" alt="Polish Rig"></a><br><sub>Rig</sub></td>
    <td></td>
  </tr>
</table>

> **Early development.** The plugins work and are tested, but parameters and presets can still change
> between versions, so a project saved with one version may sound different in the next.

## The plugins

| Plugin | What it does |
|---|---|
| **Polish Mastering** | Mastering with an assistant: pick a genre (targets measured on 700 releases) or a reference track, choose a loudness, and it sets EQ, dynamics, stereo width and the limiter. Also renders files to WAV/FLAC. |
| **Polish Vocal** | One strip from raw take to finished vocal (noise reduction, gate, pitch correction, EQ, compressor, de-esser, saturation, doubler, delay, reverb), with an assistant that listens and suggests settings (key included), Auto Level and 14 presets. A RECORDING switch removes all latency for tracking. |
| **Polish EQ** | 12-band mixing EQ with dynamic and mid/side bands, linear phase, and an assistant that finds resonances and clashes with another track. |
| **Polish Reverb** | Room, plate and hall with a clarity readout that warns before the reverb washes the sound out; 14 presets per source. |
| **Polish Distortion** | Guitar, bass and vocal distortion: 14 circuits, an amp and cabinets (or your own impulse response), automatic level matching and 17 presets. |
| **Polish Dynamics** | Compressor (Clean, Opto, Vari-mu and FET styles, auto makeup, sidechain), gate with look-ahead, and a transient shaper for drums; an assistant listens and sets the compressor and gate thresholds; 15 presets. |
| **Polish Delay** | Tempo-synced echo with ping-pong, tape wobble, filters and drive in the feedback loop, and ducking; a clarity readout and FIT LEVEL set how loud the echoes sit by measurement; 9 presets. |
| **Polish Modulation** | Phaser, flanger and chorus in a chain, each with its own switch; a live curve shows the notches move, and an assistant reads how far the pitch wobbles (in cents) and how the sound folds to mono; 10 presets. |
| **Polish Rig** | Guitar amps, cabinets and pedals on one pedalboard you play live: six amps built from their circuits, four cabinets, and wah, auto-wah, compressor, overdrive, drive/fuzz, gate, graphic EQ, phaser, flanger, chorus, delay, tape echo, spring and reverb in any order you drag them into; 1.4 ms latency; 6 presets by sound. |
| **Polish Analyzer** | Tells you in plain words whether a mix or master is ready: loudness and what streaming will do to it, true peak, how hard it is limited (PSR), mono safety, and tone against Polish's genre targets or a reference song. Passes the audio through untouched. |

Plans: see [FAMILY_PLAN.md](FAMILY_PLAN.md).

## Install

> **Download status:** the latest download, v0.1.0, has the first five plugins (Mastering, Vocal, EQ,
> Reverb, Distortion). v0.2.0 will have all nine; until then, build the other four from source.

Formats: CLAP, VST3 and a standalone app per plugin. Platform: Linux x86_64 (X11, or XWayland on a
Wayland desktop). macOS and Windows are not built or tested.

1. Download `polish-<version>-linux-x86_64.tar.gz` from the
   [latest release](https://github.com/friction888/polish/releases/latest) and unpack it.
2. Copy the plugins into your plugin folders:

   ```bash
   mkdir -p ~/.clap ~/.vst3
   cp -r clap/*.clap ~/.clap/
   cp -r vst3/*.vst3 ~/.vst3/
   ```

3. Rescan plugins in your DAW.

The `standalone/` folder holds each plugin as its own app (uses JACK or ALSA). The download also
includes `LICENSE` and `THIRD_PARTY_LICENSES`.

## Build from source

Needs Rust (stable) and these system libraries:

- Debian/Ubuntu (what CI uses): `libasound2-dev libgl-dev libjack-dev libx11-xcb-dev libxcb1-dev
  libxcb-dri2-0-dev libxcb-icccm4-dev libxcursor-dev libxkbcommon-dev libxcb-shape0-dev
  libxcb-xfixes0-dev libwayland-dev libegl-dev`
- Arch: `alsa-lib jack2 libx11 libxcb libxcursor libxkbcommon wayland mesa`
- Fedora: `alsa-lib-devel jack-audio-connection-kit-devel libX11-devel libxcb-devel libXcursor-devel
  libxkbcommon-devel wayland-devel mesa-libGL-devel mesa-libEGL-devel`

```bash
cargo xtask bundle polish-mastering polish-vocal polish-eq polish-reverb polish-distortion polish-dynamics polish-delay polish-modulation polish-analyzer --release
```

Bundles land in `target/bundled/`, standalones in `target/release/`.

# Development

Plugin details and measurements: each plugin's `RESEARCH.md` (for example
[plugins/vocal/RESEARCH.md](plugins/vocal/RESEARCH.md)). The raw research notes they cite are kept private.

## Test

```bash
cargo test --workspace
```

Golden check of the Matchering port (needs `matchering==2.0.6` in a Python venv):

```bash
cargo build --release -p polish-cli
python tools/golden_matchering.py /tmp/golden
```

## Releasing

Push a version tag (`git tag v0.2.0 && git push origin v0.2.0`). The Release workflow audits the
dependencies, runs the tests, bundles the nine plugins listed in `.github/workflows/release.yml` (add a
new plugin there) with `LICENSE` and `THIRD_PARTY_LICENSES`, and attaches the Linux download to a GitHub
release. When dependencies change, regenerate the notices:
`python3 tools/third_party_licenses.py > THIRD_PARTY_LICENSES`.

## Install (development)

Symlink the bundles so rebuilds are picked up automatically:

```bash
ln -sfn "$PWD/target/bundled/polish-mastering.clap" ~/.clap/polish-mastering.clap
ln -sfn "$PWD/target/bundled/polish-mastering.vst3" ~/.vst3/polish-mastering.vst3
```

## Layout

- `polish-cli/` — `polish-match`: Matchering-faithful offline mastering of 44.1 kHz WAV files;
  `polish-measure`: integrated LUFS, LRA and true peak of a WAV with Polish's meter;
  `polish-features`: the assistant's measurements of a WAV as JSON
- `tools/calibrate_targets.py` — measures a folder of songs per genre and fits `targets.rs` rows
  (last run: `tools/calibration_2026-11-04_previews.jsonl`; earlier netlabel run: `calibration_2026-11-03*`)
- `tools/REAPER_REGRESSION.md` — host check through the REAPER MCP bridge, with results; `tools/regression_song.py`
  makes its test song and `tools/regression_renders.py` measures the renders
- `tools/third_party_licenses.py` — writes `THIRD_PARTY_LICENSES` from `cargo metadata`
- `tools/golden_matchering.py` — compares `polish-match` with Python Matchering 2.0.6 (see the script's header)
- `tools/capture_window.sh` and `tools/measure_margins.py` — screenshot one plugin window and check its
  14 pt margins (DESIGN.md "Margins")
- `crates/dsp/` (`polish-dsp`) — all signal processing, shared by every plugin (filters, de-esser, reverb
  engine, ADAA clipper, lo-fi voices, pedal circuits, chorus/flanger/phaser, gate, tape wobble, bypass,
  loudness, …); no plugin-framework dependency unless a plugin
  turns on its `params` feature
- `crates/ui/` (`polish-ui`) — the family look and plumbing: theme, yellow/green/pink scale, knobs, meters,
  spectrum graph, header, presets, undo/snapshots, window fitting, analysis thread
- `plugins/mastering/` (`polish-mastering`) — Polish Mastering plugin and standalone, editor, analysis thread
- `plugins/eq/` (`polish-eq`) — Polish EQ plugin and standalone; build input in `plugins/eq/RESEARCH.md`
- `plugins/distortion/` (`polish-distortion`) — Polish Distortion: `src/dsp/` amp, cabinets (circuits in `polish_dsp::circuits`),
  measurements; `RESEARCH.md` its build spec
- `plugins/reverb/` (`polish-reverb`) — Polish Reverb (its FDN engine and T30/C50 measurements are
  `polish_dsp::reverb`)
- `plugins/vocal/` (`polish-vocal`) — Polish Vocal: `src/dsp/` the chain (noise, dynamics, pitch, tone, space;
  reverb and de-esser from `polish_dsp`), `src/assistant.rs` listening rules, `src/presets.rs`
- `plugins/dynamics/` (`polish-dynamics`) — Polish Dynamics: `src/dsp/` transient shaper, compressor styles and the
  chain (gate in `polish_dsp::gate`); `src/assistant.rs` threshold rules, `src/presets.rs`
- `plugins/delay/` (`polish-delay`) — Polish Delay: `src/dsp/` time, ducking, engine (wobble and loop tone in `polish_dsp`)
  and the C50 / tail measurement; `src/presets.rs`
- `plugins/modulation/` (`polish-modulation`) — Polish Modulation: `src/dsp/` the chain and the wobble and mono
  measurements (phaser, comb and LFO in `polish_dsp::modulation`); `src/assistant.rs` wobble verdict, `src/presets.rs`
- `plugins/analyzer/` (`polish-analyzer`) — Polish Analyzer: `src/measure.rs` loudness, PSR, stereo,
  `src/tone.rs` tone vs genre targets, `src/verdict.rs` the plain-words rules, `src/reference_library.rs`
- `plugins/pitch/` (`polish-pitch`, in progress, not in the download) — Polish Pitch: `world/` the WORLD
  vocoder (modified BSD) built by `build.rs`, `src/world.rs` its wrapper, `src/capture.rs` capture mode,
  `src/take.rs` the take and its sidecar file, `src/import.rs` loading a WAV clip, `src/reaper.rs` REAPER's API (clips on the track, CLAP and VST3), `reaper/` the REAPER script
  that opens a clip in Pitch, `examples/engine_test.rs` the pitch-shift listening test
- `plugins/rig/` (`polish-rig`) — Polish Rig: `src/dsp/` the board (block order), `amps` (stages, networks,
  power and sag), `network` (tone stacks solved from part values), `cabinet`, `pedals`, `echo`, `spring`;
  `RESEARCH.md` every value and its source; `tools/fit_rig_cabinets.py` fits the speaker curves
- `vendor/baseview/` — patched windowing library (fixes an NVIDIA + Wayland crash, passes unused keys such as
  space on to the host; see its `POLISH_PATCH.md`)
- `vendor/nice-plug/` — patched plugin library (passes the VST3 host context on, so Polish Pitch can ask REAPER
  for its track; see its `POLISH_PATCH.md`)
- `xtask/` — bundler (`cargo xtask bundle`)
- `.github/workflows/` — `test.yml` runs `cargo test --workspace` on every push and pull request;
  both run `cargo audit`; `release.yml` builds the Linux download when a `v*` tag is pushed
- `DESIGN.md` — GUI design system (colours, type, knob spec); `crates/ui/assets/fonts/` — JetBrains Mono (OFL)
- `RESEARCH.md` — build spec; `PROJECT.md` — decisions; `PHASE2_PLAN.md` — Phase 2; `FAMILY_PLAN.md` — the
  plugin family

## Reference library

Analysed reference tracks are stored as small JSON files (no audio) in `~/.local/share/polish/references/`.
Delete a file there, or use the ✕ in the Match EQ panel, to remove a reference. Polish Analyzer reads and
imports into the same library.

## Polish Pitch takes

Polish Pitch records the take it edits into `~/.local/share/polish/pitch-takes/` (one 32-bit WAV per
capture); the project saves only the file's name and timeline position. If the file is gone, capture again.

## Presets

Your presets are JSON files in `~/.local/share/polish/presets/` (every parameter, versioned format).
Export/Import in the preset bar shares them as files. Polish EQ keeps its own in `~/.local/share/polish/eq/presets/`.
Polish Distortion keeps its own in
`~/.local/share/polish/distortion/presets/`; its impulse-response file is remembered by path in the project.
Polish Reverb keeps its own in `~/.local/share/polish/reverb/presets/`, Polish Vocal in
`~/.local/share/polish/vocal/presets/` (a learned noise profile is saved in the project, not as a preset),
Polish Dynamics in `~/.local/share/polish/dynamics/presets/`, Polish Delay in `~/.local/share/polish/delay/presets/`,
Polish Modulation in `~/.local/share/polish/modulation/presets/`, Polish Analyzer in `~/.local/share/polish/analyzer/presets/`.

## License

GPL-3.0-or-later (required by the Matchering port). Notices for the bundled font, the Rust crates and
other third-party work are in [THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES).
