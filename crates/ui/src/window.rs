//! Keeps every Polish plugin window on the screen, at any resolution and any desktop scaling.
//!
//! In egui-baseview the window is always "layout size × zoom": the layout keeps its size in points
//! and the zoom decides how big that is on screen. So fitting the screen means capping the zoom:
//! the size the user chose in SCALE, but never more than what fits the monitor.
//!
//! ponytail: measures the primary monitor once per process (X11 RandR); a window dragged to a
//! smaller second monitor keeps the primary's limit. Upgrade path: re-measure on move.

use egui::Vec2;
use std::sync::OnceLock;

/// The SCALE menu's sizes.
pub const SCALES: [f32; 6] = [0.75, 1.0, 1.25, 1.5, 1.75, 2.0];
/// The size a plugin opens at when nothing usable was saved.
const FALLBACK_SCALE: f32 = 1.0;
/// Below this, text is too small to read; screens that need less than this are smaller than ~640 px.
const MIN_ZOOM: f32 = 0.5;
/// Share of the monitor a plugin window may use, leaving room for the host's title bar, the
/// desktop's panels and the window's position.
const USABLE_WIDTH: f32 = 0.95;
const USABLE_HEIGHT: f32 = 0.85;
/// Zoom changes smaller than this are ignored, so rounding never makes the window jitter.
const ZOOM_TOLERANCE: f32 = 0.005;

/// The SCALE saved in the project, kept to the menu's range: a damaged or edited project could hold
/// 0, a huge number or NaN, which would make the window vanish or fill memory.
pub fn saved_scale(saved: &atomic_float::AtomicF32) -> f32 {
    let scale = saved.load(std::sync::atomic::Ordering::Relaxed);
    if scale.is_finite() { scale.clamp(SCALES[0], SCALES[SCALES.len() - 1]) } else { FALLBACK_SCALE }
}

/// A monitor in physical pixels and its desktop scaling (1.25 = 125 %).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub width_px: f32,
    pub height_px: f32,
    /// Only set when overridden for testing; normally the window's own scaling is used.
    pub scale: Option<f32>,
}

/// The primary monitor, measured once. `POLISH_SCREEN=1366x768@1.25` overrides it (for testing
/// how windows fit on other screens).
pub fn screen() -> Option<Screen> {
    static SCREEN: OnceLock<Option<Screen>> = OnceLock::new();
    *SCREEN.get_or_init(|| std::env::var("POLISH_SCREEN").ok().and_then(|value| parse_screen(&value)).or_else(primary_monitor))
}

fn parse_screen(value: &str) -> Option<Screen> {
    let (size, scale) = value.split_once('@').map_or((value, None), |(size, scale)| (size, scale.parse().ok()));
    let (width, height) = size.split_once('x')?;
    Some(Screen { width_px: width.parse().ok()?, height_px: height.parse().ok()?, scale })
}

#[cfg(target_os = "linux")]
fn primary_monitor() -> Option<Screen> {
    use x11rb::connection::Connection;
    use x11rb::protocol::randr::ConnectionExt;
    let (connection, screen_index) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots.get(screen_index)?;
    let whole = Screen { width_px: root.width_in_pixels as f32, height_px: root.height_in_pixels as f32, scale: None };
    let Some(monitors) = connection.randr_get_monitors(root.root, true).ok().and_then(|cookie| cookie.reply().ok()) else {
        return Some(whole);
    };
    let primary = monitors.monitors.iter().find(|monitor| monitor.primary).or(monitors.monitors.first());
    Some(primary.map_or(whole, |monitor| Screen { width_px: monitor.width as f32, height_px: monitor.height as f32, scale: None }))
}

#[cfg(not(target_os = "linux"))]
fn primary_monitor() -> Option<Screen> {
    None
}

/// The smallest window (in logical pixels) the host may make: the layout at [`MIN_ZOOM`].
pub fn smallest_window(layout: nice_plug::editor::dpi::LogicalSize<f32>) -> nice_plug::editor::dpi::LogicalSize<f32> {
    nice_plug::editor::dpi::LogicalSize::new(layout.width * MIN_ZOOM, layout.height * MIN_ZOOM)
}

