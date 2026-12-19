# Polish plugin family — plan

"Polish" is a family of GPL-3.0 Rust audio plugins (CLAP, VST3, standalone) for Linux, built for a DIY
musician who is not a sound engineer. The mastering plugin is **Polish Mastering**. Repo:
github.com/friction888/polish (one repo for the whole family).

Read this file, [DESIGN.md](DESIGN.md) and [LESSONS.md](LESSONS.md) before working on any plugin.

## Rules for every plugin (and every agent)
1. **Research first.** Before writing DSP, search audio research papers on the plugin (AES Journal and
   Convention, DAFx, ICASSP, JASA, ISMIR, circuit-modelling theses; Queen Mary C4DM, Stanford CCRMA,
   Aalto, Yeh, Välimäki, Zölzer, Reiss). Save notes to `research_notes/<Plugin>/` and a dense summary to
   `plugins/<plugin>/RESEARCH.md`: defaults, safe ranges, objective "working / overdone" metrics, sources.
   Research notes are build input for the agent, not reading for the user.
2. **Tuned by measurement, not by ear.** The user cannot judge settings by listening. Every default,
   preset and assistant rule needs a cited source or a measurement (a test, a script in `tools/`).
3. **Assistant or presets in every plugin.** Presets at minimum; an assistant (analyse → suggest) where the
   plugin has a "right amount" that can be measured (EQ, Compressor, Vocal chain, Mix analyzer).
4. **Family look.** Follow DESIGN.md "Family" section: yellow/green/pink accents, shared header, shared
   meters and spectrum. Reuse `polish-ui` widgets; never restyle them per plugin.
