//! 31-band third-octave graphic EQ: one bell per band, with filter gains solved so the summed response
//! hits the slider gains (Liski & Välimäki, "The Quest for the Best Graphic Equalizer", DAFx-17).
//!
//! Neighbouring bells overlap, so setting each bell to its slider gain would overshoot. Instead an
//! interaction matrix holds every bell's normalised dB response at 61 design points (the 31 centres
//! and the geometric means between them); least squares gives the bell gains, then one iteration
//! rebuilds the matrix at those gains and solves again. Paper's numbers: prototype gain 17 dB, each
//! bell reaches c = 0.4 of its dB gain at the neighbouring centres, sliders ±12 dB, error < 1 dB.
//! ponytail: RBJ bells with a fitted Q instead of the paper's Orfanidis sections and hand-tuned top bands.

use crate::filters::{BandDesign, BandFilter, BandType, Placement, Slope};

pub const BAND_COUNT: usize = 31;
pub const GAIN_RANGE_DB: f32 = 12.0;
/// ISO 266 nominal labels; the filters use the exact base-two centres 1 kHz · 2^(k/3).
pub const LABELS: [&str; BAND_COUNT] = [
    "20", "25", "31", "40", "50", "63", "80", "100", "125", "160", "200", "250", "315", "400", "500", "630", "800",
    "1k", "1k25", "1k6", "2k", "2k5", "3k15", "4k", "5k", "6k3", "8k", "10k", "12k5", "16k", "20k",
];
const LOWEST_STEP: i32 = -17; // 1 kHz · 2^(-17/3) ≈ 19.7 Hz
const POINTS: usize = 2 * BAND_COUNT - 1;
const PROTOTYPE_DB: f64 = 17.0;
const NEIGHBOUR_FRACTION: f64 = 0.4;
/// Bells weaker than this are left out of the iterated matrix (their normalised shape is noise).
const MIN_ITERATION_GAIN_DB: f64 = 0.1;

pub fn centre_hz(band: usize) -> f32 {
    1_000.0 * 2f32.powf((LOWEST_STEP + band as i32) as f32 / 3.0)
}

fn point_hz(point: usize) -> f32 {
    let (band, between) = (point / 2, point % 2 == 1);
    if between { (centre_hz(band) * centre_hz(band + 1)).sqrt() } else { centre_hz(band) }
}

type Matrix = [[f64; BAND_COUNT]; POINTS];

pub struct GraphicDesigner {
    sample_rate: f32,
    q: [f32; BAND_COUNT],
    prototype: Matrix,
}

impl GraphicDesigner {
    pub fn new(sample_rate: f32) -> Self {
        let mut designer = Self { sample_rate, q: [1.0; BAND_COUNT], prototype: [[0.0; BAND_COUNT]; POINTS] };
        for band in 0..BAND_COUNT {
            designer.q[band] = designer.fit_q(band);
        }
        let gains = [PROTOTYPE_DB; BAND_COUNT];
        designer.prototype = designer.interaction(&gains);
        designer
    }

    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    fn bell(&self, band: usize, gain_db: f64, q: f32) -> BandFilter {
        let design = BandDesign {
            enabled: true,
            band_type: BandType::Bell,
            frequency_hz: centre_hz(band),
            gain_db: gain_db as f32,
            q,
            slope: Slope::Twelve,
            placement: Placement::Stereo,
        };
        BandFilter::design(&design, self.sample_rate)
    }

    /// Q at which the prototype bell is at `NEIGHBOUR_FRACTION` of its gain one third-octave below its
    /// centre (the lower side, which near Nyquist is the one that matters).
    fn fit_q(&self, band: usize) -> f32 {
        let neighbour = centre_hz(band) / 2f32.powf(1.0 / 3.0);
        let target = (NEIGHBOUR_FRACTION * PROTOTYPE_DB) as f32;
        let (mut narrow, mut wide) = (30.0f32, 0.3f32);
        for _ in 0..40 {
            let q = (narrow * wide).sqrt();
            if self.bell(band, PROTOTYPE_DB, q).magnitude_db(neighbour, self.sample_rate) > target {
                wide = q;
            } else {
                narrow = q;
            }
        }
        (narrow * wide).sqrt()
    }

    /// Each bell's dB response at every design point, divided by its own dB gain.
    fn interaction(&self, gains: &[f64; BAND_COUNT]) -> Matrix {
        let mut matrix = [[0.0; BAND_COUNT]; POINTS];
        for band in 0..BAND_COUNT {
            let gain = gains[band];
            if gain.abs() < MIN_ITERATION_GAIN_DB {
                (0..POINTS).for_each(|point| matrix[point][band] = self.prototype[point][band]);
                continue;
            }
            let bell = self.bell(band, gain, self.q[band]);
            for (point, row) in matrix.iter_mut().enumerate() {
                row[band] = bell.magnitude_db(point_hz(point), self.sample_rate) as f64 / gain;
            }
        }
        matrix
    }

