//! Tape wobble (shared by Polish Delay and Polish Rig): the echo's delay time drifts slowly (wow) and with the capstan's ripple (flutter), so the
//! echoes bend in pitch. Shapes from CHOWTape's Sony TC-260 measurement (Chowdhury, DAFx-19): wow one
//! slow sine, flutter a capstan fundamental with its 2nd and 3rd harmonics at 230 : 80 : 99. Depth is
//! set as the largest pitch swing, RESEARCH.md "Wobble depth".

use std::f64::consts::TAU;

/// Wobble 100 % = 2 % peak pitch swing (34 cents); just audible is ≈ 0.35 % (Zwicker & Fastl).
pub const MAX_PITCH_SWING: f64 = 0.02;
const WOW_HZ: f64 = 0.46;
const FLUTTER_HZ: f64 = 0.79;
const FLUTTER_HARMONICS: [f64; 3] = [230.0, 80.0, 99.0];
/// Share of the pitch swing from wow; flutter has the rest.
const WOW_SHARE: f64 = 0.7;
/// Depth changes glide over this long (CHOWTape: 50 ms) so turning the knob never clicks.
const DEPTH_GLIDE_S: f64 = 0.05;
/// Points per flutter period when finding its steepest slope.
const SLOPE_SEARCH_POINTS: usize = 4_096;

pub struct Wobble {
    rate: f64,
    wow_phase: f64,
    flutter_phase: f64,
    depth: f64,
    glide: f64,
    /// Steepest slope of the flutter shape per radian, so its pitch swing can be set exactly.
    flutter_slope: f64,
}

/// Flutter shape at `phase` radians of the fundamental (unscaled).
fn flutter_shape(phase: f64) -> f64 {
    FLUTTER_HARMONICS.iter().enumerate().map(|(index, amplitude)| amplitude * ((index + 1) as f64 * phase).sin()).sum()
}

fn flutter_slope(phase: f64) -> f64 {
    FLUTTER_HARMONICS.iter().enumerate().map(|(index, amplitude)| amplitude * (index + 1) as f64 * ((index + 1) as f64 * phase).cos()).sum()
}

impl Wobble {
    pub fn new(rate: f64) -> Self {
        let steepest = (0..SLOPE_SEARCH_POINTS).map(|n| flutter_slope(TAU * n as f64 / SLOPE_SEARCH_POINTS as f64).abs()).fold(0.0, f64::max);
        Self { rate, wow_phase: 0.0, flutter_phase: 0.0, depth: 0.0, glide: (-1.0 / (DEPTH_GLIDE_S * rate)).exp(), flutter_slope: steepest }
    }

    /// Longest the line ever reads past the set time, seconds (for its size).
    pub fn max_offset_seconds() -> f64 {
        MAX_PITCH_SWING / (TAU * WOW_HZ.min(FLUTTER_HZ))
    }

    /// Delay offset in seconds for the next sample; `amount` 0–1 of `MAX_PITCH_SWING`.
    pub fn next(&mut self, amount: f64) -> f64 {
        let target = amount.clamp(0.0, 1.0) * MAX_PITCH_SWING;
        self.depth = target + (self.depth - target) * self.glide;
        self.wow_phase = (self.wow_phase + TAU * WOW_HZ / self.rate) % TAU;
        self.flutter_phase = (self.flutter_phase + TAU * FLUTTER_HZ / self.rate) % TAU;
        if self.depth < 1e-9 {
            return 0.0;
        }
        // A sine delay A·sin(2πft) bends pitch by up to 2πf·A.
        let wow = WOW_SHARE * self.depth / (TAU * WOW_HZ) * self.wow_phase.sin();
        let flutter = (1.0 - WOW_SHARE) * self.depth / (TAU * FLUTTER_HZ * self.flutter_slope) * flutter_shape(self.flutter_phase);
        wow + flutter
    }
}