/// Largest zoom at which a layout of `points` fits on `screen` with the desktop's `system_scale`.
fn fitting_zoom(points: Vec2, screen: Screen, system_scale: f32) -> f32 {
    let scale = screen.scale.unwrap_or(system_scale).max(f32::EPSILON);
    let usable = Vec2::new(screen.width_px * USABLE_WIDTH, screen.height_px * USABLE_HEIGHT) / scale;
    (usable.x / points.x).min(usable.y / points.y)
}

/// The zoom to use: the user's choice, reduced so the window fits, never below [`MIN_ZOOM`].
pub fn effective_zoom(chosen: f32, fitting: Option<f32>) -> f32 {
    fitting.map_or(chosen, |fitting| chosen.min(fitting)).max(MIN_ZOOM)
}

/// Call every frame: sets the zoom to the user's choice capped to the screen. Returns the largest
/// zoom that fits, for the SCALE menu. `layout` is the plugin's layout size in points; measuring the
/// live window instead feeds back on itself while a resize is in flight and shrinks to the minimum.
pub fn keep_on_screen(ctx: &egui::Context, chosen: f32, layout: Vec2) -> Option<f32> {
    let system_scale = ctx.input(|input| input.viewport().native_pixels_per_point).unwrap_or(1.0);
    let fitting = screen().map(|screen| fitting_zoom(layout, screen, system_scale));
    let target = effective_zoom(chosen, fitting);
    if (ctx.zoom_factor() - target).abs() > ZOOM_TOLERANCE {
        ctx.set_zoom_factor(target);
    }
    fitting
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_scale_stays_in_the_menu_range() {
        let read = |value: f32| saved_scale(&atomic_float::AtomicF32::new(value));
        assert_eq!(read(1.25), 1.25);
        assert_eq!(read(0.0), SCALES[0]);
        assert_eq!(read(1e9), SCALES[SCALES.len() - 1]);
        assert_eq!(read(f32::NAN), FALLBACK_SCALE);
    }

    const LAYOUT: Vec2 = Vec2::new(1180.0, 830.0);

    fn zoom_on(screen: &str, chosen: f32) -> f32 {
        let screen = parse_screen(screen).unwrap();
        effective_zoom(chosen, Some(fitting_zoom(LAYOUT, screen, 1.0)))
    }

    fn fits(screen: &str, chosen: f32) -> bool {
        let parsed = parse_screen(screen).unwrap();
        let window_px = LAYOUT * zoom_on(screen, chosen) * parsed.scale.unwrap();
        window_px.x <= parsed.width_px && window_px.y <= parsed.height_px
    }

    #[test]
    fn every_common_screen_and_scaling_fits_at_every_menu_size() {
        for screen in ["1366x768@1", "1280x800@1", "1920x1080@1", "1920x1080@1.25", "1920x1080@1.5", "2560x1440@1", "2560x1600@2", "3840x2160@1", "3840x2160@2", "1024x640@1"] {
            for chosen in SCALES {
                assert!(fits(screen, chosen), "{screen} at {chosen}");
            }
        }
    }

    #[test]
    fn a_choice_that_fits_is_kept() {
        assert_eq!(zoom_on("3840x2160@1", 1.5), 1.5);
        assert_eq!(zoom_on("1920x1080@1", 1.0), 1.0);
    }

    #[test]
    fn small_screens_shrink_but_not_below_the_minimum() {
        let laptop = zoom_on("1366x768@1", 1.0);
        assert!((0.7..0.8).contains(&laptop), "{laptop}");
        assert_eq!(zoom_on("640x400@1", 1.0), MIN_ZOOM);
    }

    #[test]
    fn screen_override_parses() {
        assert_eq!(parse_screen("1366x768@1.25"), Some(Screen { width_px: 1366.0, height_px: 768.0, scale: Some(1.25) }));
        assert_eq!(parse_screen("800x600"), Some(Screen { width_px: 800.0, height_px: 600.0, scale: None }));
        assert_eq!(parse_screen("big"), None);
    }
}
