# Polish — Linux plugin family

A family of native Linux plugins (CLAP + VST3 + standalone) in Rust; plan in FAMILY_PLAN.md. This file
records decisions for the family and for its first plugin, Polish Mastering, which is inspired by iZotope
Ozone 12's workflow. Built from scratch: no code or data from iZotope binaries.

## Tech stack
- Rust, `nice-plug` =0.4.2 (community successor of `nih-plug`, which is in maintenance mode; same API) → CLAP + VST3 plugin, plus standalone app (same engine)
- GUI: `egui` via `nice_plug_egui` (vizia rejected: Skia build, pinned third-party adapter)
- Linux windows are X11/XWayland only; host scaling is broken, so the in-plugin UI scale setting is required
- Reference matching: Rust port of Matchering's algorithm (v2.0.6 constants in RESEARCH.md)
- License: **GPL-3.0** (required by the Matchering port)
- Build spec: [RESEARCH.md](RESEARCH.md)
- Workspace: shared `crates/dsp` (polish-dsp) and `crates/ui` (polish-ui); one crate per plugin in
  `plugins/` (2026-11-04). Plugin IDs never change once released, so saved projects keep loading
- Test host: REAPER (driven via REAPER MCP bridge; user loads `reaper_mcp_bridge.lua`)

## Decisions (interview, 2026-11-03)

### Modules
- **Phase 1 (Tier 1):** Equalizer, Dynamic EQ, multiband Dynamics, Exciter, Imager, Match EQ (Matchering), Maximizer (lookahead, true peak)
- **Phase 2 (Tier 2):** Vintage Comp / EQ / Limiter / Tape; bass control, low-end focus, impact (transients); adaptive tonal balance, spectral shaper, resonance tamer
- **Skipped (Tier 3):** stem rebalance, stem EQ, unlimiter
- Use own module names, not iZotope trademarks (Clarity, Stabilizer, etc.)

### Assistant
- User picks the mode: **set-then-tweak** (macros: Loudness, Tone, Width, Punch), **suggest only**, or **fully automatic** (adaptive)
- Loudness targets: Streaming -14 LUFS, Loud/Club -8 LUFS, Match reference

### Reference matching
- One reference or several (averaged curve), both with an Amount slider (0–100%)
- Reference library: save analyzed references for reuse without the audio

### Workflow
- Level-matched bypass
- Reference playback toggle (loudness-matched)
- A/B/C/D snapshots
- Undo/redo history

### Meters
- LUFS (short-term, integrated) + true peak vs target
- Spectrum with reference overlay
- Gain reduction per module

### Presets
- Built-in: 2–3 per genre: Grunge, Country, Alternative rock/pop, Indie rock, Indie pop, Folk rock,
  Electronic/EDM, Hip-hop/Trap, Rock, Metal, Pop, Acoustic, Jazz, Singer-songwriter
- Save own presets, import/export preset files
- Built (slice 11): 37 presets — Clean + Loud per genre, plus Raw Tape, Wall, 808 Focus, Club and Natural
  where they fit; user presets in ~/.local/share/polish/presets (versioned JSON of all parameters)

### GUI
- Restyled 2026-11-03 after user references (ERA 5, RC-20, ShaperBox, Triad, BYOME, MXXX): knobs for main
  controls, one colour per module, JetBrains Mono, bold wordmark, ~15% bigger, thick chip borders — see DESIGN.md
- Dark theme, blue/teal accent (Ozone 12-like)
- Resizable, scaling 100/125/150/200%
- CPU quality switch: Eco / High / Render → built as Eco / High; offline renders always High (slice 12)

### Standalone app
- Drag in song + reference(s), export mastered WAV/FLAC → built as "Render file…" (file pickers, 24-bit
  WAV or FLAC), available in the plugin too

### Match EQ decisions (slice 8)
- Reference library: `~/.local/share/polish/references/*.json` (analysis only, never audio)
- Corrections clamped to ±12 dB; Tone/Width/Level amounts scale the correction in dB
- Level amount defaults to 0%: loudness is the maximizer's / assistant's job
- Learn listens to up to 30 s of the plugin input (minimum 5 s)

