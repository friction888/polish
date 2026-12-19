# Polish Pitch — plan

A graphical pitch editor for one voice, in the spirit of Melodyne, RePitch and Auto-Tune's Graph mode
(Pierre's links, 2026-11-26). Status: WORLD approved by ear (Pierre, 2026-11-26). Built on branch claude/polish-pitch: capture mode, note finding,
key, sessions with voices and harmonies, rendering. See "For Pierre to judge" below. Raw notes:
`research_notes/Pitch Editor/` (`products.md`, `dsp.md`, `architecture.md`, `harmony.md`, `macros.md`). Mock-up:
https://claude.ai/artifact/7NSsKfLyZDPyqBctzt9L5d (version 3, voices and harmonies).

## What Pierre will use it for (2026-11-26)
Mostly playing around: sketching new melodies and harmonies from one sung take. Some pitch correction too.
So the editor is a sketchpad first and a correction tool second.

## What it is, next to what exists
- **Polish Vocal** already corrects pitch automatically while the song plays (YIN detector, TD-PSOLA
  shifter, key/scale, Natural/Hard speed): Auto-Tune's Auto mode.
- **Polish Pitch** is the other half: it reads a whole take, shows every sung note as a block on a
  piano-roll grid, and lets you drag notes in pitch and time and shape each one.
- One voice (monophonic) only. Melodyne's polyphonic DNA (single notes inside chords) is out of scope.

## Window (mock-up version 3: A's layout + C's assistant, made for harmonies)
- Top row: CAPTURE, PLAY, LOOP (inside the plugin), HEAR WHILE DRAGGING, bypass, A/B, undo/redo.
- Assistant bar (mint): add a harmony to the selected notes, in key: 3rd, 5th, 6th above, 3rd below,
  octave. FIX TUNING is the correction macro (centre, drift, keep vibrato).
- Tool row: pitch, drift, vibrato, formant, level, time, split, draw note; snap to key / semitone / off.
- Left: voices (lead + harmonies), each with colour, mute, solo, level, pan and Loosen; + VOICE copies the
  lead to start a new melody.
- Middle: the note grid, notes coloured by voice; a switch colours them by tuning (mustard flat,
  turquoise in tune, pink sharp) with the assistant's dashed targets.
- Right: the selected note's knobs.

## Harmony (`harmony.md`)
- Diatonic intervals from the key and scale, as Quadravox, Nectar and Harmony Engine do; notes outside the
  scale keep the nearest scale step. No product exposes voice-leading rules; leave that to the user.
- Loosen (one slider per voice) defaults: timing scatter 30 ms per voice (range 20–40), pitch scatter
  8 cents SD (range 5–14, cap 20). Measured choirs scatter about 20 cents between singers; listeners
  prefer 0–5 cents and accept up to about 14 (Ternström 1993, secondary).
- Formant per harmony voice: ±200 cents for a subtle change, ±300 cents for a different singer, never
  beyond ±600 (Harmonizer+ range). Male to female formant ratio 1.15–1.20 = +243 to +316 cents (derived).
- Doubles: about −3 to −10 dB under the lead (practice, unsourced).
- Gaps: the Antares, TC-Helicon and Waves manuals did not load; no listening test of harmony generators.

## Features (the "common core" of all three products, `products.md`)
1. Notes as blocks on a pitch grid with key/scale lines; the pitch curve drawn through them.
2. Per note: pitch (drag snaps to semitones, Alt for cents), pitch centre vs drift vs vibrato as separate
   amounts, formant, level, timing (move, stretch), split and join.
3. Macros: Correct pitch (amount for centre and for drift, as Melodyne and RePitch's Center Notes), Quantize
   time, Level.
4. Unvoiced sounds ("s", "t", breaths) detected and left unshifted, with their own level.
5. Undo, A/B compare against the original, presets for the macros.

## DSP (`dsp.md`)
| Job | Pick | Why | Licence |
|---|---|---|---|
| Pitch curve | YIN (have) + pYIN-style probabilistic candidates and Viterbi smoothing; CREPE-tiny as an upgrade | no model to ship first; CREPE full is 22 M parameters / ~89 MB, tiny beats pYIN on accuracy (93.1 % vs 82.6 % RPA) | own code; CREPE MIT |
| Notes | split on pitch jumps > 100 cents held > 50 ms plus onset flux; centre = 170 ms moving median (one vibrato cycle) | Tony/pYIN practice; ISMIR note tolerance ±50 ms, quarter tone | own code |
| Pitch shift | WORLD vocoder (DIO/Harvest, CheapTrick, D4C), resynthesis per edited note | keeps formants at ±12 semitones; TD-PSOLA degrades beyond about ±5 | modified BSD |
| Time | re-time WORLD frames; Signalsmith Stretch only for extreme stretches | no phasiness on voice | MIT |
| Formant | warp WORLD's spectral envelope | independent of pitch by construction | — |
Unverified so far: WORLD's listening-test scores and real-time factor, pYIN/Tony paper numbers, octave-error
rates on singing. A listening test on Pierre's own takes decides before WORLD is locked in.

## Step 1: WORLD engine test (2026-11-26, branch claude/polish-pitch)
WORLD (commit c794856, modified BSD) is compiled from `plugins/pitch/world/` by `build.rs` (cc); `src/world.rs`
wraps Harvest, CheapTrick, D4C and Synthesis. `examples/engine_test.rs` shifts one held note by +3 and +7
semitones (formants kept: only F0 changes, 20 ms pitch ramp at the note edges) and writes WAVs to
`plugins/pitch/measurements/engine_test/` (git-ignored: Pierre's voice stays local). Inputs: the family's
synthetic test phrase (2 s, note 0.5–1.0 s) and Pierre's take `15-Voc Main 01-260917_1927.wav` 4.5–11.6 s
(held note found automatically, 1.28 s at 133.5 Hz).

| Measure | Synthetic | Pierre's take |
|---|---|---|
| Pitch error in the shifted note, median / 95 % (Harvest re-analysis) | 2.7 / 6.5 cents | 1.0 / 3.8 cents |
| Same with no shift (WORLD's own error) | 2.5 / 5.7 cents | 1.0 / 3.8 cents |
| Note level after +3 / +7 | −0.25 / −0.54 dB | −0.28 / +0.04 dB |
| Whole take, resynthesised unshifted | +0.55 dB | +1.3 dB RMS, peaks +2.7 dB |
| High-frequency level at the note edges vs the unshifted resynthesis (click check) | within ±0.5 dB | within ±0.2 dB |
| Analysis time per second of audio | 0.44 s | 0.21 s |
| Synthesis time per second of audio | 0.02 s | 0.02 s |

Read: the shifted note lands on pitch as accurately as WORLD resynthesises the original, the level holds within
half a dB, and the note edges show no measurable click. A 3-minute take needs about 40 s of analysis once, then
each re-render of the whole take takes about 4 s (one note far less). Resynthesis raises peaks by about 2.7 dB
(minimum-phase pulses), so the editor should render only edited notes and crossfade into the original audio.
Not measured: how WORLD sounds (breathiness, buzz on consonants); that is Pierre's listen.

## Step 2: capture mode (2026-11-26)
- CAPTURE arms; the plugin records (mono, L+R average) while the host plays, placing each sample at the host's
  song position, so a loop or jump back overwrites and a jump forward leaves silence. Stopping the host ends
  the capture and disarms. The input passes through while capturing.
- The take goes to `~/.local/share/polish/pitch-takes/<id>.wav` (CLAP gives no project folder); the state saves
  `{id, start, rate}`. On activate the take is loaded synchronously (an offline render can finish before a
  background thread would have it) and resampled with the family's rubato resampler if the rate changed
  (measured timing error +0.5 sample).
- Playback: while playing and not armed, the take replaces the input wherever it covers the song position;
  elsewhere the input passes through. Latency 0. Takes cross threads through rtrb rings and old ones go back to
  be freed off the audio thread.
- REAPER check (debug build, `POLISH_PITCH_DEMO=capture`, fresh project): the captured file equals the source
  WAV sample for sample (offset 0); with the item muted, a render through the plugin equals the plain track
  bit for bit. The rate-change path is covered by a unit test only (REAPER kept the plugin at 48 kHz).
- Editor for now: CAPTURE and a status line. The mock-up window comes in its own slice.
- Not done: re-capture appends (Melodyne does); a "clean up old takes" button; bypass/A-B.

## Step 3: notes, key, voices, rendering (2026-11-26, overnight)
- **Pitch curve:** WORLD's Harvest, not YIN + pYIN: it is already in the plugin, measured 1 cent median error on
  Pierre's take (step 1), and runs at 0.10–0.15 s per second of audio. Saved next to the take (`<id>.f0`).
- **Notes** (`src/notes.rs`): sung frames = Harvest voiced and louder than −50 dBFS (Vocal's level floor). A run
  is cut where its 170 ms moving median (one vibrato cycle) leaves the note by > 100 cents for 50 ms; notes
  < 100 ms are dropped (Tony, pYIN Vamp `m_pruneThresh` 0.1 s). Octave errors: pYIN's pitch HMM allows at most
  ±1 semitone per frame (±5 bins at 5 per semitone, `MonoPitchHMM.cpp`), so a one-frame jump of an octave (±1
  semitone) that jumps back within 100 ms is folded back before notes are found. Centre = median of the note's curve. Synthetic test: every note
  found, centre within 10 cents, onset within 50 ms. Pierre's takes: 9–13 notes per phrase; the 70–80 ms
  octave-low blips at consonants are gone (both under 100 ms); no octave folds were needed on these takes.
- **Key** (`src/key.rs`): Krumhansl–Schmuckler on the duration-weighted notes (same as Vocal). Diatonic steps
  from the nearest scale note; a harmony keeps how far off the sung note was.
- **Session** (`src/session.rs`, saved in the project): key + voices; voice 0 is the lead. A note's edit =
  shift, drift %, vibrato %, formant cents, level dB, time ms. Harmony voices start at −6 dB and Loosen 75 %.
  Loosen 100 % = 40 ms timing and 10.7 cents pitch standard deviation, so 75 % = the research default 30 ms /
  8 cents; scatter clamped at 2 SD and pitch at 20 cents, fixed per voice by a seed. Loosen also sets the
  voice's vibrato depth within ±30 % at 75 % (`harmony.md` §5), one draw per voice.
- **Rendering** (`src/render.rs`): each changed note is analysed alone (CheapTrick + D4C on its frames) and
  resynthesised; the lead keeps the original audio elsewhere and crossfades edited notes over 20 ms. Rendered
  notes are cached, so an edit re-renders only its notes. Pan uses a balance law (centre = unity both sides).
  Notes render on all cores: a harmony voice costs about 0.03 s per second of audio on 16 threads (0.12 s on
  one), so a 3-minute take needs ~5 s per new harmony voice, once.
- **Engine** (`src/engine.rs`): one background thread captures, analyses, renders and saves the mix next to the
  take (`<id>-mix-<session hash>.wav`) once edits rest for 1 s, so opening the project or rendering offline
  plays the edits at once. The audio thread also has its own PLAY / LOOP transport for when REAPER is stopped,
  and BYPASS plays the original take.
- Listening files: `plugins/pitch/measurements/harmony_demo/` (git-ignored), from Pierre's take: lead alone,
  3rd above alone, lead + 3rds above and below (panned ∓30 %), and the same without Loosen.

## Step 4: the editor window (2026-11-26, overnight)
Mock-up v3 layout, 1240×780 (margins 14/14/14 measured). Screenshots of the debug start state
(`POLISH_PITCH_DEMO=editor` / `editor-tuning`, the mock-up's E-minor phrase): `docs/Polish_Pitch.png`,
`docs/Polish_Pitch_tuning.png`.
- **Top row:** CAPTURE (red; sings over the take, see below; Shift-click for a new take), take length and key, PLAY / LOOP (the plugin's own transport while REAPER is
  stopped), HEAR WHILE DRAGGING (loops the dragged note), BYPASS (the take as sung), A / B (two versions of the
  edits), UNDO / REDO (one step per finished gesture; Ctrl+Z, Ctrl+Shift+Z).
- **Assistant bar (mint):** key dropdown (24 keys, found automatically), 3RD / 5TH / 6TH ABOVE, 3RD BELOW,
  OCTAVE (a new voice from the selected notes, or all), FIX TUNING (notes more than 10 cents off move to the
  nearest key note, or semitone with that snap; drift and vibrato stay).
- **Tools:** PITCH, DRIFT, VIBRATO, FORMANT, LEVEL, TIME (drag notes), SPLIT (click), DRAW NOTE (drag across a
  harmony voice: a new note sung from the take's frames there, at the drawn key note). Snap KEY keeps a note's
  own tuning while moving it along the scale; SEMITONE; OFF.
- **Voices card:** colour, name (click to select), M, S, ✕, level, pan, Loosen (harmonies). + VOICE copies the lead.
- **Grid:** piano keys, in-key rows lighter, song-time ruler (drag it to set the loop), notes coloured by voice
  or by tuning with dashed targets, the selected voice's pitch curve, playhead. Wheel scrolls, Ctrl+wheel
  zooms, click sets the playhead, Shift-click adds notes, Ctrl+A, Escape, Delete (harmony notes only).
- **Note card:** PITCH (fine, cents), VIBRATO, FORMANT (±600), LEVEL, TIME, DRIFT, applied to all selected notes.
- **QUANTIZE TIME** (bottom row, `macros.md`): note starts more than the timing JND off a 1/16 note move onto it
  (6 ms under 240 ms gaps, 2.5 % above; Friberg & Sundberg 1995). Needs the tempo map, which the take records
  from the host block by block while capturing, tempo changes included (beat lines show on the grid).
- **EVEN LEVEL: not built.** No source says how much note-to-note level a vocal should keep (`macros.md`).
- Not tested by hand: mouse interaction (no xdotool here). Unit-tested instead: grid coordinates, hit-testing
  (the selected voice wins, notes are hit where they are drawn), click and Shift-click selection, every tool's
  drag with its clamps, snapping per KEY / SEMITONE / OFF, split, draw, and Delete (harmony notes only).

## For Pierre to judge
Choices that need ears; each is the research default for now.
1. Harmony voices sound only on notes (consonants and breaths stay in the lead). Natural or too clean?
2. Loosen 75 % (30 ms / 8 cents) on new harmonies: compare `3_…` and `4_…` in `harmony_demo/`.
3. New harmony level −6 dB and centre pan; formant 0 (Pierre singing his own harmony keeps his formants).
4. The 20 ms crossfade between original and edited audio at note edges.
5. (Settled by research: short blips under 100 ms are dropped, as Tony does; octave jumps folded as pYIN would.)
6. FIX TUNING leaves notes within 10 cents alone (expert tolerance) and keeps drift and vibrato at 100 %.
7. The editor window: try every tool in REAPER; layout and colours follow mock-up v3.
8. QUANTIZE TIME: 1/16 grid and moving notes all the way (100 %) are choices; only the 6 ms tolerance is sourced.
   Singers in pop tend to sit slightly ahead of the beat on purpose (Vocal Eras Tour), so use it on purpose too.
9. EVEN LEVEL: how much level difference between notes should stay? Without a number it is left out.
10. CAPTURE over a take sings over it (edits elsewhere stay); Shift-click is a new take. The other way round?
11. CLEAN UP offers takes unused for 90 days (no source; cautious). Shorter, longer, or never?

## Capture again adds to the take (2026-11-27)
CAPTURE over a take sings over it: the new audio replaces its stretch (and may extend the take either way, kept
on a 10 ms grid so old notes keep their frames), Harvest runs only on that stretch plus 100 ms each side, the
lead's notes there are found again, harmony notes there go, and every other note keeps its edits. The take
gets a new sidecar id (old files stay). Shift-click CAPTURE (NEW TAKE?, pressed twice) starts a new take.

## Self-review (2026-11-27)
Fixed: the engine thread survives an internal error (reported in the window) instead of stopping silently;
notes outside the take are skipped in rendering and drawing (they panicked); a grid click moves a playing
playhead; the mix never carries NaN/inf; a block that runs past the host's loop end wraps to the loop start
(REAPER may already split blocks there; untested); saved sessions load when fields were added later; a long
take is held once (WORLD reads a 150 ms window around each note); tiny and silent takes are tested through
WORLD and the resampler. Known limits: take and session are two
saved fields written one after the other, so a host save in that instant could pair a new take with the old
session (notes outside the take are skipped, nothing crashes).

## Cleaning up take files (2026-11-27)
A plugin can't see which saved projects (or REAPER undo steps) still point at a take, so nothing is deleted
automatically. Loading a take marks it used (its WAV's modification time). CLEAN UP… (bottom row) lists the files
Polish Pitch wrote (`take-*.wav`, `.f0`, `-mix-*.wav`) whose take nobody opened for 90 days, never the current one,
and a second press deletes them. A project whose take is gone asks to capture again; the audio is still on its track.

## Loading a clip without capturing (2026-11-27, Pierre's request)
Pierre is used to Cubase + Melodyne: double-click a clip and the notes are there. Without ARA, two ways in, both
reading the WAV directly (analysis about 0.2–0.4 s per second of audio, so faster than playing it):
- **LOAD WAV…** (top row): picks a WAV; the take starts at REAPER's play cursor, with REAPER's tempo there.
  Over a take it asks first (REPLACE TAKE?), as NEW TAKE? does.
- **REAPER script** `plugins/pitch/reaper/Polish Pitch - edit clip.lua`: on the selected clip it writes
  `~/.local/share/polish/pitch-load.json` (file, song position, offset, length, tempo, quarter-note position), adds
  a new Polish Pitch to the clip's track named after the clip, and opens its window; an open window claims the
  request (renamed first so only one does; ignored after 30 s). Bind it to double-click on media items in
  REAPER's mouse modifiers for the Melodyne feel.
- Limits: WAV only (glue other formats), play rate 1, one tempo across the clip (tempo changes inside it are not
  read); a clip moved after loading doesn't move the take. Drag-and-drop of a file onto the window isn't possible:
  the window library (egui-baseview) doesn't pass drops on.
- Zoomed in, the wheel (or Shift-wheel) scrolls sideways and a scrollbar under the notes can be dragged
  (Pierre couldn't move sideways; the wheel now reads raw events, Ctrl-wheel still zooms).

## Start screen: the clips on this track (2026-11-27, Pierre: "no one will figure out" the script)
Mock-up: https://claude.ai/artifact/QJ3JbePL14gcczpPf9Ecu6 (approved). REAPER gives CLAP plugins its API
(`cockos.reaper_extension` in reaper_plugin.h; `clap_get_reaper_context(host, 1)` is the parent track, REAPER 6.80+).
- The empty window lists the audio clips on Pitch's track (name, song time, waveform, OPEN); asked from REAPER's
  main thread every 2 s while the window is empty. A track with one clip and no take opens it by itself, once.
  Clips that aren't WAV or play at another speed show GLUE FIRST. Outside REAPER only LOAD WAV… and CAPTURE show.
- Loading: the clip's waveform at once, then a progress card ("Finding notes… about N s left", CANCEL). The
  analysis runs in 5 s parts (100 ms margin each side) on all cores; a test checks it agrees with one pass on 99 %
  of voiced frames within 5 cents. Notes appear when the analysis ends, not part by part (the mock-up's left-to-right
  fill-in is left out for now).
- nice-plug doesn't hand plugins the CLAP host, so `src/reaper.rs` exports the CLAP entry itself.
- VST3 too (Pierre opened the VST3 first and saw no clips): REAPER's `IReaperHostApplication` on the host context
  (`getReaperApi`, `getReaperParent(1)`); nice-plug is vendored with a small patch that passes that context on
  (`vendor/nice-plug/POLISH_PATCH.md`). Both versions checked in REAPER 7.86.
- The double-click script stays as an extra for people who want it.
- Zoomed in: the wheel zooms around the pointer, the middle button drags the view, Shift-wheel pans
  (`polish_ui::navigation`, Pierre 2026-11-27).
- Ctrl+A selects all notes of the selected voice. Note keys work anywhere in the window, not only over the grid.
- Ctrl+X cuts the selected harmony notes (from the lead it only copies). Ctrl+Q runs FIX TUNING on the selected
  notes (Pierre chose pitch only, 2026-11-27).
- Ctrl+D duplicates the selected notes right after them (into a new voice from the lead).
- Ctrl+C copies the selected notes; Ctrl+V pastes them with the earliest at the white line, into the selected
  harmony voice, or a new voice when the lead is selected (the lead is the take itself). Pierre 2026-11-27.
- Right-button drag draws a selection box over notes (Shift adds); it picks the selected voice's notes, or the
  voice with most notes in the box (`polish_ui::box_select`, Pierre 2026-11-27).
- Pitch's white line and REAPER's yellow edit cursor follow each other (Pierre, 2026-11-27): Pitch reads
  `GetCursorPosition` every 100 ms while REAPER is stopped and scrolls to it when it lands outside the zoomed view;
  a click on an empty spot in Pitch calls `SetEditCurPos`. both directions checked in REAPER (Pierre confirmed
  Pitch → REAPER).

## How audio gets in (`architecture.md`)
- **ARA 2** (what Melodyne uses inside REAPER) is open (Apache-2.0, SDK 2.3) and has a CLAP extension, but
  native ARA in REAPER on Linux is unproven, the only tested route is Wine (yabridge, PR still open), and
  there is no mature Rust ARA library.
- **First version: capture mode.** The plugin records the take while REAPER plays it, analyses it, and
  plays the edited version back in sync with REAPER's timeline (CLAP transport position). The audio lives
  in a file next to the project; only the edits go into the project state (a 3-minute take is ~69 MB raw,
  too big for the state).
- Rendering runs on a background thread; playback reads the rendered buffer, so the plugin adds no
  latency while playing back.
- Keep the analysis and render core independent of capture, so ARA can feed it later.
- Before deciding on ARA later: try a minimal CLAP-ARA plugin in REAPER on CachyOS.

## Open-source references (to learn from, not copy)
OpenTune (AGPL-3.0, Melodyne-style editor), OpenUtau (MIT, pitch-curve editor), Sonic Visualiser / Tony
(GPL-2.0), WORLD (BSD), Signalsmith Stretch (MIT).

## Effort (rough)
About 3–4 weeks: analysis and note finding (1 week), WORLD port and rendering (1 week), capture and sync
(3–4 days), the editor window (1 week), macros and tests (3–4 days). The largest of the family so far.

## Open decisions for Pierre
- Name: "Polish Pitch" for now.
- Order: after v0.2.0 and Polish Rig, or before the Rig?
- Look: mock-up version 3 (voices and harmonies) approved by Pierre 2026-11-26.
