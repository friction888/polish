"""Golden test: compare polish-match (Rust port) against Python Matchering 2.0.6.

Usage (inside a venv with `matchering==2.0.6` installed):
    python tools/golden_matchering.py WORK_DIR [TARGET.wav REFERENCE.wav ...]

Without file arguments it generates three synthetic target/reference pairs in WORK_DIR.
With arguments, pairs are taken in order (44.1 kHz WAV only). Builds nothing; expects
`target/release/polish-match` to exist (cargo build --release -p polish-cli).

Pass criteria (RESEARCH.md): FIR magnitude within 0.01 dB per bin, output RMS within 0.05 dB.
"""

import subprocess
import sys
from pathlib import Path

import numpy as np
import soundfile as sf
from matchering import Config
from matchering import stages

RATE = 44_100
FIR_TOLERANCE_DB = 0.01
RMS_TOLERANCE_DB = 0.05
# Bins quieter than this (relative to the FIR's peak) carry no audible energy; skip them.
FIR_FLOOR_DB = -60.0
POLISH_MATCH = Path(__file__).resolve().parent.parent / "target" / "release" / "polish-match"


def synthetic_song(seed, seconds, tilt, sections, width):
    """Noise-based 'song': tilted noise bed, tonal pad, kick pulses, loudness sections, stereo width."""
    rng = np.random.default_rng(seed)
    n = int(seconds * RATE)
    t = np.arange(n) / RATE
    spectrum = np.fft.rfft(rng.standard_normal((2, n)), axis=1)
    freqs = np.fft.rfftfreq(n, 1 / RATE)
    spectrum *= (np.maximum(freqs, 20.0) / 1000.0) ** (tilt / 6.02 / 2)
    bed = np.fft.irfft(spectrum, n, axis=1)
    bed /= np.abs(bed).max()
    mid_bed = (bed[0] + bed[1]) / 2
    side_bed = (bed[0] - bed[1]) / 2 * width
    pad = 0.3 * (np.sin(2 * np.pi * 110 * t) + 0.5 * np.sin(2 * np.pi * 220.5 * t))
    kick = np.zeros(n)
    beat = int(RATE * 60 / 120)
    pulse = np.sin(2 * np.pi * 55 * np.arange(4000) / RATE) * np.exp(-np.arange(4000) / 800)
    for start in range(0, n - 4000, beat):
        kick[start : start + 4000] += pulse
    section_gain = np.repeat(sections, int(np.ceil(n / len(sections))))[:n]
    mid = section_gain * (0.5 * mid_bed + pad + 0.8 * kick)
    side = section_gain * side_bed * 0.5
    stereo = np.stack([mid + side, mid - side], axis=1)
    return stereo / np.abs(stereo).max() * 0.7


def synthetic_pairs(work_dir):
    specs = [
        # (name, target kwargs, reference kwargs)
        ("dark_quiet_to_bright", dict(seed=1, seconds=40, tilt=-4.0, sections=[0.3, 0.6, 0.4, 0.8], width=0.3),
         dict(seed=2, seconds=35, tilt=1.0, sections=[0.7, 1.0, 0.9], width=0.8)),
        ("bright_wide_to_warm", dict(seed=3, seconds=50, tilt=2.0, sections=[0.5, 1.0, 0.6, 1.0, 0.7], width=1.0),
         dict(seed=4, seconds=45, tilt=-2.5, sections=[0.8, 0.9, 1.0], width=0.4)),
        ("short_single_piece", dict(seed=5, seconds=12, tilt=-1.0, sections=[0.6, 1.0], width=0.6),
         dict(seed=6, seconds=20, tilt=0.0, sections=[1.0], width=0.6)),
    ]
    pairs = []
    for name, target_kwargs, reference_kwargs in specs:
        target_path = work_dir / f"{name}.target.wav"
        reference_path = work_dir / f"{name}.reference.wav"
        sf.write(target_path, synthetic_song(**target_kwargs), RATE, subtype="FLOAT")
        sf.write(reference_path, synthetic_song(**reference_kwargs), RATE, subtype="FLOAT")
        pairs.append((name, target_path, reference_path))
    return pairs


def run_python(target_path, reference_path):
    """Matchering's own stages.main on the same samples, capturing the Mid and Side FIRs."""
    captured = []
    original_get_fir = stages.get_fir

    def capturing_get_fir(*args, **kwargs):
        fir = original_get_fir(*args, **kwargs)
        captured.append(fir)
        return fir

    stages.get_fir = capturing_get_fir
    try:
        target, _ = sf.read(target_path, dtype="float64", always_2d=True)
        reference, _ = sf.read(reference_path, dtype="float64", always_2d=True)
        result, *_ = stages.main(target, reference, Config())
    finally:
        stages.get_fir = original_get_fir
    mid_fir, side_fir = captured
    return result, mid_fir, side_fir


def run_rust(target_path, reference_path, output_path):
    subprocess.run([str(POLISH_MATCH), str(target_path), str(reference_path), str(output_path)], check=True)
    result, _ = sf.read(output_path, dtype="float64", always_2d=True)
    stem = output_path.with_suffix("")
    mid_fir = np.loadtxt(f"{stem}.mid_fir.txt")
    side_fir = np.loadtxt(f"{stem}.side_fir.txt")
    return result, mid_fir, side_fir


def fir_difference_db(python_fir, rust_fir):
    python_db = 20 * np.log10(np.abs(np.fft.rfft(python_fir)) + 1e-30)
    rust_db = 20 * np.log10(np.abs(np.fft.rfft(rust_fir)) + 1e-30)
    audible = python_db > python_db.max() + FIR_FLOOR_DB
    return np.abs(python_db - rust_db)[audible].max()


def rms_db(signal):
    return 10 * np.log10(np.mean(signal**2))


def compare(name, target_path, reference_path, work_dir):
    python_result, python_mid, python_side = run_python(target_path, reference_path)
    rust_result, rust_mid, rust_side = run_rust(target_path, reference_path, work_dir / f"{name}.polish.wav")
    mid_db = fir_difference_db(python_mid, rust_mid)
    side_db = fir_difference_db(python_side, rust_side)
    rms_difference = abs(rms_db(python_result) - rms_db(rust_result))
    residual = rust_result - python_result
    null_db = rms_db(residual) - rms_db(python_result)
    passed = mid_db <= FIR_TOLERANCE_DB and side_db <= FIR_TOLERANCE_DB and rms_difference <= RMS_TOLERANCE_DB
    print(
        f"{'PASS' if passed else 'FAIL'} {name}: mid FIR {mid_db:.5f} dB, side FIR {side_db:.5f} dB, "
        f"output RMS {rms_difference:.5f} dB, null {null_db:.1f} dB"
    )
    return passed


def main():
    work_dir = Path(sys.argv[1])
    work_dir.mkdir(parents=True, exist_ok=True)
    files = [Path(p) for p in sys.argv[2:]]
    if files:
        pairs = [(f"pair{i // 2 + 1}", files[i], files[i + 1]) for i in range(0, len(files) - 1, 2)]
    else:
        pairs = synthetic_pairs(work_dir)
    results = [compare(name, target, reference, work_dir) for name, target, reference in pairs]
    sys.exit(0 if all(results) else 1)


if __name__ == "__main__":
    main()
