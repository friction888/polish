//! Passive RC networks (tone stacks, cut controls) from their part values: nodal analysis gives the
//! analog transfer function, which `polish_dsp::filters::Filter::analog` takes through the bilinear
//! transform. Yeh & Smith (DAFx-06) derive the Bassman stack's polynomial by hand; solving the nodes
//! numerically does the same for any stack with up to three capacitors (AB763, Top Boost).
//!
//! H(s) = N(s)/D(s), with D(s) = det Y(s) and N(s) = D(s)·V_out(s) (Cramer). Both are polynomials of degree
//! ≤ 3 (one power of s per capacitor), so evaluating them at four real frequencies and interpolating gives
//! their coefficients exactly. Positive real s keeps away from an RC network's poles (all negative real).

use polish_dsp::filters::Filter;

pub const MAX_NODES: usize = 10;
const MAX_PARTS: usize = 12;
/// Degree of the polynomials (three capacitors at most).
const ORDER: usize = 3;
/// Evaluation points s = SCALE · σ, spread over the audio band.
const SCALE: f64 = std::f64::consts::TAU * 1_000.0;
const POINTS: [f64; ORDER + 1] = [0.05, 0.5, 5.0, 50.0];
/// A pot's wiper never quite reaches its end, so neither half becomes a short.
const POT_END: f64 = 1e-4;
pub const GROUND: usize = 0;

#[derive(Clone, Copy, Debug)]
enum Part {
    Resistor(f64),
    Capacitor(f64),
}

/// Nodes are numbered from 1; node 0 is ground. The input is a voltage source behind `source_ohms` into
/// node 1 (a cathode follower or a plate); the output is read at `output` (no load unless one is added).
#[derive(Clone, Copy, Debug)]
pub struct Network {
    nodes: usize,
    source_ohms: f64,
    output: usize,
    parts: [(usize, usize, Part); MAX_PARTS],
    count: usize,
}

impl Network {
    /// Reads the output at another node, after more nodes were added (e.g. a volume pot after a stack).
    pub fn output_at(mut self, node: usize, nodes: usize) -> Self {
        assert!(nodes < MAX_NODES && node <= nodes);
        self.output = node;
        self.nodes = nodes;
        self
    }

    pub fn nodes(&self) -> usize {
        self.nodes
    }

    pub fn new(nodes: usize, source_ohms: f64, output: usize) -> Self {
        assert!(nodes < MAX_NODES);
        Self { nodes, source_ohms, output, parts: [(0, 0, Part::Resistor(1.0)); MAX_PARTS], count: 0 }
    }

    fn add(mut self, a: usize, b: usize, part: Part) -> Self {
        self.parts[self.count] = (a, b, part);
        self.count += 1;
        self
    }

    pub fn resistor(self, a: usize, b: usize, ohms: f64) -> Self {
        self.add(a, b, Part::Resistor(ohms))
    }

    pub fn capacitor(self, a: usize, b: usize, farads: f64) -> Self {
        self.add(a, b, Part::Capacitor(farads))
    }

    /// A potentiometer from `top` to `bottom` with its wiper at `wiper`; `rotation` 1 = wiper at the top.
    pub fn pot(self, top: usize, wiper: usize, bottom: usize, ohms: f64, rotation: f64) -> Self {
        let rotation = rotation.clamp(POT_END, 1.0 - POT_END);
        self.resistor(top, wiper, ohms * (1.0 - rotation)).resistor(wiper, bottom, ohms * rotation)
    }

    /// A pot wired as a variable resistor: `amount` 0–1 of its full value.
    pub fn variable(self, a: usize, b: usize, ohms: f64, amount: f64) -> Self {
        self.resistor(a, b, ohms * amount.clamp(POT_END, 1.0))
    }

    /// The nodal admittance matrix at real s, with the source's conductance on node 1.
    fn admittance(&self, s: f64) -> [[f64; MAX_NODES]; MAX_NODES] {
        let mut y = [[0.0; MAX_NODES]; MAX_NODES];
        y[0][0] = 1.0 / self.source_ohms;
        for &(a, b, part) in &self.parts[..self.count] {
            let g = match part {
                Part::Resistor(ohms) => 1.0 / ohms,
                Part::Capacitor(farads) => s * farads,
            };
            // Matrix rows are nodes 1..=n; ground drops out.
            for (node, other) in [(a, b), (b, a)] {
                if node != GROUND {
                    y[node - 1][node - 1] += g;
                    if other != GROUND {
                        y[node - 1][other - 1] -= g;
                    }
                }
            }
        }
        y
    }

