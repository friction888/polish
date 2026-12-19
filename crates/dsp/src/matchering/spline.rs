//! Not-a-knot cubic spline: the curve scipy's `interp1d(kind="cubic")` builds.

pub struct CubicSpline {
    x: Vec<f64>,
    y: Vec<f64>,
    /// Second derivative at each knot.
    second: Vec<f64>,
}

impl CubicSpline {
    /// `x` must be strictly increasing with at least four points.
    pub fn new(x: &[f64], y: &[f64]) -> Self {
        let n = x.len();
        assert!(n >= 4 && y.len() == n, "a not-a-knot spline needs at least four points");
        let h: Vec<f64> = x.windows(2).map(|pair| pair[1] - pair[0]).collect();
        let slope: Vec<f64> = (0..n - 1).map(|i| (y[i + 1] - y[i]) / h[i]).collect();

        // Tridiagonal system for M[1..n-1]; not-a-knot folds M[0] and M[n-1] into the end rows.
        let unknowns = n - 2;
        let mut lower = vec![0.0; unknowns];
        let mut diagonal = vec![0.0; unknowns];
        let mut upper = vec![0.0; unknowns];
        let mut rhs = vec![0.0; unknowns];
        for row in 0..unknowns {
            let i = row + 1;
            lower[row] = h[i - 1];
            diagonal[row] = 2.0 * (h[i - 1] + h[i]);
            upper[row] = h[i];
            rhs[row] = 6.0 * (slope[i] - slope[i - 1]);
        }
        // M0 = M1 (1 + h0/h1) - M2 h0/h1
        let (h0, h1) = (h[0], h[1]);
        diagonal[0] += h0 * (1.0 + h0 / h1);
        upper[0] -= h0 * h0 / h1;
        // M[n-1] = M[n-2] (1 + hl/hp) - M[n-3] hl/hp
        let (hp, hl) = (h[n - 3], h[n - 2]);
        let last = unknowns - 1;
        diagonal[last] += hl * (1.0 + hl / hp);
        lower[last] -= hl * hl / hp;

        let inner = solve_tridiagonal(&lower, &diagonal, &upper, &rhs);
        let mut second = vec![0.0; n];
        second[1..n - 1].copy_from_slice(&inner);
        second[0] = second[1] * (1.0 + h0 / h1) - second[2] * h0 / h1;
        second[n - 1] = second[n - 2] * (1.0 + hl / hp) - second[n - 3] * hl / hp;

        Self {
            x: x.to_vec(),
            y: y.to_vec(),
            second,
        }
    }

    /// Evaluates the spline; outside the knots the end polynomials are extended.
    pub fn evaluate(&self, at: f64) -> f64 {
        let last_interval = self.x.len() - 2;
        let i = self.x.partition_point(|&knot| knot <= at).saturating_sub(1).min(last_interval);
        let (x0, x1) = (self.x[i], self.x[i + 1]);
        let h = x1 - x0;
        let a = (x1 - at) / h;
        let b = (at - x0) / h;
        a * self.y[i]
            + b * self.y[i + 1]
            + ((a * a * a - a) * self.second[i] + (b * b * b - b) * self.second[i + 1]) * h * h / 6.0
    }
}

/// Thomas algorithm.
fn solve_tridiagonal(lower: &[f64], diagonal: &[f64], upper: &[f64], rhs: &[f64]) -> Vec<f64> {
    let n = diagonal.len();
    let mut c = vec![0.0; n];
    let mut d = vec![0.0; n];
    c[0] = upper[0] / diagonal[0];
    d[0] = rhs[0] / diagonal[0];
    for i in 1..n {
        let denominator = diagonal[i] - lower[i] * c[i - 1];
        c[i] = upper[i] / denominator;
        d[i] = (rhs[i] - lower[i] * d[i - 1]) / denominator;
    }
    let mut solution = vec![0.0; n];
    solution[n - 1] = d[n - 1];
    for i in (0..n - 1).rev() {
        solution[i] = d[i] - c[i] * solution[i + 1];
    }
    solution
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not-a-knot splines reproduce any cubic exactly, including when extrapolating.
    #[test]
    fn reproduces_a_cubic_on_an_uneven_grid() {
        let cubic = |x: f64| 0.5 * x * x * x - 2.0 * x * x + x - 3.0;
        let x: Vec<f64> = [0.0, 0.3, 1.1, 1.7, 2.0, 3.4, 4.0, 5.5].to_vec();
        let y: Vec<f64> = x.iter().map(|&v| cubic(v)).collect();
        let spline = CubicSpline::new(&x, &y);
        for at in [-0.5, 0.15, 0.9, 2.5, 3.9, 5.5, 6.0] {
            assert!((spline.evaluate(at) - cubic(at)).abs() < 1e-9, "at {at}");
        }
    }
}
