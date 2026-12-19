# Build Polish from measurement, rules and Matchering

Ozone 12's "AI" assistant is, in its publicly documented parts, a measurement-plus-rules engine. It listens to up to 60 s of the loudest section, classifies the genre (or takes a reference), compares the long-term spectrum, stereo width, crest factor and loudness against a per-genre statistical target, and writes settings into a fixed module chain. The user then gets about seven "match amount" macros on top ([iZotope Learn](https://izotope.com/en/learn/how-to-use-master-assistant-in-ozone); [Ozone 8 Help](https://downloads.izotope.com/docs/ozone8/master-assistant/index.html)). Every piece of that can be rebuilt from public DSP without a neural network or any iZotope data. Polish should ship as one engine crate wrapped by **nice-plug 0.4.2**, not upstream nih-plug, which is now in maintenance mode ([nih-plug README](https://github.com/robbert-vdh/nih-plug)). The GUI should use **egui 0.37 via nice_plug_egui 0.6.0**, with a fixed chain of Match EQ → EQ → Dynamic EQ → Multiband Dynamics → Exciter → Imager → Maximizer. The assistant's targets are 14 original parametric genre curves (defined below), always overridable by the user's own analysed references. Reference matching is a faithful port of **Matchering 2.0.6**: 4096-point FFT, 15 s pieces, LOWESS with frac 0.0375 on an 8193-point log grid, four RMS correction passes. It is adapted to real time by learning offline on a captured excerpt, then running a linear-phase FIR with an Amount control applied in the dB domain ([matchering defaults.py](https://github.com/sergree/matchering/blob/master/matchering/defaults.py)). The GPL-3.0 licence is required because Matchering is GPL-3.0, even though nice-plug has replaced the GPL vst3-sys bindings with the MIT `vst3` crate ([nice-plug Cargo.toml](https://codeberg.org/RustAudio/nice-plug/src/branch/main/crates/nice-plug/Cargo.toml)). The main uncertainties are in calibration rather than algorithms: the genre-target numbers, crest-factor ranges, the assistant's rule thresholds, and some recalled compressor and filter formulas all need listening tests or verification against primary sources. Each one is flagged in the final section.

## Ozone's assistant is analysis plus rules, not opaque magic

