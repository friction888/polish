#!/usr/bin/env python3
"""Fits Polish Rig's speaker filters to the Celestion datasheet curves read in
research_notes/Polish Rig/spring_and_cabinets_round2.md (dB re 1 kHz, read at about ±2 dB).

Filter chain per speaker (analog prototypes, evaluated at s = jw): 2nd-order high-pass (f, Q), three RBJ
bells (f, gain, Q), 4th-order Butterworth low-pass (f). Coordinate descent on the squared dB error, with the
response normalised to 0 dB at 1 kHz. Prints Rust-ready numbers and the worst error per speaker.
Run: python3 tools/fit_rig_cabinets.py
"""
import cmath
import math

SPEAKERS = {
    "V30": [(70, -10), (100, -6), (200, -2), (500, -1), (1000, 0), (1200, -3), (2000, 2.5), (2200, 5), (2500, 2),
            (3000, 4), (4000, 1), (5000, -5), (6000, -15), (8000, -23)],
    "G12M": [(70, -7), (100, -3), (200, -0.5), (500, 0), (1000, 0), (2000, 5), (2300, 7.5), (2700, 2.5), (3100, 8.5),
             (4000, 6), (5000, 2), (6000, -9), (8000, -19), (10000, -20)],
    "BLUE": [(70, -7), (100, -4), (200, -0.5), (500, 1), (1000, 0), (1500, -4), (2000, 4), (2300, 8), (3200, 6.5),
             (4000, 3), (5000, 2), (6000, -6), (8000, -16)],
    "G12H": [(70, -7.5), (100, -3), (200, -0.5), (500, 1), (1000, 0), (1500, -4), (2000, 4), (2500, 9.5), (3200, 8.5),
             (4000, 3.5), (5000, 1.5), (6000, -4), (8000, -15.5), (10000, -20)],
}


def bell(s, f, gain_db, q):
    # RBJ peaking EQ, analog prototype.
    w0 = 2 * math.pi * f
    a = 10 ** (gain_db / 40)
    return (s * s + s * (a * w0 / q) + w0 * w0) / (s * s + s * (w0 / (a * q)) + w0 * w0)


def high_pass(s, f, q):
    w0 = 2 * math.pi * f
    return s * s / (s * s + s * w0 / q + w0 * w0)


def low_pass4(s, f):
    w0 = 2 * math.pi * f
    out = 1
    for q in (0.5412, 1.3066):
        out *= w0 * w0 / (s * s + s * w0 / q + w0 * w0)
    return out


def response_db(p, hz):
    s = 1j * 2 * math.pi * hz
    h = high_pass(s, p[0], p[1]) * low_pass4(s, p[2])
    for k in range(3):
        h *= bell(s, p[3 + 3 * k], p[4 + 3 * k], p[5 + 3 * k])
    return 20 * math.log10(abs(h))


def error(p, points):
    ref = response_db(p, 1000)
    return sum((response_db(p, hz) - ref - db) ** 2 for hz, db in points)


BOUNDS = [(40, 160), (0.4, 2.0), (3000, 9000)] + [(800, 1800), (-10, 2), (0.5, 4), (1800, 2800), (0, 14), (1, 8), (2600, 4500), (0, 14), (1, 8)]


def fit(points):
    p = [90, 0.8, 5500, 1300, -4, 2, 2300, 6, 3, 3200, 6, 3]
    step = [10, 0.1, 300, 100, 1, 0.3, 100, 1, 0.5, 150, 1, 0.5]
    best = error(p, points)
    for _ in range(400):
        improved = False
        for i in range(len(p)):
            for sign in (1, -1):
                trial = p[:]
                trial[i] = min(max(trial[i] + sign * step[i], BOUNDS[i][0]), BOUNDS[i][1])
                e = error(trial, points)
                if e < best:
                    best, p, improved = e, trial, True
        if not improved:
            step = [x * 0.6 for x in step]
            if max(step[i] / (BOUNDS[i][1] - BOUNDS[i][0]) for i in range(len(p))) < 1e-4:
                break
    return p


for name, points in SPEAKERS.items():
    p = fit(points)
    ref = response_db(p, 1000)
    worst = max(abs(response_db(p, hz) - ref - db) for hz, db in points)
    print(f"{name}: worst {worst:.1f} dB")
    print(f"  high_pass({p[0]:.0f}, {p[1]:.2f}), low_pass4({p[2]:.0f}), "
          + ", ".join(f"bell({p[3+3*k]:.0f}, {p[5+3*k]:.2f}, {p[4+3*k]:.1f})" for k in range(3)))
