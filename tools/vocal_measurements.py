#!/usr/bin/env python3
"""Draws one before/after graph per Polish Vocal control from the renders of the standard test voice.

Run `cargo test -p polish-vocal --release -- --ignored render_measurements` first; it writes
target/vocal-measurements/<control>.{before,after}.f32 (48 kHz mono, little-endian f32).
PNGs go to plugins/vocal/measurements/. Level controls show the 50 ms RMS over time; tone controls
show the long-term spectrum.
"""
from pathlib import Path

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np

RATE = 48_000
WINDOW_S = 0.05
ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "target" / "vocal-measurements"
TARGET = ROOT / "plugins" / "vocal" / "measurements"
SPECTRUM_CONTROLS = {"high_pass", "saturate_telephone", "saturate_crush"}
TITLES = {
    "noise_reduction": "Noise reduction (Adaptive, 12 dB) on the test voice + hiss",
    "gate": "Gate (−45 dBFS, range 12 dB)",
    "high_pass": "High-pass 80 Hz: the 45 Hz rumble",
    "de_esser": "De-esser 6 kHz, range 6 dB",
    "dynamic_air": "Air +6 dB: static (before) vs dynamic (after)",
    "compress_50": "COMPRESS 50 % (voice Auto-Levelled)",
    "compress_100": "COMPRESS 100 % (voice Auto-Levelled)",
    "duck": "Delay 1/8, Duck 0 % (before) vs 100 % (after)",
    "saturate_telephone": "Saturate: Telephone, drive 50 %",
    "saturate_crush": "Saturate: Fuzz/crush, drive 50 %",
}


def envelope_db(signal):
    hop = int(WINDOW_S * RATE)
    frames = signal[: len(signal) // hop * hop].reshape(-1, hop)
    return np.arange(len(frames)) * WINDOW_S, 10 * np.log10(np.mean(frames**2, axis=1) + 1e-12)


def spectrum_db(signal):
    size = 8192
    window = np.hanning(size)
    frames = [signal[i : i + size] * window for i in range(0, len(signal) - size, size // 2)]
    power = np.mean([np.abs(np.fft.rfft(f)) ** 2 for f in frames], axis=0)
    return np.fft.rfftfreq(size, 1 / RATE), 10 * np.log10(power + 1e-12)


def draw(control):
    before = np.fromfile(SOURCE / f"{control}.before.f32", dtype="<f4").astype(np.float64)
    after = np.fromfile(SOURCE / f"{control}.after.f32", dtype="<f4").astype(np.float64)
    figure, axes = plt.subplots(figsize=(9, 3.2), dpi=110)
    measure = spectrum_db if control in SPECTRUM_CONTROLS else envelope_db
    for signal, label, colour in ((before, "before", "#97A6BE"), (after, "after", "#F472B6")):
        x, y = measure(signal)
        axes.plot(x, y, label=label, color=colour, linewidth=1.2)
    if control in SPECTRUM_CONTROLS:
        axes.set_xscale("log")
        axes.set_xlim(20, 20_000)
        axes.set_xlabel("Hz")
    else:
        axes.set_xlabel("seconds")
        axes.set_ylim(-80, 0)
    axes.set_ylabel("dB")
    axes.set_title(TITLES.get(control, control))
    axes.grid(alpha=0.3)
    axes.legend(loc="lower right")
    figure.tight_layout()
    figure.savefig(TARGET / f"{control}.png")
    plt.close(figure)


def main():
    TARGET.mkdir(parents=True, exist_ok=True)
    controls = sorted({path.name.split(".")[0] for path in SOURCE.glob("*.before.f32")})
    for control in controls:
        draw(control)
    print(f"{len(controls)} graphs in {TARGET}")


if __name__ == "__main__":
    main()