The best public description of how the assistant computes its settings is still the **Ozone 8** manual. iZotope grouped a large corpus of commercial audio into **ten genre classes**, each summarised as a spectral target curve. A neural-net classifier outputs similarity weights, for example **60% Pop / 30% Rock / 10% Country**, and the target is a blend of the curves weighted the same way. The classes fall into three families: Bass Heavy, Orchestral and Modern ([Ozone 8 Help](https://downloads.izotope.com/docs/ozone8/master-assistant/index.html)). The same page gives concrete per-module rules. The EQ gets a low shelf on band 1, a high shelf on band 8 and up to six bells on bands 2–7, fitted to the target. Dynamics is enabled or disabled from the **crest factor** (peak-to-RMS, full-band for Orchestral and low-band otherwise), on a scale of −1 to 14 where **3–10 is "ideal"**, and its threshold is learned from average level. Dynamic EQ nodes go where a comparison of the Maximizer's input and output shows the limiter working hardest. The loudness modes are Streaming (threshold learned to **−14 LUFS, ceiling −1 dB**), CD (loudest output at an "Intensity" defined as the share of time the limiter may engage: **Low 0%, Medium 1%, High 2%**, ceiling −0.3 dB) and Reference (−0.3 dB ceiling). Settings that are not learned from audio, such as limiter mode and attack/release, come from the preset of the most similar genre ([Ozone 8 Help](https://downloads.izotope.com/docs/ozone8/master-assistant/index.html)). A patent of unverified assignee describes the same core idea: target EQ curves pre-computed from mastered recordings, with the correction equal to target divided by input spectrum ([US 9654869](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/9654869)).

**Ozone 12** (September 2025) wraps this in two flows. **Auto-Master** is one click. **Custom** lets the user pick one of **35 genre targets** (or load a reference), set a "1-knob LUFS target", toggle which modules the assistant may use, and set **Analysis Time up to 60 s**, ideally on the chorus ([iZotope Learn](https://izotope.com/en/learn/how-to-use-master-assistant-in-ozone); [Sound On Sound](https://www.soundonsound.com/reviews/izotope-ozone-12-advanced)). After analysis, the Assistant View shows macros: **Tonal Balance, Loudness, Dynamic Match, Width Match, Clarity Amount, Stabilizer Amount and Vocal Balance**. Next to them are Gain Match (loudness-compensated A/B, which iZotope says to switch off before export), Relearn, and a target meter drawn as a **blue "tunnel"** with a white line for the input ([iZotope Learn](https://izotope.com/en/learn/how-to-use-master-assistant-in-ozone)). Reviewers note that the module toggles exist because the assistant "can sometimes overburden a track", especially with orchestral material ([MusicRadar](https://www.musicradar.com/music-tech/fx/izotope-ozone-12-advanced-review)). One hands-on test found the result "somewhat clunky" ([WeRaveYou](https://weraveyou.com/2025/09/izotope-ozone-12-review/)). That is the strongest argument for Polish's "suggest only" and "set-then-tweak" modes.

The Tonal Balance Control companion shows how targets are represented: a shaded range per frequency. Its Broad view uses four bands (**20–250 Hz, 250 Hz–2 kHz, 2–8 kHz, 8–20 kHz**) plus a low-end crest-factor indicator. Custom targets can be built from a single file or a whole folder ([TBC 2 Help](https://s3.amazonaws.com/izotopedownloads/docs/tbc2/en/targets-and-views/index.html)). TBC 3 adds target capture that stores spectrum, dynamics and width without keeping the audio, blending of two targets by percentage, and a "Leveled" difference-from-target view ([Sound On Sound TBC 3](https://www.soundonsound.com/reviews/izotope-tonal-balance-control-3)). The newer modules have public behavioural descriptions only. **Clarity** works above **300 Hz** and pulls the average spectrum toward pink noise, with a Tilt control toward brown or white ([SOS Ozone 11](https://www.soundonsound.com/reviews/izotope-ozone-11-advanced)). **IRC IV** limits "the frequency bands contributing most to the peaks" across "dozens of psychoacoustically spaced bands" ([Ozone 9 Maximizer](https://downloads.izotope.com/docs/ozone9/en/maximizer/index.html)). IRC 5 is described only as a faster multiband limiter ([iZotope: Inside Ozone 12](https://www.izotope.com/en/learn/inside-ozone-12)). Nothing public describes the Ozone 12 classifier, its corpus, how the tunnels are computed, how Width Match measures width, or IRC 5 internals, because the Ozone 9–12 manuals returned HTTP 403. Polish therefore copies the architecture (measure → compare to target → write a fixed chain → expose match amounts) and invents its own data.

## Polish's assistant: a fixed chain, original targets, three modes

### The analysis pass captures nine features from up to 60 s

When the user presses **Learn**, the audio thread copies the input into a buffer pre-allocated in `initialize()`. The window is user-set from 10 to 60 s, default 30 s, or the whole file in the standalone app and in Render quality. A background task then computes nine features. Ozone uses the first two directly; the others are Polish's own choices.

The first is the **long-term average spectrum (LTAS)**. Take Matchering-style Mid and Side magnitude spectra of the loudest pieces (rectangular 4096-point frames). Use 3 s pieces inside the excerpt instead of 15 s, because 60 s holds at most four 15 s pieces. Smooth the result to 1/6 octave for display and to the band grid below for target comparison. Normalise it so the mean level from 500 Hz to 2 kHz is 0 dB, so tone is compared independently of loudness.

The other eight features are:

- integrated and short-term loudness, LRA and true peak, measured to BS.1770/EBU rules;
- low-band crest factor: 20log10(peak / RMS) of the 20–250 Hz band over 3 s windows, median taken;
- full-band crest factor, measured the same way;
- side-to-mid energy ratio in dB per crossover band;
- inter-channel correlation per band;
- the maximizer's gain-reduction spectrum: pre-limiter minus post-limiter band energies, taken from a simulated render of the excerpt through the proposed chain;
- the share of samples where the limiter is engaged, which is Ozone 8's "Intensity" definition reused;
- a suggested genre, by nearest-neighbour distance from the measured features to each of the 14 targets. This is a cheap stand-in for a classifier and is shown only as a suggestion.

### Fourteen original genre targets, parametrised rather than sampled

The targets contain no iZotope data. Each one is a small parameter record. The tonal target is `T(f) = −3·log2(f/1 kHz) + tilt·log2(f/1 kHz) + Σ offset_b·w_b(f)` dB: a pink-noise baseline (−3 dB/oct, the same reference Clarity uses), plus a genre tilt, plus six smooth band offsets. The weights `w_b` are raised-cosine bumps on a log-frequency axis that sum to 1 between neighbouring bands. The bands are Polish's own: **Sub 30–60, Low 60–150, Low-mid 150–500, Mid 500–2k, Presence 2–6k, Air 6–16 kHz**. The tunnel is the target ± a per-genre half-width. When a genre target has been calibrated from a folder of references, the tunnel becomes the per-band 10th–90th percentile instead. The table values below are **untested design starting points**. Calibrate them against licensed commercial references before shipping: analyse 10–20 tracks per genre with Polish's own reference-library code and replace each row with the measured medians.

| Genre | Tilt dB/oct vs pink | Sub | Low | Low-mid | Mid | Presence | Air | Tunnel ± dB | LF crest dB | Side/Mid dB (>300 Hz) | Mono below Hz | Default loudness | Maximizer character |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Pop | 0.0 | +1.0 | +1.0 | −1.0 | 0 | +1.0 | +1.5 | 1.5 | 8–11 | −9 | 120 | Streaming | Transparent |
| Electronic/EDM | −0.3 | +3.0 | +2.0 | −2.0 | −0.5 | +0.5 | +1.5 | 1.5 | 6–9 | −8 | 150 | Loud | Punchy |
| Hip-hop/Trap | −0.5 | +4.0 | +2.0 | −1.5 | 0 | +0.5 | +1.0 | 2.0 | 7–10 | −10 | 150 | Loud | Punchy |
| Rock | 0.0 | 0 | +1.0 | 0 | +0.5 | +1.0 | 0 | 2.0 | 9–12 | −10 | 120 | Streaming | Transparent |
| Metal | +0.2 | −1.0 | +0.5 | −1.5 | 0 | +1.5 | +0.5 | 2.0 | 6–9 | −8 | 120 | Loud | Punchy |
| Grunge | −0.3 | −1.0 | +1.0 | +1.0 | +0.5 | 0 | −1.0 | 2.5 | 9–12 | −11 | 120 | Streaming | Warm (slow release) |
| Alternative rock/pop | 0.0 | 0 | +1.0 | −0.5 | 0 | +1.0 | +0.5 | 2.0 | 9–12 | −10 | 120 | Streaming | Transparent |
| Indie rock | −0.3 | −0.5 | +0.5 | +0.5 | 0 | +0.5 | −0.5 | 2.5 | 10–13 | −10 | 100 | Streaming | Warm |
| Indie pop | 0.0 | +0.5 | +0.5 | −0.5 | 0 | +1.0 | +1.0 | 2.0 | 9–12 | −9 | 100 | Streaming | Transparent |
| Folk rock | −0.2 | −1.5 | 0 | +0.5 | +0.5 | +0.5 | 0 | 2.5 | 11–14 | −11 | 100 | Streaming | Warm |
| Country | 0.0 | −1.0 | +0.5 | −0.5 | +0.5 | +1.5 | +1.0 | 2.0 | 10–13 | −10 | 120 | Streaming | Transparent |
| Acoustic | −0.2 | −2.0 | −0.5 | 0 | +0.5 | +0.5 | +0.5 | 3.0 | 12–16 | −9 | 80 | Streaming | Transparent |
| Jazz | −0.4 | −2.0 | 0 | +0.5 | +0.5 | −0.5 | −0.5 | 3.0 | 13–17 | −8 | 80 | Streaming | Transparent |
| Singer-songwriter | −0.2 | −2.0 | 0 | 0 | +0.5 | +1.0 | +0.5 | 3.0 | 12–16 | −11 | 100 | Streaming | Transparent |

Each genre ships **2–3 presets**, as required by PROJECT.md. A preset is a full module state built on that genre's target: **"Clean"** (Streaming target, gentle multiband), **"Loud"** (Loud/Club target, Punchy maximizer, more exciter), and where it makes sense a genre-specific third preset. Suggested third presets: Grunge "Raw Tape-ish" (exciter in tape mode, slow release), Metal "Wall" (tight mono below 150 Hz, presence dynamic EQ), Hip-hop/Trap "808 Focus" (sub dynamic EQ, mono below 150 Hz), EDM "Club" (−8 LUFS, −1 dBTP for club playback), and Jazz/Acoustic/Singer-songwriter "Natural" (multiband off, maximizer only). That gives 37 presets. Store them as versioned TOML or JSON embedded in the binary with `include_str!`. User presets live in `~/.local/share/polish/presets` via `directories` 6.0.0 ([nice-plug README](https://codeberg.org/RustAudio/nice-plug); [crates.io directories](https://crates.io/crates/directories)).

### Loudness targets follow Spotify's published guidance

PROJECT.md fixes three targets. **Streaming** is **−14 LUFS integrated with a −1.0 dBTP ceiling**. **Loud/Club** is **−8 LUFS with a −2.0 dBTP default ceiling**, because Spotify asks for masters below −1 dBTP, and below **−2 dBTP when louder than −14 LUFS**, to survive lossy encoding ([Spotify for Artists](https://support.spotify.com/us/artists/article/loudness-normalization/)). Offer a −1.0 or −0.3 override for club and CD delivery. **Match reference** targets the reference's integrated LUFS as measured by Polish's own meter (or the loudness-weighted mean across several references), with ceiling = max(reference true peak, −1.0 dBTP) clamped to ≤ −0.3. The assistant reaches each target by simulation, not by formula. A background task renders the captured excerpt through the proposed chain, measures integrated LUFS, and adjusts maximizer input gain by the secant method for at most 6 iterations, stopping at ±0.1 LU. This is the same idea as Matchering's four-pass correction loop, which re-measures loudness after a simulated clip ([matchering stages.py](https://github.com/sergree/matchering/blob/master/matchering/stages.py)). Gain needed above **+12 dB** is capped, and the user is warned that the target is unrealistic for the material. The loudness preview button reproduces Spotify's normalisation: gain to −14 LUFS, and in Loud mode its limiter at −1 dB with **5 ms attack / 100 ms decay** ([Spotify for Artists](https://support.spotify.com/us/artists/article/loudness-normalization/)).

### Per-module rules turn the features into settings

The rules below are Polish's original adaptation of the Ozone 8 pattern. Only modules the user has left enabled in the assistant's module mask are touched. Every threshold in this table is a first guess to tune by listening.

| Module | Rule |
|---|---|
| Match EQ | Reference mode only: Matchering curve (next section), Amount from the Tone macro. Bypassed in genre mode. |
| EQ | Correction curve `C(f) = T(f) − LTAS(f)`, smoothed to 1/3 octave and clamped to **±6 dB**. Fit greedily: a low shelf below 120 Hz and a high shelf above 8 kHz absorb the mean of their regions, then up to **6 bells** are placed one at a time on the largest remaining residual area, with Q = f0 / (−3 dB width). Stop when residual RMS is under 0.5 dB. Bands already inside the tunnel get no correction. |
| Dynamic EQ | Up to 2 nodes, placed at the 1/3-octave bands with the largest maximizer gain-reduction share (the Ozone 8 idea). Downward, threshold at the band's 90th-percentile short-term level, ratio 2:1, range −4 dB. |
| Multiband dynamics | Enabled only if full-band crest factor exceeds the genre's upper LF-crest bound + 3 dB. Threshold set so mean gain reduction is **1.5 dB** on the excerpt. Ratio 1.5–2.5:1 by genre. Attack and release interpolated geometrically from the lowest to the highest band (the master_me pattern). |
| Exciter | Enabled if Air is below the tunnel's lower bound after EQ. Drive raised until the 6–16 kHz band reaches the tunnel centre, capped at a mix of 30%. |
| Imager | Per-band width chosen to move the Side/Mid ratio toward the genre target, clamped to 50–150%. Mono below the genre cutoff. |
| Maximizer | Character from the genre. Input gain learned by simulation to the loudness target. Ceiling from the loudness mode. |

### Three user-selectable modes and four macros

**Set-then-tweak** writes all parameters through the GUI's parameter setter as one undo step and shows four macros. Each macro scales a stored "assistant delta" rather than raw parameters, so moving a macro back to its centre always restores the learned state. **Loudness** offsets the target by ±6 LU and re-learns the maximizer gain in the background. **Tone** is an Amount from 0 to 150% applied in dB to the EQ and Match EQ Mid correction curves, `dB_α = α·dB`. **Width** is an Amount on the imager correction and the Match EQ Side curve. **Punch** scales the multiband ratios toward 1:1 or up to 1.5× the learned value, and lengthens attack times by up to 2× to let transients through.

**Suggest only** computes the same settings but writes nothing. The EQ display shows a ghost curve and the other modules show per-module "Apply" buttons that list their deltas.

**Fully automatic** re-runs the analysis continuously on a rolling 30 s window. Changes apply only when the correction moves by more than **0.5 dB** in any band. Changes glide over **10 s**, and the loudness gain may move by at most 1 dB per 10 s. Automatic mode freezes during offline render, so a bounce is deterministic. master_me shows both the appeal and the danger of continuous riding: its leveler uses a 0.4 s window with a silence "brake" ([master_me.dsp](https://raw.githubusercontent.com/trummerschlunk/master_me/master/master_me.dsp)). That is fine for streaming but too fast for music, so Polish rides much more slowly.

## Seven Tier 1 modules built from public, citable DSP

All filters and gain paths run in **f64 internally** on top of nice-plug's f32 buffers, with Transposed Direct Form II biquads. f64 is needed because f32 coefficient quantisation hurts low-frequency, high-Q bells at high sample rates (this is engineering practice, not sourced). Parameters are smoothed in parameter space (f0, Q, gain), and coefficients are recomputed every 32 samples in Eco and every sample for dynamic bands in High, rather than interpolating coefficients directly.

### EQ and Dynamic EQ: RBJ first, matched designs for High quality

The baseline is the RBJ cookbook: `A = 10^(dB/40)`, `w0 = 2πf0/fs`, `α = sin(w0)/(2Q)`, and the shelf `α = sin(w0)/2·sqrt((A+1/A)(1/S−1)+2)`. Use the peaking, low/high shelf, HP/LP, notch and allpass forms exactly as published, normalised by a0 ([RBJ Audio EQ Cookbook](https://www.w3.org/TR/audio-eq-cookbook/)). The bilinear transform cramps responses near Nyquist ([Vicanek 2016](https://www.vicanek.de/articles/BiquadFits.pdf)). Vicanek's matched design fixes this by taking poles from impulse invariance and magnitude-matching the zeros, with closed forms "for modulation where fast coefficient updating is needed". It covers LP, HP, BP and peaking but not shelves ([Vicanek 2016](https://www.vicanek.de/articles/BiquadFits.pdf)). The plan is therefore: RBJ everywhere in Eco; Vicanek-matched bells and HP/LP in High; 2x-oversampled shelves above 8 kHz in High and Render. In Render, a **linear-phase** mode builds a symmetric FIR from the summed band magnitude response (8192 taps, latency 4096 samples) and applies it with `fft-convolver`.

The Polish EQ has 8 bands: band 1 is a low shelf or HP, band 8 a high shelf or LP, bands 2–7 are bells. Ranges are 20 Hz–20 kHz, ±18 dB and Q 0.1–10. HP and LP filters run at 6–48 dB/oct as cascaded Butterworth sections. Each **Dynamic EQ** band is a bell or shelf whose dB gain equals the static gain plus a dynamic delta. The delta comes from a band-passed sidechain (the band's own centre and Q) feeding the same gain computer as the compressor, in downward or upward mode, clamped to a **±12 dB range**.

### Multiband dynamics: LR4 crossovers with allpass compensation

The crossovers are **Linkwitz-Riley 4th order**: two cascaded RBJ Butterworth sections at Q = 0.7071. In a tree split, each lower band also passes through the 2nd-order allpass of every higher crossover, so all bands share one phase response and the dry sum is a pure allpass. This is engineering practice; LSP's "Classic" mode is the published precedent ([LSP MB compressor manual](https://lsp-plug.in/?page=manuals&section=mb_compressor_stereo)). Use **4 bands**, with default crossovers at 120 Hz, 1 kHz and 6 kHz. Render quality uses linear-phase complementary FIR crossovers (HP = delayed delta − LP).

The compressor core follows Giannoulis, Massberg and Reiss ([JAES 2012, AES eLibrary](https://aes2.org/publications/elibrary-page/?id=16354)). It is feed-forward, with a log-domain gain computer: below the knee `y = x`; inside the knee `y = x + (1/R − 1)(x − T + W/2)²/(2W)`; above it `y = T + (x − T)/R`. Smoothing uses the "smooth decoupled" peak detector `y1 = max(x, αR·y1 + (1−αR)x)`, `y = αA·y + (1−αA)·y1`, with `α = exp(−1/(τ·fs))`. **These formulas are recalled, not fetched (the PDF failed to load), so verify them before coding.** Two LSP ideas are cheap and worth adding. A **sidechain tilt** (pink +3 dB/oct or brown +6 dB/oct) stops the bass band dominating detection. **Upward mode** brings up quiet passages ([LSP manual](https://lsp-plug.in/?page=manuals&section=mb_compressor_stereo)). The ranges are threshold −60..0 dB, ratio 1–20:1, knee 0–24 dB, attack 0.1–300 ms and release 5–3000 ms. Optional program-dependent release takes the larger gain reduction of two parallel release paths, one fast (~50 ms) and one slow (~1.5 s).

### Exciter: ADAA waveshapers on the shared crossover

The exciter uses the same 4-band crossover. Each band has its own drive, mix and curve, under Polish's own names: **Tube** (asymmetric `tanh(x+b) − tanh(b)`, which produces even harmonics), **Tape** (symmetric tanh) and **Soft** (cubic soft clip). A **5 Hz DC blocker** follows any asymmetric curve. Aliasing is controlled with first-order ADAA: `y = (F1(x[n]) − F1(x[n−1]))/(x[n] − x[n−1])`, falling back to `f((x[n]+x[n−1])/2)` when the difference is below 1e−5 ([Chowdhury ADAA notebook](https://ccrma.stanford.edu/~jatin/Notebooks/adaa.html)). The tanh antiderivative is `ln cosh x`, and numerically stable evaluation of it is needed ([Vicanek AADistortion](https://www.vicanek.de/articles/AADistortion.pdf)). Use `|x| + ln1p(exp(−2|x|)) − ln 2`. First-order ADAA alone leaves residual aliasing, and ADAA plus 2x oversampling is the suggested middle ground ([Chowdhury ADAA notebook](https://ccrma.stanford.edu/~jatin/Notebooks/adaa.html)). So the plan is: Eco uses ADAA1 alone, High uses ADAA1 plus 2x polyphase IIR halfbands, and Render uses 4x linear-phase FIR halfbands. ADAA adds a half-sample delay, so delay the dry path to match.

### Imager: mid/side per band, with mono bass

Encode `M = (L+R)/2`, `S = (L−R)/2` (Matchering's own convention is `side = mid − R`) ([matchering dsp.py](https://github.com/sergree/matchering/blob/master/matchering/dsp.py)). Scale S per crossover band by a width from 0 to 200%, then decode `L = M+S`, `R = M−S`. Mono bass is an LR4 high-pass on S at 0–300 Hz, default from the genre table. The correlation meter computes `ΣLR / sqrt(ΣL²·ΣR²)`, one-pole averaged over 300 ms per band and guarded against silence. All of this is engineering practice with no fetched source. Decorrelated "stereoize" widening is deferred to Phase 2.

### Maximizer: a lookahead limiter with true-peak detection

The Signalsmith design is correct by construction. Compute the required gain `min(1, ceiling/|x|)` per sample, take a **moving minimum over the lookahead window**, apply release, then smooth with **stacked box filters whose total length does not exceed the lookahead**, and multiply the audio, which is delayed by the same lookahead. Attack equals lookahead. The example settings are 5 ms attack, 15 ms extra hold and 40 ms release ([Signalsmith limiter](https://signalsmith-audio.co.uk/writing/2022/limiter/)). Implement the moving minimum as a monotonic deque in a fixed ring buffer (O(1) amortised, allocation-free), use **3 box stages**, and keep the running sums in f64.

**True peak**: compute the required gain from the maximum |x| across 4 polyphase-interpolated phases per base-rate sample, using the BS.1770-5 Annex 2 48-tap, 4-phase filter. The first phase-0 taps are 0.0017089843750, 0.0109863281250, −0.0196533203125…; copy all four phases verbatim from the PDF ([ITU-R BS.1770-5](https://www.itu.int/dms_pubrec/itu-r/rec/bs/R-REC-BS.1770-5-202311-I!!PDF-E.pdf)). Follow with an oversampled safety clipper, because smoothing that is too long, or IIR smoothing, lets residual overs through ([Signalsmith limiter](https://signalsmith-audio.co.uk/writing/2022/limiter/)).

The **characters** are Polish's own. **Transparent** uses release 40 ms with an adaptive second stage. **Punchy** adds an ADAA soft clipper absorbing up to 2 dB before the limiter. **Warm** uses a slow release modelled on Hyrax: a 7 Hz hold low-pass and a 0.267 Hz release low-pass, max-combined. An optional slow "leveling" pre-stage, an infinite-ratio rider in the style of LSP's ALR, takes the average-level work off the peak stage ([LSP Limiter manual](https://lsp-plug.in/?page=manuals&section=limiter_stereo)). Stereo link runs from 0 to 100%. Lookahead is **1 ms with sample-peak detection in Eco, 5 ms with 4x true-peak detection in High, and 5 ms with 8x detection plus fully oversampled gain application in Render**.

### Metering: compute LUFS and true peak exactly to BS.1770-5 and EBU

**K-weighting** at 48 kHz uses a pre-filter with `b = [1.53512485958697, −2.69169618940638, 1.19839281085285]`, `a = [1, −1.69065929318241, 0.73248077421585]`, followed by the RLB high-pass with `b = [1, −2, 1]`, `a = [1, −1.99004745483398, 0.99007225036621]`. Loudness is `−0.691 + 10·log10(Σ Gi·zi)` with G = 1.0 for L and R. Integrated loudness uses 400 ms blocks at 75% overlap, with an absolute gate at −70 LUFS and a relative gate at −10 LU ([ITU-R BS.1770-5](https://www.itu.int/dms_pubrec/itu-r/rec/bs/R-REC-BS.1770-5-202311-I!!PDF-E.pdf)). Momentary loudness is a 0.4 s rectangular window, short-term is 3 s ungated, and the display updates at ≥10 Hz. Compliance requires ±0.1 LU (a 1 kHz stereo sine at −23 dBFS reads −23.0 LUFS) and true peak within +0.2/−0.4 dB ([EBU Tech 3341](https://tech.ebu.ch/docs/tech/tech3341.pdf)). LRA is the 10th–95th percentile spread of 3 s short-term values, gated at −70 LUFS absolute and −20 LU relative ([EBU Tech 3342](https://tech.ebu.ch/docs/tech/tech3342.pdf)).

Do not hand-roll the meters. The **ebur128 0.1.11** crate passes all Tech 3341/3342 tests, supports any sample rate, and does true-peak scanning ([ebur128 README](https://github.com/sdroege/ebur128)). Run it on the analysis thread, not in `process()`, because its allocation behaviour has not been verified. Polish's own K-filter, used by the assistant and gain match, must re-derive coefficients per sample rate. The libebur128 analog prototype is roughly a 1681.97 Hz shelf at +4 dB and a 38.135 Hz high-pass; these values are recalled, so verify them against ebur128's output. The spectrum display uses a 4096-point (at 48 kHz) Hann-windowed realfft with 75% overlap on the GUI side, 1/6-octave smoothing, and the reference curve overlaid after loudness normalisation.

## Matchering ports cleanly, and three changes make it real-time

### Exact constants from Matchering 2.0.6

Matchering is about 2,000 lines of Python. The whole DSP core is in `stages.py`, `match_levels.py`, `match_frequencies.py`, `hyrax.py` and `dsp.py`, and runs offline in float64 at 44.1 kHz ([matchering repo](https://github.com/sergree/matchering)). The constants below are quoted from `defaults.py` and `utils.py` at HEAD `f3ff9ef`. The derived filter coefficients were recomputed for this report.

| Constant | Value | Role |
|---|---|---|
| `internal_sample_rate` | 44100 | everything resampled here (resampy, default filter) |
| `max_length` | 900 s | file limit |
| `max_piece_size` | 15 s = 661500 samples | level-matching pieces (about 8 bars at 128 BPM) |
| `threshold` | (2¹⁵ − 61)/2¹⁵ = 0.998138427734375 ≈ **−0.01618 dBFS** | limiter / normalisation ceiling (sample peak) |
| `min_value` | 1e−6 | division floor |
| `fft_size` | 4096 | STFT and FIR length |
| `lin_log_oversampling` | 4 | log grid = 8193 points, 21.533 Hz–22.05 kHz |
| `rms_correction_steps` | 4 | correction passes |
| `lowess_frac` / `lowess_it` / `lowess_delta` | 0.0375 / 0 / 0.001 | about 307-point (~0.375 octave) neighbourhood |
| `clipping_samples_threshold` / `limited_samples_threshold` | 8 / 128 | warnings only |
| Limiter `attack` / `hold` / `release` | 1 ms / 1 ms / 3000 ms | `ms_to_samples = int(fs·ms·1e−3)` → 44 samples |
| `attack_filter_coefficient` | −2 | one-pole `exp(−2/44)` = **0.955563** |
| `hold_filter_coefficient` (order 1) | 7 Hz | b0 = b1 = **0.000498417**, a1 = **−0.999003166** |
| `release_filter_coefficient` (order 1) | 800 → 800/3000 = 0.2667 Hz | b0 = b1 = **1.89964e−5**, a1 = **−0.999962007** |
| Attack max-filter size | 2·make_odd(44) − 1 = **89** | centred sliding max |

Sources: [defaults.py](https://github.com/sergree/matchering/blob/master/matchering/defaults.py), [utils.py](https://github.com/sergree/matchering/blob/master/matchering/utils.py), [hyrax.py](https://github.com/sergree/matchering/blob/master/matchering/limiter/hyrax.py). The first-order Butterworth is `K = tan(π·fc/fs)`, `b0 = b1 = K/(1+K)`, `a1 = (K−1)/(K+1)`.

### The algorithm, step by step

**Level.** Peak-normalise the reference: if `max|ref| < threshold`, set `coef = max(1e−6, max/threshold)` and divide the reference by it. Keep `coef` as `final_amplitude_coefficient`. Convert both files to M/S and cut each into `divisions = int(N/661500) + 1` equal pieces of `int(N/divisions)` samples, dropping the tail. Compute per-piece Mid RMS. `average_rms` is the quadratic mean of the piece RMS values. The "loudest" pieces are those with RMS ≥ `average_rms`, and `match_rms` is the quadratic mean over the loudest. Multiply target Mid and Side, and the extracted loudest pieces, by `ref_match_rms / max(1e−6, tgt_match_rms)`. Side pieces use the Mid-selected indices ([match_levels.py](https://github.com/sergree/matchering/blob/master/matchering/stage_helpers/match_levels.py)).

**Frequency.** For Mid and Side separately, take `scipy.signal.stft` with a **boxcar window, 4096 points, no overlap**, and average the magnitudes over pieces and frames to get 2049 bins. Floor the target at 1e−6 and take the **linear** ratio ref/target. Interpolate that ratio with a cubic spline onto `fs/2·logspace(log10(4/4096), 0, 8193)`. Smooth it with LOWESS against `linspace(0,1,8193)` (frac 0.0375, it 0, delta 0.001). Interpolate back to the linear grid with a cubic spline, extrapolating at the bottom. Set bin 0 = 0 and bin 1 = the raw ratio. Take `irfft` to get 4096 samples, apply `ifftshift`, and multiply by a symmetric Hann window `0.5 − 0.5cos(2πn/(N−1))`. Convolve with `fftconvolve(..., "same")` ([match_frequencies.py](https://github.com/sergree/matchering/blob/master/matchering/stage_helpers/match_frequencies.py)). The author reports that LOWESS on a log axis was essential: without it the filter produced audible artifacts. Separate Mid and Side filters give "stereo width matching for free" ([Habr](https://habr.com/ru/post/709120/)).

**Correction and finish.** Run four passes. Each pass hard-clips a copy of the result's Mid at **±1.0** (not at `threshold`), re-measures loudest-piece RMS with the target's piece grid, and multiplies the result by `ref_match_rms / max(1e−6, rms)`. The clipped copy is used only for measurement. Then apply Hyrax and multiply by `final_amplitude_coefficient` ([stages.py](https://github.com/sergree/matchering/blob/master/matchering/stages.py)).

**Hyrax.** Rectify linked across channels: `r = max(|L|, |R|)` floored at threshold, divided by threshold. The hard-clip envelope is `1 − 1/r`. The attack envelope is an 89-sample centred max followed by a `filtfilt` of the 0.955563 one-pole. The hold/release envelope applies a trailing 44-sample max to the attack stage's max-filtered signal, then the 7 Hz low-pass, then the 0.267 Hz low-pass on `max(slided, hold)`, and takes the max of the two. Final gain = `1 − max(hard, attack, release)`. The hard-clip term guarantees no sample peak exceeds the threshold ([hyrax.py](https://github.com/sergree/matchering/blob/master/matchering/limiter/hyrax.py)).

**Rust porting requirements.** scipy's `interp1d(kind="cubic")` is a **not-a-knot cubic spline** (`make_interp_spline(k=3)`), so implement that exactly. Write LOWESS by hand (about 60 lines): tricube weights, local linear fit over `ceil(frac·n)` nearest neighbours, it = 0, and statsmodels' delta skipping. Use realfft for the STFT and irfft, and rubato for the 44.1 kHz resample. Validate against Python on test files with a **golden-file test** (per-bin FIR difference < 0.01 dB, output RMS within 0.05 dB), because bit-exactness with scipy has not been confirmed.

### Real-time adaptation: learn offline, convolve live

Matchering's model is one static curve and one gain per track, with no clamping and no true peak ([defaults.py](https://github.com/sergree/matchering/blob/master/matchering/defaults.py)). No Rust, C++ or real-time port of its EQ exists; the only real-time derivative is a limiter-only JSFX clone ([JClones_Hyrax](https://github.com/JClones/JSFXClones/blob/master/JClones_Hyrax.md)). Polish's adaptation has five parts.

**1. Reference analysis.** Run once per reference file, in a background task: decode with symphonia, resample to 44.1 kHz with rubato, then compute and store a **reference-library entry**. The entry holds a version field, `final_amplitude_coefficient`, Mid `match_rms`, Mid and Side 2049-bin average spectra, plus Polish's own integrated LUFS, true peak, LRA, LF crest and per-band Side/Mid. It is about 20 KB of floats and stores no audio, as PROJECT.md requires. It keeps an optional path back to the audio for reference playback.

**2. Target learning.** The Learn pass runs the full Matchering level, frequency and four-pass correction pipeline on the captured excerpt, resampled to 44.1 kHz, inside a background task. For excerpts shorter than 15 s the whole excerpt is one piece, as in Matchering itself. Optionally, accumulate per-piece RMS and summed spectra during playback, so the loudest subset can be re-selected without storing audio.

**3. Curve to filter.** Evaluate the smoothed curve (a function of Hz) on the host's FFT grid, holding the last value above 22.05 kHz. **Clamp it to ±12 dB** and floor the target spectrum at peak − 60 dB before taking the ratio. Both are deliberate deviations from Matchering; tune the floor by ear. FIR length is **4096 at 44.1/48 kHz, 8192 at 88.2/96 kHz and 16384 at 176.4/192 kHz**, so frequency resolution stays roughly constant. Latency is N/2, for example **2048 samples ≈ 42.7 ms at 48 kHz**. Convolve Mid and Side with `fft-convolver` 0.4.0, which is real-time safe and allocates only in `init()` ([fft-convolver README](https://github.com/neodsp/fft-convolver)). Swap kernels with a 50 ms crossfade between two convolver instances. Eco quality instead fits the curve with the EQ fitter from the assistant (2 shelves + 6 bells), giving zero latency at the cost of approximation.

**4. Level.** The Matchering gain is not applied as a separate stage. It becomes the maximizer's target. In "Match reference" loudness mode the assistant reaches the reference's LUFS through the simulation loop. A "Matchering-faithful" switch, available in the standalone app only, runs the exact offline pipeline including Hyrax and the reference-peak rescale. That switch doubles as the golden test of the port.

**5. Hyrax in real time.** Delay the audio by at least the attack filter's effective length. Replace the centred max with a causal max over the lookahead window, replace `filtfilt` with two causal one-pole passes plus a ramp that completes before the peak leaves the delay line, and keep a delayed hard-clip max term to guarantee the ceiling. The hold and release filters are already causal and port directly; recompute `K` per host rate. This becomes the maximizer's **Warm** release law rather than a second limiter.

### Multi-reference averaging and the Amount slider

Matchering accepts exactly one reference and has no amount control ([core.py](https://github.com/sergree/matchering/blob/master/matchering/core.py)), so both features are Polish's own design. **Multi-reference** works in three steps. First, loudness-equalise each reference by scaling its spectra by `common_rms / match_rms_i`, so a loud reference does not dominate. Second, average the spectra as a weighted **geometric mean**, `R(f) = exp(Σ wᵢ·ln Rᵢ(f))`, which is an average in dB and preserves tonal shape better than an arithmetic mean. Third, average the level as `exp(Σ wᵢ ln rmsᵢ)`. Then run the unchanged ratio → LOWESS → FIR pipeline. Weights are equal in Phase 1. With three or more references, the per-bin min/max (or 10th–90th percentile) of the loudness-equalised reference curves becomes the display tunnel, which is the open equivalent of a TBC custom target.

**Amount** α ∈ [0, 1] applies after smoothing and before `irfft`: `H_α(f) = H(f)^α`, so the curve scales proportionally in dB. At α = 0, H = 1 and the windowed `irfft` is a centred delta, an exact bypass with the same latency. Do not wet/dry-crossfade the audio, because that gives `|1 − α + αH|` rather than a dB-proportional curve. Expose **separate Amounts for Mid EQ (Tone), Side EQ (Width) and Level**, since Matchering already keeps `mid_fir`, `side_fir` and `rms_coefficient` separate ([stages.py](https://github.com/sergree/matchering/blob/master/matchering/stages.py)). These Amounts feed straight into the Tone and Width macros. No published evaluation of multi-reference averaging exists, so A/B the geometric-mean and per-curve-dB-average orders by ear.

## nice-plug, egui and lock-free queues define the Rust stack

### Pick nice-plug over upstream nih-plug, and settle the GUI question with egui

PROJECT.md names nih-plug. That should change. Upstream nih-plug calls itself **"in maintenance mode"**, has never been published to crates.io, and its README now points to a community fork ([nih-plug README](https://github.com/robbert-vdh/nih-plug)). That fork is **nice-plug** (`nice_plug` 0.4.2 on crates.io, Codeberg RustAudio, ISC licence, MSRV 1.88). It keeps the nih-plug API: CLAP and VST3 export, `nice_export_standalone`, `#[persist]` serde state, `BackgroundTask` / `execute_background`, `set_latency_samples`, `assert_process_allocs` and `cargo xtask bundle`. It calls itself "experimental" after breaking changes in 0.4.0 ([nice-plug README](https://codeberg.org/RustAudio/nice-plug); [CHANGELOG](https://codeberg.org/RustAudio/nice-plug/src/branch/main/CHANGELOG.md)), so **pin exact versions** (`=0.4.2`). **truce** 6.3.0 is the alternative to keep in mind. It has resizable editors on every backend, an `AudioTap` for analyzers, TOML presets and validator tooling, but only about 6.5k downloads and fast-moving major versions ([truce README](https://github.com/truce-audio/truce)).

For the GUI, **egui** wins: nice_plug_egui 0.6.0 tracks egui 0.37.0 and egui-baseview 0.9.0 and adds a configurable refresh-poll interval. Vizia's plugin adapter, `vizia-plug`, is third-party, pinned to a vizia git revision and `nice-plug-core 0.1.4`, builds with nightly, and pulls in Skia (`skia-safe` 0.99) and baseview 0.2.2. That risks two baseview versions in one binary, which nice-plug explicitly warns against ([vizia-plug](https://github.com/vizia/vizia-plug); [vizia Cargo.toml](https://github.com/vizia/vizia/blob/main/Cargo.toml); [nice-plug CHANGELOG](https://codeberg.org/RustAudio/nice-plug/src/branch/main/CHANGELOG.md)). Expect to custom-draw everything with egui's `Painter`: knobs, the EQ curve with nodes, the tunnel and the meters. Use a dark charcoal `Visuals` with a teal accent. Nobody documents plugin GUIs well in any of these toolkits ([nice-plug README](https://codeberg.org/RustAudio/nice-plug)).

| Purpose | Crate and version (crates.io, Nov 2026) |
|---|---|
| Framework | `nice_plug` =0.4.2, `nice_plug_egui` =0.6.0 (egui 0.37.0, egui-baseview 0.9.0, baseview 0.4.x) |
| FFT | `realfft` 3.5.1 on `rustfft` 6.4.1 |
| Convolution | `fft-convolver` 0.4.0 |
| Resampling | `rubato` 5.0.1 |
| Loudness | `ebur128` 0.1.11 |
| Decode / encode | `symphonia` 0.6.1; `hound` 3.5.1 (WAV, unmaintained but stable); `flacenc` 0.5.1 |
| Real-time transport | `rtrb` 0.4.1 (SPSC), `triple_buffer` 9.0.0, `atomic_float` 1.1.0 |
| Denormals | `no_denormals` 0.3.0 (the framework's flush-to-zero is "technically UB") |
| Paths | `directories` 6.0.0 |
| Avoid | `dasp` (last release 2020), `fundsp` in the signal path, the `biquad` crate (hand-roll TDF-II and matched filters instead) |

Sources: [Rust ecosystem crates.io queries](https://crates.io/api/v1/crates/realfft), [ebur128 README](https://github.com/sdroege/ebur128), [fft-convolver README](https://github.com/neodsp/fft-convolver), [nice-plug Cargo.toml](https://codeberg.org/RustAudio/nice-plug/src/branch/main/crates/nice-plug/Cargo.toml). The serde, serde_json/toml and file-dialog crate versions were not researched; pick current releases.

### Four threads, no allocation on the audio path

The workspace has three crates. `polish-dsp` holds all modules, the Matchering port and the assistant, with no framework dependency, so it can be tested headless and reused offline. `polish-plugin` is the nice-plug wrapper, the egui editor and the standalone. `polish-cli` is optional, a thin offline renderer used for golden tests. The plugin runs four threads.

The **audio thread** runs `process()`. It handles the fixed chain, smoothed parameters, and a pre-allocated Learn capture buffer (60 s × 2 ch at the host rate; about 23 MB at 48 kHz). It pushes input and output frames into an rtrb ring sized for 1 s, dropping data when the ring is full. It pops DSP updates (FIR kernels, assistant parameter bundles) from a second rtrb ring, and sends old kernels back on a third ring to be freed elsewhere. It never locks, allocates, logs or formats.

The **analysis thread** is a long-lived `std::thread` started in `initialize()` and joined on drop. It runs ebur128 for input and output, the spectrum FFTs, gain-match measurements, gain-reduction histories and the automatic-mode updates. It publishes one frame per GUI tick through `triple_buffer`.

**Background tasks** (`execute_background`) handle reference decoding and analysis, the Matchering learn step, and chain simulation for loudness learning.

The **GUI thread** runs egui at 60 fps, holds the undo/redo history (state snapshots of up to 100 entries, pushed on gesture end) and the A/B/C/D slots, and writes parameters only through the parameter setter, so the host sees automation.

Snapshots and the reference-library selection are `#[persist]` serde fields, so they travel with the DAW project ([nice-plug README](https://codeberg.org/RustAudio/nice-plug)). Turn on `assert_process_allocs` in every debug build and in CI ([nice-plug Cargo.toml](https://codeberg.org/RustAudio/nice-plug/src/branch/main/crates/nice-plug/Cargo.toml)).

**Level-matched bypass** applies to the bypassed signal a gain equal to the difference between the output and input short-term LUFS, smoothed over 3 s. It affects monitoring only and is ignored during offline render, which avoids Ozone's "turn Gain Match off before export" trap. **Reference playback** streams the decoded reference from memory, looped, and loudness-matched to the output's short-term LUFS. Every module reports gain reduction through an `AtomicF32` that the GUI reads.

### Quality modes trade CPU and latency

| Module | Eco | High (default) | Render (offline / bounce) |
|---|---|---|---|
| EQ | RBJ, coefficient update every 32 samples | Vicanek-matched bells, 2x shelves > 8 kHz | Linear-phase 8192-tap FIR |
| Dynamic EQ | RBJ every 32 samples | per-sample update | per-sample + 2x |
| Multiband | LR4, no lookahead | LR4 + allpass compensation, 2 ms lookahead | linear-phase FIR crossovers |
| Exciter | ADAA1 | ADAA1 + 2x IIR halfband | 4x FIR halfband + ADAA1 |
| Match EQ | IIR fit (0 latency) | 4096-tap FIR (N/2 latency) | same, larger N at high rates |
| Maximizer | 1 ms, sample peak | 5 ms, 4x true peak | 5 ms, 8x true peak, oversampled gain |

The quality switch changes the latency reported to the host, through `set_latency_samples` (and `request_restart` if needed) ([nice-plug process.rs](https://codeberg.org/RustAudio/nice-plug/src/branch/main/crates/nice-plug-core/src/context/process.rs)). "Render" applies automatically when the host processes offline, and can also be forced. Whether REAPER and Bitwig accept a mid-session latency change cleanly is untested.

### Linux means X11, even under Wayland

baseview's Linux backend is x11rb/xcb only. The issue to add Wayland support has been open since 2022, and a **host-scaling bug on X11 (#359)** opened in October 2026 and is still open ([baseview Cargo.toml](https://github.com/RustAudio/baseview/blob/master/Cargo.toml); [baseview issues](https://github.com/RustAudio/baseview/issues?q=wayland)). Polish therefore embeds through X11, using XWayland on Wayland desktops. It implements its own persisted **100/125/150/200% scale** (which PROJECT.md already asks for) rather than trusting the host, and should be tested on KDE and GNOME under XWayland in both REAPER and Bitwig, including the NVIDIA GL path. The standalone uses nice-plug's own standalone (JACK, or ALSA via cpal; PipeWire through its JACK or ALSA compatibility layers), with the same baseview window and no winit ([nice-plug README](https://codeberg.org/RustAudio/nice-plug)). The PROJECT.md workflow of "drag in song + references, export WAV/FLAC" then lives inside the editor. Load files through a picker. Drag-and-drop support in baseview on X11 is unverified. Render in a background task with a second engine instance at the file's sample rate, decoding with symphonia and writing with hound or flacenc.

## Open-source tools supply the patterns, and Tier 2 follows them

**master_me** (GPL-3.0, Faust/DPF) is built for streaming, not mastering, but it contributes three patterns worth reusing. First, **every dynamics threshold is an offset from the LUFS target**: the knee compressor threshold is target − 6, and the limiter threshold is target + 6. Changing the loudness target therefore rescales the whole chain, which is exactly what Polish's Loudness macro needs. Second, an **8-band M/S multiband configured by only its lowest and highest bands**: the low band is 15 ms / 150 ms with offset −6, the high band 3 ms / 30 ms with offset −12, and the bands between are interpolated, with attack and release interpolated geometrically. Third, gain applied through **cascaded shelf filters instead of band-split-and-sum** ([master_me repo](https://github.com/trummerschlunk/master_me); [master_me.dsp](https://raw.githubusercontent.com/trummerschlunk/master_me/master/master_me.dsp)). It has no lookahead and no true peak, which is what Polish adds.

**LSP** contributes the three crossover modes (Classic IIR + allpass, Modern dynamic shelves, Linear Phase), sidechain pink/brown boost, upward and "boosting" modes, per-band lookahead with latency compensation, and a limiter with interpolation × envelope "shapes", Lanczos oversampling up to true peak, and ALR ([LSP MB compressor](https://lsp-plug.in/?page=manuals&section=mb_compressor_stereo); [LSP Limiter](https://lsp-plug.in/?page=manuals&section=limiter_stereo)). LSP's licence was not verified (the manual footer says "All rights reserved"), so borrow its ideas only until its LICENSE file has been read. **Airwindows** is MIT and therefore GPL-compatible, and is a source to read for head bump and "brightness compression" ([Airwindows ToTape9](https://www.airwindows.com/totape9/)). **ChowTape** is GPLv3 and can legally be ported with attribution. Its chain is the template for the Tier 2 tape module: input filters with a "Makeup" path so sub-bass bypasses saturation → pre-emphasis → compression → Jiles-Atherton hysteresis (RK2/RK4 in real time, NR8 for Render) → post-emphasis, the exact inverse of the pre-emphasis → loss filters tied to tape speed (3.75–30 ips), with wow/flutter off by default for mastering ([ChowTape Manual](https://ccrma.stanford.edu/~jatin/chowdsp/Products/ChowTapeManual.pdf); [AnalogTapeModel](https://github.com/jatinchowdhury18/AnalogTapeModel)).

The other Tier 2 techniques have clear public starting points, all needing original implementation.

The **Vintage Comp** should use an opto model. Its release has two stages, a quick first half and a full recovery of **1–15 s** that depends on level and program material, combined with a gamma curve from detector level to gain ([Sound On Sound WA-2A](https://www.soundonsound.com/reviews/warm-audio-wa-2a); [UA LA-2A](https://www.uaudio.com/uad-plugins/compressors-limiters/uad-la-2a.html)).

The **Vintage EQ** should copy the Pultec-style low shelf: a boost shelf and a cut shelf at offset frequencies with unequal gain, which produces a bump near 80 Hz and a dip near 200 Hz at a 30 Hz setting. The Pultec's ranges are boost +13.5 dB and cut −17.5 dB at 20, 30, 60 and 100 Hz ([Vintage King](https://vintageking.com/products/pultec-eqp-1a-program-equalizer); [UA WebZine](https://uaudio.com/webzine/2004/july/text/content4.html)).

**Impact** should be the SPL-style differential envelope computed in dB. Positive `delta = env_fast − env_slow` drives attack gain, a second follower pair drives sustain, the result is clamped to ±12 dB, and it runs per crossover band, with longer follower times in the low bands ([Barry Rudolph](https://barryrudolph.com/mix/transient.html); [KVR](https://www.kvraudio.com/forum/viewtopic.php?p=6509384)).

**Bass control** has three parts. The first is a Side-only high-pass mono-maker. The second is a dynamic low shelf that reuses the dynamic EQ code. The third is psychoacoustic bass: band-pass 40–120 Hz, a Chebyshev waveshaper limited to **3 harmonics** (more harmonics degrade quality), then band-pass 120–400 Hz ([UPC thesis](https://upcommons.upc.edu/entities/publication/53beaf2b-6dbb-4628-b2f4-e8549f05184f/full)). The frequency-shift approach to psychoacoustic bass is patented ([US9794688B2](https://patents.google.com/patent/US9794688)), so avoid it.

The **resonance tamer** follows behaviour described in Soothe2's manual. Depth works as a sensitivity rather than a fixed dB amount, Selectivity sets a peak-prominence threshold, attack and release get faster with frequency, Soft and Hard modes differ in level dependence, and Delta lets the user hear what is removed ([soothe2 manual](https://oeksound.com/manuals/soothe2/)). A reasonable original design: a 4096-point STFT with 75% overlap; prominence = bin dB minus a 1/3-octave smoothed envelope; reduction = `depth·max(prominence − threshold, 0)`; per-bin one-pole smoothing whose time constants shrink as frequency rises.

The **spectral shaper** is the same engine above 300 Hz, pulling toward a pink line with a tilt, which is the behaviour public sources give for Clarity ([SOS Ozone 11](https://www.soundonsound.com/reviews/izotope-ozone-11-advanced)).

**Adaptive tonal balance** is the assistant's EQ rule run continuously, with the slow, hysteretic update already specified for automatic mode.

On the research side, **DeepAFx-ST** predicts effect parameters from an input and a reference by backpropagating through differentiable effects ([arXiv 2207.08759](https://export.arxiv.org/abs/2207.08759)). It is the obvious later upgrade path for the assistant, perhaps as an ONNX model, but Phase 1 does not need it.

## Phase 1 builds in thirteen ordered slices

Each slice ends with a check that runs, and an update to WORKPLAN.md. The order front-loads the pieces everything else depends on: metering, the maximizer and the analysis plumbing.

| # | Slice | Done when |
|---|---|---|
| 0 | Update PROJECT.md: nice-plug =0.4.2 instead of nih-plug; egui GUI; fixed chain order; the targets table above | Decisions recorded and confirmed by the user |
| 1 | Workspace (`polish-dsp`, `polish-plugin`); pass-through plugin exporting CLAP + VST3 + standalone; `assert_process_allocs` on in debug | Loads in REAPER on X11 and XWayland; clap-validator passes |
| 2 | Threads and transport: analysis thread, rtrb rings, triple_buffer, ebur128 meters (M/S/I, LRA, TP); egui shell with dark-teal theme and 100–200% scale | EBU Tech 3341/3342 test signals read within tolerance in the plugin's meters |
| 3 | Maximizer: deque moving minimum, 3-stage box smoothing, 4x true-peak detection with BS.1770 taps, safety clipper, characters, GR meter, latency reporting | Pink noise driven +20 dB never exceeds the ceiling on an independent 8x TP measurement |
| 4 | EQ (8 bands, RBJ then matched) + spectrum analyzer + curve editor | Magnitude response matches the analytic curve within 0.1 dB at 48/96 kHz |
| 5 | Crossover (LR4 + allpass) → Multiband dynamics → Dynamic EQ (shared detector) | Dry crossover sum is flat within 0.01 dB; compressor static curve matches the gain computer |
| 6 | Imager (per-band M/S, mono bass, correlation) and Exciter (ADAA, oversampling, DC blocker) | Width at 100% is null-identical to the input; the 2x-oversampled exciter's aliasing products sit below −90 dBFS on a 10 kHz sine |
| 7 | Matchering port in `polish-dsp` (spline, LOWESS, FIR, correction loop, Hyrax) plus a golden CLI | Matches Python Matchering 2.0.6 output on 3 test pairs within the tolerances above |
| 8 | Real-time Match EQ: reference library (analyse, save, load), Learn excerpt, FIR via fft-convolver with crossfade, multi-reference geometric mean, Mid/Side/Level Amounts | Amount 0% nulls against the dry signal delayed by N/2; library entries reload without the audio |
| 9 | Assistant: capture, features, genre targets, module rules, loudness learning by simulation, module mask, the three modes, four macros | On 5 test songs, the output lands within ±0.5 LU of the target and under the ceiling; suggest-only mode changes nothing |
| 10 | Workflow: level-matched bypass, reference playback, A/B/C/D, undo/redo | Bypass loudness difference < 0.5 LU short-term; snapshots survive a project reload |
| 11 | Presets: 37 genre presets, user save/import/export (versioned TOML/JSON) | All presets load and render with no overs |
| 12 | Quality modes and offline auto-Render; standalone file in → WAV/FLAC out | Render output is deterministic (two renders are bit-identical) |
| 13 | REAPER regression via the MCP bridge: render a project, measure loudness, compare with ebur128 | Reported LUFS/TP match within 0.1 LU / 0.2 dB |

The following are unverified and must be tested before anyone relies on them.

**Formulas to check against sources:**
- The Giannoulis gain-computer and detector equations (recalled; the paper did not load).
- The closed-form peaking numerator in Vicanek section 4.4.
- The libebur128 analog K-filter prototype values.
- The full 48-tap BS.1770 true-peak table (copy it from the PDF).
- Whether `ebur128` allocates per call.

**Data that needs calibration by measurement or listening:**
- Every number in the genre target table.
- The LF crest ranges, which use a scale Polish defines and which is not comparable to Ozone 8's −1..14.
- The assistant's thresholds: the ±6 dB EQ clamp, the 1.5 dB mean gain reduction, the 0.5 dB auto-mode hysteresis, and the 30% exciter cap.
- The ±12 dB Match EQ clamp and the −60 dB spectrum floor.
- The geometric-mean versus per-curve multi-reference averaging order.
- Whether the Hyrax-derived release reads as "warm".

**Platform behaviour to test:**
- Whether hosts accept live latency changes.
- File drag-and-drop in baseview on X11.
- HiDPI behaviour under baseview issue #359.
- nice-plug's 0.4.x API stability.
- The LSP licence.
- Whether Apple's −16 LUFS and YouTube's −14 LUFS figures still hold (both are third-party-reported).

## Conclusion

The research changes what "AI mastering" means for this project. The parts of Ozone's assistant that users actually feel (a target tunnel, a fitted EQ, crest-factor-gated dynamics, loudness learned to a number, and a handful of "match amount" macros) are deterministic signal processing that Polish can implement, test and explain. The neural-network parts (genre classification, stem-aware vocal balance, IRC 5) are either replaceable by a user choice or out of scope. Polish's real advantage is transparency, not imitation. Its targets are editable data built from the user's own reference library, its Matchering core is verifiable against a public reference implementation, and its "suggest only" mode answers the most common complaint reviewers make about Ozone's assistant.

The highest-risk decisions are not DSP decisions. The risks are calibration, meaning genre targets that sound right, and platform maturity: a framework that calls itself experimental, X11-only plugin windows, and host latency handling. Pin versions, keep `polish-dsp` free of framework dependencies so it can be tested headless or moved to another framework, and treat every number in the targets table as a hypothesis until it has been measured against real references.
