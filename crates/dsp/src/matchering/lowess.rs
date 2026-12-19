//! LOWESS smoothing following statsmodels' `lowess` (no robustness iterations, `it = 0`), including
//! its `delta` shortcut: points closer than `delta` to the last fitted point are linearly
//! interpolated instead of fitted.

/// `x` must be sorted ascending. Returns the fitted value for every point.
pub fn lowess(x: &[f64], y: &[f64], frac: f64, delta: f64) -> Vec<f64> {
    let n = x.len();
    let neighbours = ((frac * n as f64 + 1e-10) as usize).clamp(2, n);
    let mut fitted = vec![0.0; n];
    let mut weights = vec![0.0; n];

    let mut i = 0;
    let mut last_fit: Option<usize> = None;
    let (mut left, mut right) = (0, neighbours);
    loop {
        // Slide the window of `neighbours` points so it stays centred on x[i].
        while right < n && x[i] > (x[left] + x[right]) / 2.0 {
            left += 1;
            right += 1;
        }
        let radius = (x[i] - x[left]).max(x[right - 1] - x[i]);
        fitted[i] = local_linear_fit(x, y, i, left, right, radius, &mut weights);

        if let Some(previous) = last_fit
            && previous + 1 < i
        {
            interpolate_skipped(x, &mut fitted, previous, i);
        }

        // Skip ahead over points within `delta`, copying fits for exact ties.
        let mut fit_index = i;
        let cutoff = x[i] + delta;
        let mut k = fit_index + 1;
        while k < n {
            if x[k] > cutoff {
                break;
            }
            if x[k] == x[fit_index] {
                fitted[k] = fitted[fit_index];
                fit_index = k;
            }
            k += 1;
        }
        last_fit = Some(fit_index);
        if fit_index >= n - 1 {
            break;
        }
        // Python's loop variable ends on the last index tried (n - 1 when nothing broke).
        let last_tried = k.min(n - 1);
        i = (last_tried.saturating_sub(1)).max(fit_index + 1);
    }
    fitted
}

/// Tricube-weighted local linear regression evaluated at x[i].
fn local_linear_fit(
    x: &[f64],
    y: &[f64],
    i: usize,
    left: usize,
    right: usize,
    radius: f64,
    weights: &mut [f64],
) -> f64 {
    let mut weight_sum = 0.0;
    for j in left..right {
        let distance = (x[j] - x[i]).abs() / radius;
        weights[j] = if distance < 1.0 { (1.0 - distance.powi(3)).powi(3) } else { 0.0 };
        weight_sum += weights[j];
    }
    if weight_sum <= 0.0 {
        return y[i];
    }
    let mut weighted_mean_x = 0.0;
    for j in left..right {
        weights[j] /= weight_sum;
        weighted_mean_x += weights[j] * x[j];
    }
    let spread: f64 = (left..right).map(|j| weights[j] * (x[j] - weighted_mean_x).powi(2)).sum();
    (left..right)
        .map(|j| {
            let leverage = if spread > 0.0 {
                1.0 + (x[i] - weighted_mean_x) * (x[j] - weighted_mean_x) / spread
            } else {
                1.0
            };
            weights[j] * leverage * y[j]
        })
        .sum()
}

fn interpolate_skipped(x: &[f64], fitted: &mut [f64], from: usize, to: usize) {
    let span = x[to] - x[from];
    for j in from + 1..to {
        let fraction = (x[j] - x[from]) / span;
        fitted[j] = fraction * fitted[to] + (1.0 - fraction) * fitted[from];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straight_line_is_returned_unchanged() {
        let n = 2_001;
        let x: Vec<f64> = (0..n).map(|i| i as f64 / (n - 1) as f64).collect();
        let y: Vec<f64> = x.iter().map(|v| 3.0 * v - 1.0).collect();
        for (fit, expected) in lowess(&x, &y, 0.0375, 0.001).iter().zip(&y) {
            assert!((fit - expected).abs() < 1e-9);
        }
    }

    #[test]
    fn noise_is_smoothed_toward_the_underlying_curve() {
        let n = 4_001;
        let x: Vec<f64> = (0..n).map(|i| i as f64 / (n - 1) as f64).collect();
        let clean: Vec<f64> = x.iter().map(|v| (std::f64::consts::TAU * v).sin()).collect();
        let noisy: Vec<f64> = clean
            .iter()
            .enumerate()
            .map(|(i, v)| v + if i % 2 == 0 { 0.2 } else { -0.2 })
            .collect();
        let smoothed = lowess(&x, &noisy, 0.0375, 0.001);
        let worst = smoothed.iter().zip(&clean).map(|(s, c)| (s - c).abs()).fold(0.0, f64::max);
        assert!(worst < 0.02, "worst error {worst}");
    }
}