    /// (N, D) at real s: D = det Y, N = det of Y with the output column replaced by the source current.
    fn evaluate(&self, s: f64) -> (f64, f64) {
        let y = self.admittance(s);
        let mut replaced = y;
        for (row, values) in replaced.iter_mut().enumerate().take(self.nodes) {
            values[self.output - 1] = if row == 0 { 1.0 / self.source_ohms } else { 0.0 };
        }
        (determinant(replaced, self.nodes), determinant(y, self.nodes))
    }

    /// Analog numerator and denominator, lowest power of s first.
    pub fn transfer(&self) -> ([f64; 4], [f64; 4]) {
        let values = POINTS.map(|sigma| self.evaluate(SCALE * sigma));
        let numerator = interpolate(values.map(|(n, _)| n));
        let denominator = interpolate(values.map(|(_, d)| d));
        // Back from σ to s.
        let unscale = |c: [f64; 4]| std::array::from_fn(|k| c[k] / SCALE.powi(k as i32));
        (unscale(numerator), unscale(denominator))
    }

    /// The digital filter at `rate`; its order is the number of capacitors, so a first-order network gets
    /// no extra poles at Nyquist from the bilinear transform.
    pub fn filter(&self, rate: f64) -> Filter {
        let order = self.parts[..self.count].iter().filter(|(.., part)| matches!(part, Part::Capacitor(_))).count();
        assert!(order <= ORDER, "at most three capacitors");
        let (numerator, denominator) = self.transfer();
        Filter::analog(numerator, denominator, order, rate)
    }

    /// |H(j2πf)| of the analog network (for tests and level normalisation).
    pub fn magnitude(&self, hz: f64) -> f64 {
        let (n, d) = self.transfer();
        let w = std::f64::consts::TAU * hz;
        let at = |c: [f64; 4]| (c[0] - c[2] * w * w, c[1] * w - c[3] * w * w * w);
        let ((nr, ni), (dr, di)) = (at(n), at(d));
        ((nr * nr + ni * ni) / (dr * dr + di * di)).sqrt()
    }
}

/// Determinant of the top-left n×n block by Gaussian elimination with partial pivoting.
fn determinant(mut m: [[f64; MAX_NODES]; MAX_NODES], n: usize) -> f64 {
    let mut det = 1.0;
    for column in 0..n {
        let pivot = (column..n).max_by(|&a, &b| m[a][column].abs().total_cmp(&m[b][column].abs())).unwrap_or(column);
        if m[pivot][column] == 0.0 {
            return 0.0;
        }
        if pivot != column {
            m.swap(pivot, column);
            det = -det;
        }
        det *= m[column][column];
        for row in column + 1..n {
            let factor = m[row][column] / m[column][column];
            for k in column..n {
                m[row][k] -= factor * m[column][k];
            }
        }
    }
    det
}

/// Coefficients (in σ) of the cubic through the values at `POINTS` (Vandermonde solve).
fn interpolate(values: [f64; ORDER + 1]) -> [f64; 4] {
    let mut m = [[0.0; ORDER + 2]; ORDER + 1];
    for (row, &sigma) in POINTS.iter().enumerate() {
        for (power, entry) in m[row].iter_mut().take(ORDER + 1).enumerate() {
            *entry = sigma.powi(power as i32);
        }
        m[row][ORDER + 1] = values[row];
    }
    for column in 0..=ORDER {
        let pivot = (column..=ORDER).max_by(|&a, &b| m[a][column].abs().total_cmp(&m[b][column].abs())).unwrap_or(column);
        m.swap(pivot, column);
        for row in 0..=ORDER {
            if row != column {
                let factor = m[row][column] / m[column][column];
                for k in column..=ORDER + 1 {
                    m[row][k] -= factor * m[column][k];
                }
            }
        }
    }
    std::array::from_fn(|power| m[power][ORDER + 1] / m[power][power])
}

#[cfg(test)]
mod tests {
    use super::*;
    use polish_dsp::filters::audio_taper;

    // Yeh & Smith DAFx-06 fig. 1 values.
    const C1: f64 = 250e-12;
    const C2: f64 = 20e-9;
    const C3: f64 = 20e-9;
    const R1: f64 = 250e3;
    const R2: f64 = 1e6;
    const R3: f64 = 25e3;
    const R4: f64 = 56e3;