    /// Bell gains (dB) that make the cascade follow `sliders_db`.
    pub fn filter_gains(&self, sliders_db: &[f32; BAND_COUNT]) -> [f64; BAND_COUNT] {
        let targets: [f64; POINTS] = std::array::from_fn(|point| {
            let band = point / 2;
            if point % 2 == 1 { 0.5 * (sliders_db[band] + sliders_db[band + 1]) as f64 } else { sliders_db[band] as f64 }
        });
        let first = least_squares(&self.prototype, &targets);
        least_squares(&self.interaction(&first), &targets)
    }

    pub fn designs(&self, sliders_db: &[f32; BAND_COUNT]) -> [BandDesign; BAND_COUNT] {
        let gains = self.filter_gains(sliders_db);
        std::array::from_fn(|band| BandDesign {
            enabled: true,
            band_type: BandType::Bell,
            frequency_hz: centre_hz(band),
            gain_db: gains[band] as f32,
            q: self.q[band],
            slope: Slope::Twelve,
            placement: Placement::Stereo,
        })
    }
}

/// Solves min |B g − t|² through the normal equations (31 × 31, Gaussian elimination with pivoting).
fn least_squares(matrix: &Matrix, targets: &[f64; POINTS]) -> [f64; BAND_COUNT] {
    let mut normal = [[0.0; BAND_COUNT + 1]; BAND_COUNT];
    for row in 0..BAND_COUNT {
        for column in 0..BAND_COUNT {
            normal[row][column] = (0..POINTS).map(|point| matrix[point][row] * matrix[point][column]).sum();
        }
        normal[row][BAND_COUNT] = (0..POINTS).map(|point| matrix[point][row] * targets[point]).sum();
    }
    for pivot in 0..BAND_COUNT {
        let best = (pivot..BAND_COUNT).max_by(|&a, &b| normal[a][pivot].abs().total_cmp(&normal[b][pivot].abs())).expect("rows remain");
        normal.swap(pivot, best);
        for row in pivot + 1..BAND_COUNT {
            let factor = normal[row][pivot] / normal[pivot][pivot];
            for column in pivot..=BAND_COUNT {
                normal[row][column] -= factor * normal[pivot][column];
            }
        }
    }
    let mut solution = [0.0; BAND_COUNT];
    for row in (0..BAND_COUNT).rev() {
        let known: f64 = (row + 1..BAND_COUNT).map(|column| normal[row][column] * solution[column]).sum();
        solution[row] = (normal[row][BAND_COUNT] - known) / normal[row][row];
    }
    solution
}

#[cfg(test)]
mod tests {
    use super::*;

    const ERROR_LIMIT_DB: f32 = 1.0;

    /// Largest difference between the cascade's response and the sliders at the 31 centres.
    fn max_error_db(designer: &GraphicDesigner, sliders: &[f32; BAND_COUNT], sample_rate: f32) -> f32 {
        let filters = designer.designs(sliders).map(|design| BandFilter::design(&design, sample_rate));
        (0..BAND_COUNT)
            .map(|band| {
                let response: f32 = filters.iter().map(|filter| filter.magnitude_db(centre_hz(band), sample_rate)).sum();
                (response - sliders[band]).abs()
            })
            .fold(0.0, f32::max)
    }

    #[test]
    fn response_follows_the_sliders_within_a_decibel() {
        // The paper's test settings: all up, zigzag, and blocks of ±12 dB (the hardest kind).
        let all_up = [GAIN_RANGE_DB; BAND_COUNT];
        let zigzag = std::array::from_fn(|band| if band % 2 == 0 { GAIN_RANGE_DB } else { -GAIN_RANGE_DB });
        let blocks = std::array::from_fn(|band| if (band / 3) % 2 == 0 { GAIN_RANGE_DB } else { -GAIN_RANGE_DB });
        let gentle = std::array::from_fn(|band| 4.0 * (band as f32 * 0.7).sin());
        for sample_rate in [44_100.0, 48_000.0, 96_000.0] {
            let designer = GraphicDesigner::new(sample_rate);
            for (name, sliders) in [("all up", all_up), ("zigzag", zigzag), ("blocks", blocks), ("gentle", gentle)] {
                let error = max_error_db(&designer, &sliders, sample_rate);
                assert!(error < ERROR_LIMIT_DB, "{name} at {sample_rate}: {error} dB");
            }
        }
    }

    #[test]
    fn flat_sliders_are_flat() {
        let designer = GraphicDesigner::new(48_000.0);
        assert!(designer.filter_gains(&[0.0; BAND_COUNT]).iter().all(|gain| gain.abs() < 1e-9));
    }
}