### Assistant decisions (slice 9)
- Modes shipped: "Set, then tweak" and "Suggest only" (shown as Apply and Suggest since 2026-11-25, the family words); fully automatic deferred (see WORKPLAN)
- Loud (-8 LUFS) targets switch a Transparent maximizer to Punchy (clean limiting can't reach club levels)
- EQ bells are broad (Q ≤ 2) and at least ½ octave apart; maximizer gain up to 24 dB
- Analyse listens to 30 s of the plugin input (minimum 5 s)

### Phase 2 decisions (2026-11-03)
- Two new stages: Spectral (one STFT after Match EQ) and Character (per sample, after Dynamics); see PHASE2_PLAN.md
- Spectral latency (2048 samples) is always reported, so module toggles never change plugin latency
- Five new panels group ten modules: Spectral, Vintage, Impact, Low End, Tape; default window 1180×830
- Tonal balance's "Auto" genre falls back to Pop (it has no analysis of its own)
- Genre targets: measured medians of 50 commercial streaming previews per genre (tools/calibrate_targets.py);
  presets use each genre's difference from the all-genre average, capped at ±3 dB

### Polish EQ decisions (2026-11-04)
- Biquads come from the shared `polish_dsp::biquad` (moved there 2026-11-25, bit-identical); the
  plugin keeps only its Butterworth cascades for the steep slopes
- Default mode zero latency; linear phase is a 2×2 FIR matrix (Mid/Side bands mix channels), latency
  taps/2 reported; dynamic bands play static in linear phase
- Assistant mode switch (user, 2026-11-04): Suggest (default, click to add) or Apply (adds the cuts when
  listening finishes, one undo step); saved with the project
- Bands start off; click the graph to add one (Pro-Q style)
- 2026-11-09 (user): band controls moved from a floating panel to a strip under the graph with a chip per
  band; a Graphic EQ type (31 third-octave sliders) next to Parametric, sharing the engine and linear phase
- 2026-11-30 (user OK): graphic slider IDs renamed `gain_N` → `ggain_N` (they clashed with the parametric
  bands' `gain_1`…`gain_8`); projects saved with the Graphic EQ open with flat sliders, parametric settings
  load as before

### Polish Distortion decisions (2026-11-04)
- Circuits are static curves + fitted filters (Yeh's method), not WDF/nodal solvers; 1st-order ADAA
- Signal level convention: 1.0 = 1 V at the pedal input
- Latency fixed at 71 samples (High 4× and Standard 2× padded to match); bounces always run High
- Output always level-matched: a worker thread measures the BS.1770 loudness change on −18 dBFS band-limited
  pink noise whenever settings change (wet trim, then a dry/wet-sum trim); no "auto level" switch
- Bass models distort only above the crossover (default 150 Hz); the clean low band is added back
- Presets store settings only; their level comes from the measured trim
- Built-in cabinets are one append-only table (`CABINETS`); the Cabinet parameter is an integer
  (0 Off, 1 Your IR, then the table), so adding a cabinet never moves saved projects' choices

### Polish Vocal decisions (2026-11-09)
- One stereo chain with linked detectors; noise reduction and the oversampler always run so the latency
  (2918 samples at 48 kHz with pitch correction's fixed delay, part 2) never changes; delay and reverb are parallel sends with levels in dB
- Noise reduction: decision-directed Wiener gain (cheaper than MMSE-STSA, same musical-noise behaviour per
  Cappé); one gain per bin for both channels; learned profile persisted in the project (`noise-profile`)
- Reverb engine: `polish_dsp::reverb`, shared with Polish Reverb (moved 2026-11-09)
- Presets' reverb levels are solved to C50 targets (+6 sung, +12 dry styles) like Polish Reverb's mixes
- Assistant compares against a speech spectrum (IEC 60268-16) and only corrects > 3 dB, by half, ≤ 3 dB
- RECORDING (user): 0 latency while tracking; presets and the assistant never change it

### Polish Vocal part 2 decisions (2026-11-22, Pierre approved the scope)
- Pitch correction: YIN detector + TD-PSOLA shifter written from the papers (no outside code, no new
  dependency); after breath control, before EQ; Natural (note centre) and Hard (instant) styles
- Fixed delay 2.5 × 1/65 Hz (1847 samples at 48 kHz) so the latency stays constant; RECORDING leaves pitch
  correction out (0 samples kept)
- Key and scale belong to the song: presets leave them alone (like the input gain); the assistant sets them

### Family decisions (2026-11-11 to 2026-11-19)
- Every plugin window fits any screen and desktop scaling (`polish_ui::window` caps the zoom); SCALE
  greys out sizes that don't fit
- Workflow the plugins assume (user): record the vocal dry, put Polish Vocal on the recorded track;
  RECORDING is only for hearing the processed voice while singing through input monitoring
- Vocal distortion belongs inside the Vocal strip (after compressor and de-esser, before delay and
  reverb); Telephone and Fuzz/crush are shared (`polish_dsp::lofi`) so Vocal and Distortion use one copy
- Ideas from This Is The Voice (github.com/pehadavid/ThisIsTheVoice, MIT, C++) are rebuilt in Rust,
  never ported, and credited in `plugins/vocal/RESEARCH.md` (Vocal part 1.5)
- Polish Vocal's new modules must add no latency (no look-ahead limiter; ADAA instead of oversampling)
- Compressor and Gate are one plugin, Polish Dynamics (compressor + gate + transient shaper), not two
  (user, 2026-11-19)

### Review fixes (2026-11-24, from `reviews/`, Pierre approved)
- Every plugin editor is a `polish_ui::editor::Editor<Body>`. It owns the window frame, toolbar (bypass,
  undo/redo, A–D), preset bar and spacing constants, and sets `Body::editor_open()`, so display spectra
  are skipped while the window is closed. `polish_ui::controls` holds `compact_slider` and `on_off`.
- Level-matched bypass for plugins with latency is `polish_dsp::bypass::DelayedLevelMatch` (0.4 s
  unweighted power match, computed in the audio path). Mastering's loudness compare is `LoudnessMatch`.
- Shared helpers: `polish_dsp::units` (dB, gain, one-pole), `polish_dsp::sanitize` (first line of every
  `process()`), `polish_dsp::test_signals` (feature `test-support`), `polish_dsp::reference_library`
  (feature `reference-library`; names with `/`, `\` or `..` are refused).
- Every plugin's `params.rs` has `settings()` and `apply()`; one test per plugin checks that each factory
  preset round-trips.
- Denormals are flushed by nih-plug's `unsafe_flush_denormals` feature in every plugin.
- Files from disk or saved state are checked on load: IR sample rate 8–768 kHz and at most 2 s read,
  spectrum vectors of exactly `SPECTRUM_BINS`, A–D slot clamped.
- The halfband oversampler is polyphase. Distortion High is 4× below 88.2 kHz and 2× from 88.2 kHz.
- New commits use the GitHub noreply address; the Gmail address is not kept in the history.

### Polish Rig decisions (2026-11-26, overnight; Pierre: "Everything without my approval")
- IDs: package `polish-rig`, `CLAP_ID` `audio.polish.rig`, `VST3_CLASS_ID` `*b"PolishRigBoard01"`; presets in
  `~/.local/share/polish/rig/presets/`. Stereo and mono layouts.
- Block order is 16 non-automatable position parameters, so presets, undo and A/B/C/D include it.
- Distorting blocks (overdrive, drive, amp) run at 2× with a 47-tap halfband each (23 samples), always, so the
  latency is 69 samples in any order and with any block off.
- Tone stacks and coupling networks are solved from part values by nodal analysis (`dsp::network`), not
  hand-derived per amp.
- Colours by job: tone turquoise, colour mustard, level pink, time and space purple #9B6BE0 (Rig only).
- No assistant: presets by sound, as Reverb and Distortion.
- Rig makes no plugin obsolete (Pierre, 2026-11-27): Distortion keeps its Guitar mode beside its bass and
  vocal modes; Modulation, Delay and Reverb stay the general-purpose versions for any source.

## Open questions
- Genre targets come from 30 s MP3 previews (mostly choruses); a full-length lossless rerun would confirm
  them. Assistant thresholds are still design guesses
- Polish Vocal: a tone target measured on finished vocal stems (planned later, FAMILY_PLAN)
- LSP Plugins license unchecked: borrow ideas only, no code, until verified