    /// Yeh & Smith's closed form (as in Polish Distortion's amp), the reference for the solver.
    fn yeh(t: f64, m: f64, l: f64) -> ([f64; 4], [f64; 4]) {
        let b1 = t * C1 * R1 + m * C3 * R3 + l * (C1 * R2 + C2 * R2) + (C1 * R3 + C2 * R3);
        let b2 = t * (C1 * C2 * R1 * R4 + C1 * C3 * R1 * R4) - m * m * (C1 * C3 * R3 * R3 + C2 * C3 * R3 * R3)
            + m * (C1 * C3 * R1 * R3 + C1 * C3 * R3 * R3 + C2 * C3 * R3 * R3)
            + l * (C1 * C2 * R1 * R2 + C1 * C2 * R2 * R4 + C1 * C3 * R2 * R4)
            + l * m * (C1 * C3 * R2 * R3 + C2 * C3 * R2 * R3)
            + (C1 * C2 * R1 * R3 + C1 * C2 * R3 * R4 + C1 * C3 * R3 * R4);
        let c = C1 * C2 * C3;
        let b3 = l * m * (c * R1 * R2 * R3 + c * R2 * R3 * R4) - m * m * (c * R1 * R3 * R3 + c * R3 * R3 * R4)
            + m * (c * R1 * R3 * R3 + c * R3 * R3 * R4)
            + t * c * R1 * R3 * R4
            - t * m * c * R1 * R3 * R4
            + t * l * c * R1 * R2 * R4;
        let a1 = (C1 * R1 + C1 * R3 + C2 * R3 + C2 * R4 + C3 * R4) + m * C3 * R3 + l * (C1 * R2 + C2 * R2);
        let a2 = m * (C1 * C3 * R1 * R3 - C2 * C3 * R3 * R4 + C1 * C3 * R3 * R3 + C2 * C3 * R3 * R3)
            + l * m * (C1 * C3 * R2 * R3 + C2 * C3 * R2 * R3)
            - m * m * (C1 * C3 * R3 * R3 + C2 * C3 * R3 * R3)
            + l * (C1 * C2 * R2 * R4 + C1 * C2 * R1 * R2 + C1 * C3 * R2 * R4 + C2 * C3 * R2 * R4)
            + (C1 * C2 * R1 * R4 + C1 * C3 * R1 * R4 + C1 * C2 * R3 * R4 + C1 * C2 * R1 * R3 + C1 * C3 * R3 * R4 + C2 * C3 * R3 * R4);
        let a3 = l * m * (c * R1 * R2 * R3 + c * R2 * R3 * R4) - m * m * (c * R1 * R3 * R3 + c * R3 * R3 * R4)
            + m * (c * R3 * R3 * R4 + c * R1 * R3 * R3 - c * R1 * R3 * R4)
            + l * c * R1 * R2 * R4
            + c * R1 * R3 * R4;
        ([0.0, b1, b2, b3], [1.0, a1, a2, a3])
    }

    fn magnitude((n, d): ([f64; 4], [f64; 4]), hz: f64) -> f64 {
        let w = std::f64::consts::TAU * hz;
        let at = |c: [f64; 4]| (c[0] - c[2] * w * w, c[1] * w - c[3] * w * w * w);
        let ((nr, ni), (dr, di)) = (at(n), at(d));
        ((nr * nr + ni * ni) / (dr * dr + di * di)).sqrt()
    }

    #[test]
    fn solver_matches_yeh_and_smiths_bassman_stack() {
        for (t, m, l) in [(0.5, 0.5, 0.5), (0.1, 0.9, 0.3), (1.0, 0.0, 1.0), (0.8, 0.2, 0.05)] {
            let lt = audio_taper(l);
            let stack = crate::dsp::amps::fender_stack(C1, C2, C3, R1, R2, R3, R4, 1.0, t, m, lt);
            for hz in [40.0, 150.0, 600.0, 2_000.0, 8_000.0] {
                let expected = 20.0 * magnitude(yeh(t, m, lt), hz).log10();
                let got = 20.0 * stack.magnitude(hz).log10();
                assert!((got - expected).abs() < 0.05, "t {t} m {m} l {l} at {hz} Hz: {got:.2} vs {expected:.2}");
            }
        }
    }

    #[test]
    fn rc_low_pass_corner() {
        // 10 kΩ into 15.9 nF to ground: −3 dB at 1 kHz.
        let network = Network::new(1, 10e3, 1).capacitor(1, GROUND, 15.915e-9);
        assert!((20.0 * network.magnitude(1_000.0).log10() + 3.01).abs() < 0.02);
        assert!((network.magnitude(10.0) - 1.0).abs() < 1e-3);
    }
}
