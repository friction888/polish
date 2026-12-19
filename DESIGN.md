# Polish design system

Source of truth for how the GUI looks. Code: `crates/ui/src/theme.rs` (tokens, family scale),
`crates/ui/src/controls.rs` (knob, segmented switch, dropdown, plugin title); Polish Mastering's module
accents: `plugins/mastering/src/theme.rs`.
Inspiration (user's references): Accusonus ERA 5, XLN RC-20, Cableguys ShaperBox, Unfiltered Audio
Triad / BYOME, MeldaProduction MXXX.

## Principles
- Dark navy, never pure black; one accent colour per module, everything else neutral.
- Bold but calm: ~15% larger than egui defaults, generous spacing, no decoration without meaning.
- Colour is never the only cue: every control also has a text label.
- Main settings are rotary knobs; secondary settings are compact one-line sliders.

## Colour tokens (`theme::palette`)
| Token | Hex | Use |
|---|---|---|
| BACKGROUND | #0A101D | window, graph backgrounds |
| PANEL | #0F1727 | egui panels |
| CARD | #162135 | cards |
| RAISED | #24324E | knob bodies, unselected buttons (was #1E2B44, 1.14:1 on CARD) |
| CARD_BORDER | #2A3A58 | borders |
| TRACK | #586C96 | knob tracks, 3.1:1 on CARD so a knob's range shows (was 1.3:1) |
| TEXT | #E8EEF7 | primary text (~15:1 on CARD) |
| TEXT_DIM | #97A6BE | captions (~6:1 on CARD; old #6B7A90 was ~3.5:1) |
| ACCENT | #2EC4B6 | = family turquoise; only text selection and links |
| OVER | #FF0000 | Pierre's pure red: over the ceiling, negative correlation (bars, fills, lines; 4.0:1) |
| OVER_TEXT | #FF4545 | red text: pure red is under the 4.5:1 text floor on CARD, this is 4.75:1 |
| WARN | #FF8C42 | orange "check this", always with a word (7.0:1); orange so it can't pass for mustard |

## Module accents (`theme::module_color`)
The family's three colours by job (Pierre 2026-11-26, option B of the colour mock-up). Each module's name is
on every chip and card, so the name tells modules of one job apart.
| Job | Colour | Modules |
|---|---|---|
| Shape the tone | turquoise #2EC4B6 | Match EQ, Spectral, Equalizer, Dynamic EQ |
| Add colour | mustard #E3B23C | Vintage, Low End, Tape, Exciter |
| Set level and width | pink #F26CA7 | Dynamics, Impact, Imager, Maximizer |
| Assistant | mint #C6ECC9 | `palette::ASSISTANT`, the family's assistant colour |

Inside one card, extra lines use the module colour, then TEXT and TEXT_DIM (Spectral's three curves), never WARN.

The chain strip is a fixed grid of 6 × 2 equal chips in signal order (Phase 2 made it 12 modules).

Used for: chain chip dot/border, card top strip (3 px), panel title, knob arcs, segmented selection,
slider fills (mixed 70% into CARD), gain-reduction bars.

## Typography
JetBrains Mono everywhere (OFL, bundled in `crates/ui/assets/fonts/`): Regular, Bold, ExtraBold.
| Role | Size | Weight |
|---|---|---|
| Small / captions (uppercase) | 12 | Regular or Bold |
| Body / values | 14.5 | Regular, values Bold |
| Panel titles | 18 | ExtraBold, module colour |
| Plugin name (header) | 30 | ExtraBold, TEXT, 1 px letter-spacing, as written ("Delay") |
| Brand line "POLISH" above the name | 12 | Bold, TEXT_DIM, 5 px letter-spacing |
| Loudness readout | 34 | ExtraBold |

## Knob spec (`controls::Knob`)
- Sizes: large 64 px (key settings), medium 50 px; every knob reserves the large slot height so values line up.
- 270° sweep (7 o'clock → 5 o'clock); track 4 px TRACK; value arc 5 px module colour, round ends.
- Bipolar knobs (gain, width, macros) fill from their default value.
- Body RAISED with 1 px border (module colour when hovered/dragged); pointer 3 px TEXT.
- Caption above (uppercase, small, TEXT_DIM); value below (bold, body size).
- Interaction: vertical drag (220 px full range, Shift ×10 finer), scroll, arrow keys while hovered (Shift
  finer), double-click resets; click the value to type one (Enter sets, Escape or clicking away cancels).
  Each change is a host gesture (begin/set/end) so automation and undo see it.
- Compact sliders (`controls::compact_slider`, secondary settings): caption, bar, value on one row; the bar
  is 24 pt tall so it is as easy to hit as a button.

## Spacing
4/8 rhythm: item spacing 10×8, card padding 16, card radius 10, outer margin 14, gaps 14.
Default window 1180×876 (min 940×650), plus the 100–200% scale setting.

## Family (all Polish plugins)
Every plugin in the family uses this file's tokens, typography, knob spec and spacing unchanged. The
sections below add what is shared across plugins. Code: `crates/ui` (`polish-ui`):
| Module | What |
|---|---|
| `theme` | tokens, `family::{YELLOW, GREEN, PINK}`, `scale_color(0..1)`, fonts, `install` |
| `controls` | knob, segmented switch, dropdown, panel title, `plugin_title` |
| `widgets` | `card`, `accent_card`, `assistant_card`/`assistant_group`/`assistant_label`, `section_label`, `toggle_button`, `stat`, `level_card`, `gain_reduction_bar`, `level_meter`, `chain_arrows` |
| `graph` | `FrequencyAxes`, `draw_grid`, `draw_spectrum(Shade::Input/Output/External)`, `frequency_scale_position` |
| `header` | `header(ui, plugin_name, ui_scale, layout, middle)`: plugin title, your controls, scale picker |
| `history` | undo/redo and A/B/C/D snapshots over any plugin's parameters |
| `presets` | `PresetBar` (menu with groups, SAVE, IMPORT, EXPORT) and `PresetStore` (one folder per plugin) |
| `analysis` | background thread for every plugin: input/output rings, `SideMeter` (spectrum, RMS, peak), `Settled` (measure once knobs stop moving) |
| `window` | screen measuring and zoom cap that keeps every window on screen; `smallest_window` for the resize hint |

### Family accents and scales
Polish's three main colours, Pierre's own (2026-11-24, replacing stock Tailwind-400 hues; mock-up
`reviews/ui-mockups/palette.html`). Code: `theme::family::{MUSTARD, TURQUOISE, PINK}`.
| Role | Hex | Contrast on CARD |
|---|---|---|
| Mustard — low end of a scale | #E3B23C | 8.2:1 |
| Turquoise — middle of a scale | #2EC4B6 | 7.4:1 |
| Pink — high end of a scale | #F26CA7 | 5.7:1 |

Turquoise has the middle because Pierre likes it and hasn't found his green yet. Text stays ≥ 4.5:1.

Wherever a value runs along a scale, colour blends mustard → turquoise → pink (low → high), interpolated
on a log axis for frequency and a dB axis for level:
- **Frequency:** EQ band colours, spectrum highlights, crossover bands (20 Hz mustard, ~600 Hz turquoise,
  20 kHz pink).
- **Level:** meters (quiet mustard, nominal turquoise, loud pink); above the ceiling is OVER red.
- **Amount:** drive, depth and mix knob arcs blend along the scale as the value rises.

Shared everywhere, same meaning in every plugin: BACKGROUND/PANEL/CARD/RAISED, TEXT/TEXT_DIM, OVER (red,
clipping / negative correlation), WARN (orange, always with a text label). Switches and A/B/C/D select in
`editor::SELECTED` (TEXT) in every plugin; output knobs are TEXT_DIM. Plugin-specific colours (e.g. Polish
Mastering's module accents) must not reuse mustard, turquoise or pink for an unrelated meaning (Mastering's
accents still need their own pass to Pierre's pairs).

### Assistant, buttons and signal order (user 2026-11-19)
- **Assistant is mint everywhere:** `palette::ASSISTANT` #C6ECC9 (warm pastel mint) on
  `ASSISTANT_FILL` #1A2E2C. Assistant results sit in `assistant_card` (2 px mint border), toolbar
  controls in `assistant_group`, captions use `assistant_label`, and LISTEN / APPLY are mint-filled.
  Mint means "assistant" and nothing else.
- **One assistant pattern (2026-11-24):** the toolbar's `assistant_group` has the same three parts in
  every plugin with an assistant: the ASSISTANT label, one plain sentence (`AssistantStep`, a progress
  bar while listening) and at most one button (`AssistantButton`) that goes **LISTEN → APPLY → UNDO**
  (STOP while listening; START OVER in Polish Analyzer, which listens all the time). UNDO
  (`history::AssistantUndo`) puts the settings from just before APPLY back, and is dropped once anything
  else changes them. Measurements (C50, wobble, mono) and settings (genre, Suggest | Apply, source) stay
  outside the mint group: measurements in a graph corner, settings beside the group or in a card.
  Bigger results (Mastering's settings and macros, EQ's suggested cuts, Vocal's changes, Analyzer's
  verdict) sit in an `assistant_card` under the toolbar, never behind a header button. Polish Reverb and
  Distortion have presets and a graph-corner verdict, no assistant.
- **Card strips mean on/off only (2026-11-25):** a module card that can be switched off shows a
  turquoise top strip while on and the border colour while off (`widgets::module_strip`); cards without a
  switch show no colour. Polish Mastering's strips show the module's own colour. The strip never follows a
  knob's value. The scale colours stay on "amount" knobs only (drive, depth, mix, amount); gains, times
  and frequencies are TEXT_DIM.
- **Button casing (2026-11-25):** actions and on/off toggles are UPPERCASE (SAVE, LISTEN, SYNC); a choice
  between options is written as a word (Male, Neutral, Female; Clean, Opto, FET).
- **Words before jargon (2026-11-25):** readouts lead with what they mean ("Clear: words and attacks stay
  sharp", "Punch now"); the measure's short name (C50, PSR, PLR, LRA) and its number go on hover.
- **No text under 12 pt:** every label, axis and legend uses at least `size::SMALL`.
- **Small buttons have no border** (`toggle_button`, `segmented`): fill shows the state. The thick
  2–3 px border is only for big chips (module chains).
- **Module chains show their order** (Mastering, Vocal): `chain_arrows` draws lavender
  (`palette::FLOW` #B9A7F5) 2.5 px arrows with round ends, rounded bends and an open chevron head in
  `CHAIN_GAP` between chips; a chain on two rows returns through `CHAIN_ROW_GAP` between them.
- **Preset bar:** SAVE, IMPORT, EXPORT, RESET (every control to its default; UNDO undoes it).
  **COMPARE A B C D** (`history::compare_slots`) sits left of UNDO/REDO in every plugin.
- **Status messages** in a row of controls use `widgets::status_line`: cut with "…", full on hover.
- **Margins:** 14 px on all four sides at the largest content. Readouts never resize their panel
  (`level_card` sizes columns for the widest value). Check with screenshots and a margin measurement,
  not by eye.

### Shared header
Two rows at the top, the same in every plugin.
- **Row 1:** the plugin title, then the preset bar (and any plugin-wide settings), SCALE at the right end.
  The plugin name is the loudest thing in the header (30 pt ExtraBold, white) with a small letter-spaced
  "POLISH" just above it (Pierre 2026-11-24), so several open Polish windows tell themselves apart.
- **Row 2 (toolbar):** BYPASS · LEVEL-MATCHED, the assistant group (where there is one) with its extra
  settings beside it, then status, COMPARE A B C D, UNDO, REDO at the right end. Plugin-wide settings that
  don't fit (EQ type, Mastering QUALITY) go to row 1 after the preset bar.

### Spectrum view
Behind graphs (EQ curves, distortion, vocal, analyzer, mastering EQ):
- **Input** (before processing): dark slate fill, drawn first.
- **Output** (after processing): light grey fill on top, solid enough that cuts show as dark slate above
  the output and boosts as light grey above the input (overlapping translucent fills otherwise make the
  overlap the lightest area). Draw the grid after both fills.
- **External / sidechain** (where available): outline only, TEXT_DIM, 1 px.
- Log frequency axis 20 Hz–20 kHz, dB grid labels in SMALL, TEXT_DIM.

### Curves and handles (EQ-style editors)
- Band handle: 10 px dot in the band's scale colour, white 1.5 px ring when selected.
- Selected band: translucent fill between its curve and 0 dB (band colour, 20 %; 35 % turned yellow
  olive on navy) and its curve 2 px, like Pro-Q's.
- Summed curve: 2 px TEXT; individual band curves: 1 px band colour.
- Band strip under the graph: a chip per band (number, type, frequency, band colour; selected filled),
  then the selected band's type, slope, FREQ / GAIN / Q knobs, stereo mode (Polish EQ, 2026-11-09).

### Meters: the LEVEL card (2026-11-24)
Every plugin with an input and an output shows the same card at the top of its right-hand column:
`widgets::level_card` (or `editor::level_card` for sample peaks over RMS in dBFS).
- Title **LEVEL**; two columns **IN** and **OUT**, each a peak number over a level bar (scale colours,
  OVER red above the ceiling); the number turns OVER_TEXT red above the peak ceiling.
- A two-line caption that is true for what is shown: "numbers: peak / bars: average" (sample peak over
  RMS), or "numbers: true peak / bars: short-term LUFS" (EQ, Mastering). Never a title that names one
  measure over numbers that show another.
- Columns are as wide as their widest number, so the card never grows when "–∞" becomes numbers. A side
  column needs ≥ 190 pt for it.
- The output knob always sits in its own card under it, never inside the meter card. Loudness readouts
  (Mastering) get their own LOUDNESS card. Polish Analyzer has no in/out, so it keeps its M/S LUFS meters.

### Window
Each plugin lays out at one size in points (`DEFAULT_WINDOW_SIZE`); the window on screen is that layout ×
zoom. `polish_ui::header` caps the zoom every frame so the window fits the primary monitor at its desktop
scaling (95 % of its width, 85 % of its height), never below 50 %. SCALE offers 75–200 %; sizes that would
not fit are greyed out, and a capped choice reads "66% · max". The resize corner can only make the layout
bigger, never smaller than `DEFAULT_WINDOW_SIZE`, so nothing is ever cut off. Test other screens with
`POLISH_SCREEN=1366x768@1.25` (physical pixels @ desktop scaling). Margins equal on left and right.

### Keys and mouse in every plugin (Pierre, 2026-11-27)
- Space plays and stops the host: keys a plugin doesn't use go on to the host (`vendor/baseview`, change 3).
- Ctrl+Z undoes and Ctrl+Shift+Z or Ctrl+Y redoes the plugin's own last change (`editor::undo_keys`); these keys
  stay in the plugin so the host doesn't undo too. So do Ctrl+C, Ctrl+X, Ctrl+V, Ctrl+A, Ctrl+D and Ctrl+Q:
  copy, cut, paste, select all, duplicate and the plugin's own fix never touch the host's items.
- A view you can zoom (Pitch's note grid today) zooms with the mouse wheel around the pointer, pans by dragging
  with the middle button, and pans with Shift-wheel or a sideways wheel; a scrollbar under it shows where you are.
  Use `polish_ui::navigation` so every such view behaves the same. The wheel over a curve handle (EQ bands) still
  changes that band's width.
- Where many items can be selected (Pitch's notes today), dragging with the right button draws a selection box;
  Shift adds to the selection. Use `polish_ui::box_select`.

### Polish Rig (2026-11-26)
- **Pedalboard row** like Mastering's chain strip: 8 × 2 chips in signal order with `chain_arrows`; each chip
  is a stompbox (LED top-left, name, footswitch circle at the bottom), the amp a head (grille strip), the
  cabinet a grille with a speaker ring. Drag a chip to move the block; click the footswitch to switch it.
- **Colour by job** (chip body tint, LED, panel title): tone turquoise (wah, auto-wah, EQ, cabinet), colour
  mustard (overdrive, drive, amp), level pink (compressor, gate), time and space purple `#9B6BE0` (modulation,
  delays, reverbs; Rig only, kept apart from the lavender arrows). Card strips still mean on/off.
- **Amp faceplate:** a PANEL-dark plate with mustard piping and a mustard pilot light, only the knobs the
  real front panel has, labelled as on the amp (VOLUME, PRE-AMP, MASTER, TOP CUT), values 0–10.
- **Stompbox panel:** 560 pt wide, LED and name, knobs, a big round footswitch with ON/OFF; the graphic EQ
  uses vertical sliders like the pedal. Beside it: where the block sits in the chain and whether it is mono.
- Debug: `POLISH_RIG_DEMO=<block name>` opens on that block; `=<preset name>` loads a preset.

## Developer note
Debug builds open a given panel with `POLISH_START_PANEL=<Module>` (e.g. `Dynamics`, `Assistant`), used to
screenshot every panel without clicking.
Polish Vocal debug builds open on a module with `POLISH_START_PANEL=<chip name>` (e.g. `Noise`, `Comp`,
`Saturate`) and show finished assistant results with `POLISH_VOCAL_DEMO=assistant`, or the Auto Level hint
(voice at −27 dBFS) with `POLISH_VOCAL_DEMO=level`.
Polish EQ debug builds open with a few demo bands when `POLISH_EQ_DEMO=1` is set, or with
the graphic EQ when `POLISH_EQ_DEMO=graphic`.