5. **Reuse before writing.** Use `polish-dsp` / `polish-ui` (and Polish Mastering's modules) when they fit.
6. **Shared crates belong to the main session.** A plugin session that needs a change in `crates/`
   or `vendor/` writes the request into its report and waits; it does not edit them.
7. **No trademarks on screen.** Model circuits by behaviour; use the Polish names below. No third-party
   code without a checked, compatible licence. Never use or reverse-engineer the Ozone installer.
8. **Tests.** Each DSP block gets one small test that fails if it breaks (sine in, measure out). Distortion
   stages also report `distortion::multitone_percent`. Latency is fixed and always reported.
9. **Fits any screen.** Use the shared `header` and `DEFAULT_WINDOW_SIZE` as the layout size (DESIGN.md
   "Window"); check with `POLISH_SCREEN=1366x768@1` and `1920x1080@1.5`, plus once in REAPER.
10. **Git.** Own worktree and branch per plugin; stage only your files; commit after each slice with the
    user's OK; never push or merge — the main session merges after the user approves.

## Repo layout
```
crates/dsp/           polish-dsp: every DSP module (filters, EQ, dynamics, saturation, oversampling,
                      loudness + true peak, spectrum, distortion measure, Mastering's assistant)
crates/ui/            polish-ui: theme, family scale, fonts, knobs, widgets, meters, spectrum graph,
                      header, undo/redo + A/B/C/D snapshots
plugins/mastering/    polish-mastering: Polish Mastering
plugins/distortion/   Polish Distortion
plugins/eq/           Polish EQ
plugins/<name>/       one folder per plugin, own crate, own CLAP/VST3/standalone
polish-cli/, tools/, vendor/baseview/, xtask/
```
- A new plugin is `plugins/<name>/` with package `polish-<name>`, depending on `polish-dsp` and
  `polish-ui`; bundle with `cargo xtask bundle polish-<name> --release`.
- Each plugin needs its own `CLAP_ID` (`audio.polish.<name>`) and a unique 16-byte `VST3_CLASS_ID`.
- User data goes in `~/.local/share/polish/<name>/` (Mastering keeps its existing
  `~/.local/share/polish/presets` and `references` so nobody loses saved presets).
- Shared on request of the first plugins (2026-11-04): `polish_dsp::filters` (bilinear analog
  prototypes, RBJ shapes, cascades, LR4, delay), `polish_ui::presets` (one preset bar for every plugin),
  `cargo xtask bundle` works from worktrees.
- Shared after Reverb (2026-11-09): `polish_ui::analysis` (rings, thread, side meters, settle watcher; all
  four plugins use it), `polish_dsp::bypass::LevelMatch` (level-matched bypass; delay the dry signal first
  if the plugin has latency), `polish_dsp::filters::FractionalDelay` (cubic-interpolated delay line).
- Shared after Vocal (2026-11-09): `polish_dsp::deesser` (Vocal's fixed de-esser; Distortion uses it too,
  which fixes its late reaction after loud vowels), `polish_dsp::reverb` (the FDN engine and its
  measurements, used by Reverb and Vocal; `Space` derives nice-plug's `Enum` only with polish-dsp's
  `params` feature, so the crate stays framework-free on its own).
- Shared for Vocal part 1.5 (2026-11-19): `polish_dsp::shaper` (ADAA clipping curves, zero latency) and
  `polish_dsp::lofi` (Telephone and Fuzz/crush voices), moved out of Polish Distortion.
- Shared for Rig (2026-11-26): `polish_dsp::circuits` (Distortion's pedal circuits and `Model`),
  `polish_dsp::modulation` (lfo, comb, phaser), `polish_dsp::gate`, `polish_dsp::wobble`, `polish_dsp::loop_tone`,
  `Filter::IDENTITY`, `polish_dsp::impulse` (Distortion's IR loader).
- Share when another plugin needs it: EQ's band designer (`plugins/eq/src/filters.rs`, needs its
  nice-plug `Enum` derives split from the DSP first), Distortion's 4× oversampler, EQ's band handles.
- ponytail: Mastering-only DSP (assistant, presets, Matchering) still sits in `polish-dsp`; move it into
  the mastering plugin if compile times or confusion make that worth it.

## Order
| # | Plugin | Status | Reuse from Mastering |
|---|---|---|---|
| 0 | Restructure + shared crates | ✅ 2026-11-04 | — |
| 0b | Shared header, spectrum view (in/out), meters, widgets, undo/snapshots into `crates/ui` | ✅ 2026-11-04 | Mastering's header, spectrum, meters |
| 1 | Polish Distortion | ✅ built 2026-11-04; renders cleanly in REAPER 2026-11-25 | tape/tube/exciter saturation, oversampler, distortion check |
| 1 | Polish EQ | ✅ built 2026-11-04 (band strip + 31-band graphic EQ 2026-11-09); renders cleanly in REAPER 2026-11-25 | 8-band EQ, dynamic EQ, curve editor, spectrum |
| 2 | Polish Dynamics (compressor + gate + transient shaper, one plugin; user 2026-11-19) | ✅ merged 2026-11-21; renders cleanly in REAPER 2026-11-25 | Dynamics, Vintage comp, Impact (differential envelope) |
| 2 | Polish Vocal | ✅ parts 1, 1.5 and 2 (pitch correction) merged; renders cleanly in REAPER 2026-11-25 | EQ, compressor, de-esser (dynamic EQ), saturation |
| 3 | Polish Delay | ✅ merged 2026-11-22; renders cleanly in REAPER 2026-11-25 | filters, shaper, FractionalDelay, Vocal's ducker |
| 4 | Polish Modulation (chorus/flanger/phaser) | ✅ merged 2026-11-22; renders cleanly in REAPER 2026-11-25 | filters, fractional delay, correlation |
| 4 | Polish Analyzer | ✅ merged 2026-11-22; bit-identical pass-through in REAPER 2026-11-25 | meters, spectrum, loudness, genre targets, reference library |
| 5 | Polish Reverb | ✅ built 2026-11-09; renders cleanly in REAPER 2026-11-25 | GUI only; new DSP |
| 6 | Polish Rig | 🟡 built 2026-11-26 on claude/polish-rig-991722; not merged, no REAPER check yet | Distortion's circuits, Modulation, gate, Delay's tape parts, reverb |
Plugins with the same number may run in parallel sessions. ✅ means built, merged and rendering cleanly in
REAPER; the hands-on GUI checks in REAPER are still Pierre's (WORKPLAN "Next").

## Polish Distortion
Distortion for guitar, bass and vocals, followed by an amp and speaker-cabinet stage.
- **Guitar circuits:** Chief (Boss DS-1), Mice (Pro Co RAT 2), Yellow Drive (MXR Distortion+),
  Tube Louder (Ibanez Tube Screamer), Big Quilt (EHX Big Muff).
- **Bass circuits:** Grit Box (Tech 21 SansAmp Bass Driver), Obsidian (Darkglass B7K), Big Pillow
  (EHX Bass Big Muff), Cramped (Ampeg SVT drive), Mice Bass (RAT on bass). Every bass model has a clean
  low-end blend (crossover + dry low band) so the bass keeps its weight.
- **Vocal modes:** Warm tube, Tape, Telephone (band-limited lo-fi), Fuzz/crush. A de-esser runs before the
  distortion so sibilance doesn't turn harsh.
- **Amp + cab stage:** a few simple amp voicings and cabinets, plus loading the user's own impulse response
  (IR) file. Can be switched off for users who run their own amp sim. Expand later.
- Oversampling (at least 2×, 4× in High quality), input/output level, mix, tone.
- Presets per source (guitar / bass / vocal) and per genre; output level-matched for honest A/B.
- Before/after spectrum (shared family part).

### Build plan (2026-11-04; numbers and sources in `plugins/distortion/RESEARCH.md`)
**Chain:** Input → [vocal: de-esser] → [bass: LR4 split, low band delayed] → upsample (2×/4×) →
circuit (pre filters → ADAA clipper(s) → post/tone) → amp (gain → tube curve → Bassman tone stack)
→ downsample → [bass: + clean low × Blend] → cabinet (filters or user IR) → Level → Mix with delayed
dry → level-matched bypass.
**Modules:** `filters` (one-pole, biquad, bilinear 2nd/3rd order), `shaper` (4 ADAA curves),
`circuits` (5 guitar, 5 bass, 4 vocal), `deesser`, `amp`, `cabinet` (+ IR loader), `engine`
(oversampling, crossover, mix), `presets`, plugin + GUI.
**Parameters (defaults):** Input 0 dB · Source Guitar · Model per source (Tube Louder / Grit Box /
Warm tube) · Drive 0.5 · Tone 0.5 · Level 0 dB · Mix 100 % · Blend 100 % · Crossover 150 Hz ·
De-ess 0.5 · Amp on, Clean, gain/bass/mid/treble 0.5 · Cabinet Closed 4x12 · Quality High (4×).
**Tests:** one per block (filter corner, curve + antiderivative, ADAA alias drop, each circuit's
gain/corner, Bassman stack vs Yeh's shape, cab responses vs measured points, de-esser reduces only
sibilance, crossover blend keeps 50 Hz clean, IR identity, latency = 71 in both qualities), the
multitone % per model at defaults, presets level-matched within ±1.5 LU.
**Latency:** 71 samples, constant.
**User answers (2026-11-04):** drive bands, the −18 dBFS level-match reference, guitar starting with amp +
Closed 4x12, and the Open 1x12 estimate are accepted as built.
**Later:** More cabinets, each from a published measurement or a user-owned IR; the cabinet list is built
to grow (one entry in `CABINETS`, `plugins/distortion/src/dsp/cabinet.rs`; append only).

## Polish EQ
A mixing EQ for single tracks; same family look; inspiration: FabFilter Pro-Q 2 (look and ease of use).
- Up to **12 bands**; click on the graph to add, drag to move, scroll for Q, double-click to remove.
- Band types: bell, low/high shelf, low/high cut (6–96 dB/oct), notch, band-pass, tilt.
- Per band: **Stereo / Left / Right / Mid / Side**, and **dynamic mode** (threshold, range).
- **Linear-phase mode** besides zero-latency (latency reported when on).
- **Spectrum behind the bands:** two grey shades, input (before EQ) and output (after EQ).
- **External spectrum:** show another track's spectrum (sidechain input) to spot clashes.
- Band colours follow the family frequency scale (DESIGN.md); selected band shows a translucent filled
  curve like Pro-Q's, in its band colour.
- Band strip under the graph (was a floating panel): a chip per band, then type, slope, FREQ / GAIN / Q,
  stereo mode, dynamic.
- Presets (per instrument) and an assistant that suggests cuts for resonances and masking, using the
  research rules already in Polish Mastering.

### Polish EQ — build spec (2026-11-04, numbers in `plugins/eq/RESEARCH.md`)
- **IDs:** package `polish-eq`, `CLAP_ID` `audio.polish.eq`, `VST3_CLASS_ID` `b"PolishEqualizer1"`. User
  presets in `~/.local/share/polish/eq/presets/`.
- **I/O:** stereo in/out plus a stereo sidechain input (external spectrum, masking assistant).
- **Modules (`plugins/eq/src`):** `filters` (biquad sections, band designs, Butterworth cascades),
  `band_processor` (zero-latency cascade with stereo placement and dynamic bands), `linear_phase`
  (2×2 matrix of FIR kernels from the summed zero-phase response, crossfaded swaps), `analysis`
  (in/out/sidechain spectra and meters off the audio thread), `assistant` (resonance + masking rules),
  `presets`, `editor` (graph, floating band panel, header, meters).
- **Per band (12):** on (default off), type, frequency 20 Hz–20 kHz, gain ±24 dB (step 0.1), Q 0.1–30
  (default 1), slope 6/12/18/24/36/48/72/96 dB/oct (cuts), placement Stereo/Left/Right/Mid/Side,
  dynamic on/off, threshold −60…0 dB (default −30), range ±24 dB (default −6).
- **Global:** processing mode Zero latency (default) / Linear phase, output gain ±24 dB, assistant mode
  Suggest (default: shows the cuts, one click each or Apply all) / Apply (adds the cuts as bands as soon
  as listening finishes; one undo step). The mode is a parameter, so it is saved with the project.
- **Types:** bell, low/high shelf, low/high cut (Butterworth cascade, −3 dB at the corner), notch,
  band-pass, tilt (high shelf around the corner with −½ gain broadband, so the corner stays at 0 dB).
- **Linear phase:** taps 16384/32768/65536 by rate, latency taps/2 reported; dynamic bands play at their
  static gain in this mode (shown in the panel).
- **Graph:** ±18 dB scale, input/output spectrum shades, sidechain outline, summed curve, band curves in
  family-scale colours, selected band filled; click empty space to add a bell, drag, scroll for Q,
  double-click a handle to remove, right panel meters. Window 1120×760 (fits REAPER at 125 %).
- **EQ type (2026-11-09, user):** Parametric (default) or Graphic, a saved parameter. Graphic = 31
  third-octave sliders ±12 dB, bell gains solved so the curve follows the sliders (< 1 dB, Liski &
  Välimäki 2017); dragging across the graph paints the sliders; FLAT resets. Both EQs keep their
  settings; only the chosen one plays. The assistant works on the parametric bands only.
- **Band strip (2026-11-09, user):** the selected band's controls sit in a section under the graph,
  headed by a chip for every placed band (number, type, frequency, band colour); click a chip or a handle
  to choose a band.
- **Tests:** graphic response within 1 dB of the sliders on all-up, zigzag and ±12 dB blocks at
  44.1/48/96 kHz; each type's gain at the probe frequency (sine in, RMS out) matches the drawn curve; cut slope
  per octave; Left/Right/Mid/Side touch only their channel; dynamic band cuts loud and leaves quiet;
  linear-phase output equals the drawn magnitude and arrives exactly `latency` samples late; assistant
  finds a planted resonance and a planted clash, and ignores a moving melody; Apply mode adds every
  suggestion into free bands, Suggest mode adds none.
- **Accepted by the user (2026-11-04):** clash margin 6 dB / cap 3 dB, resonance cut 0.19 × prominence,
  presets clean-up only (high-pass, vocal de-esser), linear phase latency ~0.17 s at 48 kHz.

## Polish Reverb
Algorithmic reverb for single tracks and the mix: Room, Plate, Hall. Numbers and sources in
`plugins/reverb/RESEARCH.md`.

### Build spec (2026-11-09)
- **IDs:** package `polish-reverb`, `CLAP_ID` `audio.polish.reverb`, `VST3_CLASS_ID` `b"PolishReverbFdn1"`.
  User presets in `~/.local/share/polish/reverb/presets/`.
- **Chain:** mono sum → pre-delay → 4 input-diffusion allpasses (Dattorro) → 16-line FDN (Hadamard,
  modulated cubic delays, per-line damping shelf, Jot's RT60 gains) + early reflections (Room, Hall) →
  low cut, high cut → width → equal-power mix with the dry input → level-matched bypass.
- **Spaces:** one network, three delay sets: Room 8–30 ms lines + 3–35 ms ERs; Plate 10–40 ms lines, no
  ERs; Hall 25–90 ms lines + 8–90 ms ERs. Size scales all lengths ×0.5–1.5; it never changes the decay.
- **Parameters (defaults):** Space Hall · Pre-delay 20 ms (0–250) · Decay 1.8 s (0.2–12) · Damping 30 %
  · Size 50 % · Low cut 150 Hz (20–1000) · High cut 8 kHz (1–20 k) · Width 100 % · Mix 20 %.
- **Readouts:** C50 clarity of the plugin's own impulse response with a verdict (subtle / clear /
  spacious / washed out), a decay picture (pre-delay gap, low and high decay lines to −60 dB), in/out
  spectrum, in/out meters.
- **Presets:** per source (vocal, drums, guitar, keys, mix bus) and per space; Mix chosen per preset by
  its measured C50.
- **Tests:** measured T30 within ±10 % of Decay for each space; damping shortens the 8 kHz decay to the
  set ratio; stable and finite after 30 s at Decay 12 s; pre-delay delays the first wet sample exactly;
  low/high cut attenuate out-of-band sines; Width 0 gives a mono wet signal; Mix 0 passes the dry signal
  untouched; wet noise power within ±3 dB across decays; preset C50 bands. Latency 0.
- **Accepted by the user (2026-11-09):** clarity bands (subtle ≥ +10 / clear +3…+10 / spacious 0…+3 /
  washed out < 0 dB C50) and preset targets (+6 most, +2 ambient and large spaces, +12 mix bus).

## Polish Vocal
One plugin that takes a raw vocal to a finished one. Part 1 (2026-11-09): everything except pitch
correction (part 2). Numbers and sources in `plugins/vocal/RESEARCH.md`.

### Build spec (2026-11-09)
- **IDs:** package `polish-vocal`, `CLAP_ID` `audio.polish.vocal`, `VST3_CLASS_ID` `b"PolishVocalStrp1"`.
  User presets in `~/.local/share/polish/vocal/presets/`.
- **Chain:** noise reduction (STFT Wiener gain, decision-directed SNR; adaptive minimum-statistics or
  learned noise profile) → gate → breath control → high-pass + body/presence/air EQ → compressor →
  de-esser → saturation (Tube/Tape, 2× oversampled) → doubler (2 modulated voices) → delay send (tempo
  sync) ∥ reverb send (Polish Reverb's FDN) → output gain → level-matched bypass (dry delayed by the latency).
- **Every module** has an On switch; defaults in RESEARCH.md (EQ, compressor, de-esser, reverb on).
- **Latency:** NR frame (1024 @ 44.1/48 kHz, 2048 @ 88.2/96 kHz) + 47 = 1071 samples at 48 kHz, constant.
  **RECORDING switch (user, 2026-11-09):** 0 samples for tracking (no noise reduction, saturation without
  oversampling); the latency is reported again when it flips and shown in the GUI with a tracking hint.
- **GUI:** shared header (preset bar), toolbar (bypass, assistant, A–D, undo), spectrum with input/output
  shades, module strip of 10 chips in signal order (5 × 2, each with its own activity bar), the selected
  module's card with knobs, the assistant card under it, in/out level meters. Window 1100×780.
- **Assistant:** LISTEN gathers ≥ 8 s; Suggest (default) lists the changes with APPLY; Apply sets them
  as soon as it has listened. Mode is a saved parameter.
- **Presets:** genre leads (pop, rock, hip-hop, R&B, country, indie/folk, metal, jazz) and roles (backing
  / choir, doubles, rap, spoken word, podcast); reverb level solved per preset to C50 +6 dB (sung) or
  +12 dB (rap, spoken word, hip-hop), Polish Reverb's accepted targets.
- **Shared-crate requests:** Reverb's FDN engine into `polish_dsp` (Vocal has a `ponytail:` copy in
  `plugins/vocal/src/dsp/reverb.rs`); Distortion's de-esser has the slow-detector bug fixed in Vocal's.
- **Tests:** NR lowers a steady noise floor by ≈ Amount and keeps a tone (±1 dB); minimum statistics
  tracks a noise floor within 3 dB; gate closes on silence and opens on voice; breath control lowers a
  quiet noise burst and leaves the vowel; high-pass corner; compressor GR; de-esser cuts 7 kHz bursts and
  leaves 300 Hz; saturation multitone % per style; doubler stays bounded; delay lands on the beat; reverb
  and the whole chain stay finite; presets in the multitone and clarity bands; latency = report.
- **User answers (2026-11-09):** compressor target spread 6 dB, presets and the breath rule accepted.
- **Later:** a tone target measured on finished, mixed vocal stems to replace the speech spectrum the
  assistant compares with (user: yes, not now).
- **Part 1.5 (2026-11-19, ideas from This Is The Voice, MIT, rebuilt):** Duck (delay −10 / reverb −6 dB
  while singing, default 50 %, lets go within 0.4 s of a phrase: user), Voice register Male / Neutral / Female (sets high-pass, body, presence,
  de-esser; the assistant picks it from the lowest notes), Dynamic air (air shelf follows the de-esser),
  COMPRESS macro (parallel + serial + −2 dBFS limiter without look-ahead, level kept on an
  Auto-Levelled voice; a hint suggests Auto Level when the voice is > 3 dB off −18 dBFS: user), Auto Level (Input to
  −18 dBFS RMS, RESTORE), Saturate modes Telephone and Fuzz/crush (`polish_dsp::lofi`), presets
  level-matched (±1.5 LU), the standard synthetic test voice and before/after graphs in
  `plugins/vocal/measurements/`. No latency added (tested per module). Numbers: RESEARCH.md "Part 1.5".
- **Part 2 (2026-11-22, scope approved by Pierre; numbers: RESEARCH.md "Part 2"):** pitch correction.
  - **Chain:** … breath control → **Pitch** → EQ … (detection works on the cleaned voice, before the
    doubler and echoes). Module strip 6 + 5 chips.
  - **DSP:** YIN detector (threshold 0.15, 65–1100 Hz, window 2 × 1/65 Hz, hop 256, voiced above
    −50 dBFS RMS) running on the input D samples ahead of the shifter (look-ahead for free); TD-PSOLA
    shifter (2-period Hann grains on pitch marks, re-spaced at the target period), formants kept.
    Unvoiced audio passes through the same fixed delay.
  - **Parameters:** On (off), Key C…B (C), Scale Chromatic / Major / Minor (Chromatic), Style Natural /
    Hard (Natural), Speed 0–200 ms (20 ms; Natural only). Natural corrects the note centre (pitch
    low-passed ≈ 3 Hz) so vibrato stays; Hard corrects the instantaneous pitch at once.
  - **Latency:** mixing 1071 + D, D = 2.5 × the longest period (1847 samples at 48 kHz) → 2918 (60.8 ms),
    constant. RECORDING stays 0: pitch correction is left out, with a hint on the card.
  - **GUI:** Pitch chip, card with KEY, STYLE, SCALE, SPEED, CORRECTION readout (average |cents|, WARN
    > 50 "check key") and a 4 s pitch graph beside them (input grey, output green, scale-note lines).
    Window unchanged; the spectrum went 88 → 64 pt so the assistant's extra key line fits.
  - **Assistant:** LISTEN builds a duration-weighted pitch-class histogram, Krumhansl–Kessler key
    finding; sets Key + Scale when the best correlation is clear, else Chromatic.
  - **Presets:** Pitch off everywhere; new "Hard tune" preset (Hard, Chromatic).
  - **Tests:** sine detected within 1 cent; detuned tone corrected to within ±5 cents; Natural keeps
    80–120 % of a vibrato, Hard < 10 %; formants (spectral envelope peak) move < 1 %; latency = report in
    both states; bypass lines up (within ½ period); key finder names the key of a scale melody; the
    assistant finds the key of a sung tune and leaves a glide Chromatic.

## Polish Dynamics
Compressor, gate and drum transient shaper in one plugin (user 2026-11-19). Numbers and sources in
`plugins/dynamics/RESEARCH.md`.

### Build spec (2026-11-19)
- **IDs:** package `polish-dynamics`, `CLAP_ID` `audio.polish.dynamics`, `VST3_CLASS_ID`
  `*b"PolishDynamics01"`. User presets in `~/.local/share/polish/dynamics/presets/`.
- **I/O:** stereo in/out + stereo sidechain input (gate key, compressor ducking).
- **Chain:** 2 ms look-ahead delay → Gate (its key reads the undelayed signal) → Transient shaper →
  Compressor → Output → level-matched bypass (dry delayed by the latency).
- **Modules (`plugins/dynamics/src/dsp`):** `gate` (peak key, hysteresis 4 dB, hold, key HP/LP),
  `shaper` (attack + sustain differential envelopes), `compressor` (`polish_dsp::compressor` core; styles
  Clean / Opto / Vari-mu / FET; auto makeup; mix; SC high-pass), `mod` (chain, look-ahead, latency).
  Plus `params`, `presets`, `assistant`, `analysis`, `editor`.
- **Parameters (defaults):** Gate off · threshold −40 dBFS · range 40 dB · attack 0.5 ms · hold 50 ms ·
  release 150 ms · key HP 20 Hz / LP 20 kHz · key Internal. Shaper off · attack 0 dB · sustain 0 dB
  (±12) · output 0 dB. Compressor on · Clean · threshold −20 dBFS · ratio 3:1 · attack 10 ms · release
  150 ms · makeup 0 dB · auto makeup on · mix 100 % · sidechain Internal · SC high-pass 20 Hz. Output 0 dB.
- **Latency:** round(2 ms × rate) (96 samples at 48 kHz), constant, reported.
- **Assistant:** LISTEN ≥ 8 s → gate threshold (between bleed and hit peaks) and compressor threshold
  for a target average GR by Source (vocal 4 / drums 6 / bass 4 / instrument 3 / bus 2 dB); Suggest or
  Apply. Shaper: presets only (no measurable right amount).
- **GUI:** shared header; gain-reduction history graph (input level, output level, GR, threshold line)
  with the transfer curve beside it; three module cards GATE · TRANSIENT · COMPRESSOR with On switches;
  in/out meters on the right. Window 1180×780 (Mastering's width: three cards and the meters need it).
- **Tests:** see RESEARCH.md "Tests" (static curve per style, opto memory, vari-mu ratio, FET colour,
  auto makeup, sidechain ducking, gate open/close/hold/chatter/hit peak, shaper attack/sustain,
  latency at 44.1/48/96 kHz, presets level-matched).
- **User answers (2026-11-19):** all seven accepted as recommended: chain Gate → Transient → Compressor;
  fixed 2 ms look-ahead, always reported; Ratio/Attack/Release work in every style; auto makeup on and
  loudness-matched; assistant sets the compressor and gate thresholds (shaper: presets only); shaper ±12 dB;
  sidechain high-pass off by default, 90 Hz in bus presets.
- **Debug:** `POLISH_DYNAMICS_DEMO=1` opens with a frozen level history and an assistant suggestion.

## Polish Delay
Tempo-synced echo with ping-pong, tape wobble, filters and drive in the feedback loop, and ducking.
Numbers and sources in `plugins/delay/RESEARCH.md`.

### Build spec (2026-11-21)
- **IDs:** package `polish-delay`, `CLAP_ID` `audio.polish.delay`, `VST3_CLASS_ID` `*b"PolishDelayEcho1"`.
  User presets in `~/.local/share/polish/delay/presets/`.
- **I/O:** stereo in/out. Ducking reads the plugin's own input (no sidechain).
- **Chain:** input → duck follower → delay line(s) → loop: low cut → high cut → drive → × feedback
  (crossed when ping-pong) → back into the line; echoes × Echo level × duck dip → + dry (Insert) or alone
  (Send) → level-matched bypass.
- **Modules (`plugins/delay/src/dsp`):** `line` (time, sync, glide, wobble, ping-pong; uses
  `polish_dsp::filters::FractionalDelay`), `loop_tone` (low cut, high cut, drive via `polish_dsp::shaper`),
  `wobble` (wow + flutter LFOs), `duck` (Vocal's ducker with a threshold), `measure` (C50, tail),
  `mod` (engine). Plus `params`, `presets`, `analysis`, `editor`.
- **Parameters (defaults):** Sync on · Note 1/4 · Feel straight · Time 300 ms (1 ms–4 s) · Feedback 25 %
  (0–95) · Ping-pong off · Width 100 % · Low cut 200 Hz · High cut 4.5 kHz · Drive 0 % · Wobble 0 % ·
  Duck 0 % · Duck threshold −30 dBFS · Echo level solved to the C50 target · Mode Insert.
- **Latency:** 0 samples, reported and tested.
- **Assistant:** C50 clarity of the current settings with a verdict (Reverb's bands), tail length in
  bars, FIT LEVEL sets Echo level to the C50 target.
- **GUI:** shared header and preset bar; an echo picture (dry and each repeat as bars on a time axis,
  L/R for ping-pong, the 50 ms clarity line, the duck dip); cards TIME → TONE → TAPE → DUCK with
  `chain_arrows`; assistant card with the clarity verdict and FIT LEVEL; in/out meters on the right.
- **Tests:** RESEARCH.md "Tests" (time per note value, feedback ratio, stability, filters per pass,
  drive multitone %, wobble pitch deviation, ping-pong sides, duck dip and release, Send/Insert, latency,
  presets on their C50 target).
- **User answers (2026-11-21):** all eight accepted as recommended: C50 as the measure of "how much echo"
  with Reverb's bands; FIT LEVEL and presets aim at C50 +10 dB (top of "clear", leaves room for a reverb; built as +9.5 dB so a
  fitted level never reads "subtle");
  filters, drive and wobble inside the loop; Wobble 0–100 % = 0–2 % peak pitch swing; Vocal's ducker
  plus a threshold, default 0 %; INSERT / SEND switch; the mock-up layout; clean defaults, tape in presets.

## Polish Modulation
Chorus, flanger and phaser in one plugin. Numbers and sources in `plugins/modulation/RESEARCH.md`.

### Build spec (2026-11-21)
- **IDs:** package `polish-modulation`, `CLAP_ID` `audio.polish.modulation`, `VST3_CLASS_ID`
  `*b"PolishModulate01"`. User presets in `~/.local/share/polish/modulation/presets/`.
- **Chain:** Phaser → Flanger → Chorus → Output → level-matched bypass. Each module has an On switch
  (Chorus on, the others off). Equal-power dry/wet mix per module. Stereo in/out; the right channel's
  LFO runs Spread degrees after the left.
- **Modules (`plugins/modulation/src/dsp`):** `lfo` (sine, phase per channel), `chorus` (one cubic-
  interpolated voice per channel on `polish_dsp::filters::FractionalDelay`), `flanger` (feed-forward +
  feedback comb on the same delay), `phaser` (4/6/8 first-order allpasses swept in octaves, feedback),
  `measure` (wobble in cents, correlation and mono loss on pink noise), `mod` (chain, latency).
  Plus `params`, `presets`, `assistant`, `analysis`, `editor`.
- **Parameters (defaults):** Phaser off · rate 0.78 Hz · centre 670 Hz · depth 2 oct · feedback 0 % ·
  stages 4 · spread 90° · mix 50 %. Flanger off · rate 0.2 Hz · delay 1 ms · depth 7.4 ms · feedback −71 %
  · spread 0° · mix 50 %. Chorus on · rate 0.5 Hz · delay 7 ms · depth 1.47 ms · spread 90° · mix 39 %.
  Output 0 dB. Each default wobbles ±8 ¢ at 440 Hz (RESEARCH.md "Default rule").
- **Latency:** 0 samples, fixed, reported (no look-ahead, no through-zero flanging).
- **Assistant:** WOBBLE (± cents at 440 Hz, bands subtle / clear / wide / seasick) and MONO (correlation,
  mono loss on pink noise, measured when the knobs settle); APPLY lowers the widest module's Depth to 15 ¢.
- **GUI:** shared header; toolbar (bypass, mint assistant group, COMPARE A–D, undo/redo); response graph
  (summed dry/wet curve at the live LFO position over the in/out spectrum); three module cards PHASER →
  FLANGER → CHORUS joined by `chain_arrows`; in/out `peak_meters` and Output on the right. Window
  1210×780 (Dynamics' size: three 3-knob cards and the meters).
- **Tests:** RESEARCH.md "Tests" (chorus pitch, flanger and phaser notches, mix 0 identity, spread,
  latency, wobble readout, preset levels and bands).
- **User answers (2026-11-21):** all seven accepted as recommended: three cards with On switches (not a
  mode switch); order Phaser → Flanger → Chorus; defaults at ±8 ¢; wobble bands 5 / 15 / 25 ¢ with APPLY
  to 15 ¢; mono readout red only below 0 correlation; latency 0, no through-zero; card strips show the
  wobble amount on the family scale.
- **Built (2026-11-21):** as specified, except the phaser's default rate is 0.78 Hz (0.75 measured 7.7 ¢,
  the readout and the test now agree at 8.0 ¢) and Spread is a knob (a slider row pushed the cards past
  the window). Debug: `POLISH_MODULATION_DEMO=1` opens with every module on and worst-case readouts.

## Polish Analyzer
Says in plain words whether a mix or master is where it should be: loudness, dynamics, mono safety and
tone against Polish's genre targets (or a reference). Passes audio through untouched. Numbers and sources
in `plugins/analyzer/RESEARCH.md`.

### Build spec (2026-11-21)
- **IDs:** package `polish-analyzer`, `CLAP_ID` `audio.polish.analyzer`, `VST3_CLASS_ID`
  `*b"PolishAnalyzer01"`. User presets in `~/.local/share/polish/analyzer/presets/`.
- **Audio:** stereo in/out, output = input bit for bit, latency 0. All measuring on the analysis thread
  (`polish_ui::analysis`); the audio thread only copies frames into the ring.
- **Modules (`plugins/analyzer/src`):** `measure` (loudness, PSR/PLR, correlation, mono loss, bass width,
  width, incremental tone), `verdict` (thresholds → ordered plain-words lines; pure functions), `targets`
  (genre loudness medians and nearest-genre), `reference` (load one entry of Mastering's library),
  `analysis` (thread glue), `params`, `presets`, `editor`.
- **Readouts:** integrated / short-term / momentary LUFS, LRA, true peak, PLR, live PSR and lowest loud
  PSR, streaming gain (Spotify/YouTube −14, Apple −16), correlation (live) and out-of-phase time, mono
  loss, bass width, width vs genre, long-term tone per band vs the genre tunnel (or the reference).
- **Parameters (defaults):** Mode Master (Mix / Master) · Genre Auto (Auto + 14 genres). Reference is
  saved editor state, not a parameter (default none).
- **User answers (2026-11-21):** all seven accepted as recommended: MIX / MASTER switch (default Master),
  reset on playback start + RESET, genre Auto + 14, a reference from Mastering's library with import,
  momentary / short-term loudness meters on the right, the RESEARCH.md thresholds, window 1180×780.
- **Debug:** `POLISH_ANALYZER_DEMO=1` opens with worst-case readouts and every kind of verdict line.
- **Measuring window:** from the last reset; resets when playback starts after a stop (and by RESET).
  Verdicts wait for 30 s of non-silent audio.
- **Presets:** Streaming master, Mix for mastering, plus a master preset per genre (16).
- **GUI:** shared header and preset bar; tone graph (live spectrum shade, genre tunnel, long-term tone
  line), band chips under it; LOUDNESS and STEREO cards; loudness meters on the right; assistant card
  with the verdict (mint). Window size set by the mock-up.
- **Tests:** loudness of a −23 dBFS 1 kHz stereo sine (−23 LUFS), PSR of a stereo 1 kHz sine
  (0 dB: it reads its peak level in LUFS), PLR, correlation +1 / −1 / 0 for same / inverted / independent noise, mono loss 0 / −3 / floor,
  bass width flags a wide 50 Hz and passes a mono one, tone of pink noise = 0 offsets vs pink, incremental
  tone equals `features::analyze`, a planted +6 dB Low band is the only band flagged, verdict order and
  wording per case, streaming gain arithmetic, reset on transport start, output bit-exact (random noise
  through `process`), latency 0.

## Later plugins (one line each; expand into a section before their session starts)
- **Vocal:** see "Polish Vocal" above (part 2: pitch correction).
- **Delay:** see "Polish Delay" above.
- **Modulation:** see "Polish Modulation" above.
- **Analyzer:** see "Polish Analyzer" above.
- **Reverb:** room, plate, hall; pre-delay, decay, damping.
- **Rig:** guitar amps, cabinets and pedals on one pedalboard, played live; see [RIG_PLAN.md](RIG_PLAN.md) (built 2026-11-26, merged into main 2026-11-27; REAPER check and Pierre's listening still to do).
- **Pitch:** graphical pitch editor for one voice (notes as blocks, Melodyne-style), capture mode first; see [PITCH_PLAN.md](PITCH_PLAN.md). Built 2026-11-26 (WORLD engine, capture, notes, key, harmonies with Loosen, editor window), merged into main 2026-11-27; REAPER check of the editor and Pierre's listening still to do.

## Checklist per plugin
- [ ] Research notes + `RESEARCH.md` with numbers and sources
- [ ] Plan section here expanded (modules, parameters, defaults, tests)
- [ ] DSP + one test per block (and distortion %, latency)
- [ ] GUI following DESIGN.md Family
- [ ] Presets / assistant tuned from the research
- [ ] REAPER check at 125 % scaling
- [ ] README, WORKPLAN, LESSONS updated
