//! The assistant reads the settings, not the audio: how far the pitch wobbles (RESEARCH.md "The one
//! formula") and, from the analysis thread, how the output folds to mono. When the wobble is wide or
//! seasick it suggests the Depth that brings the widest module back to the edge of "clear".

use crate::dsp::Settings;
use crate::dsp::measure::{self, Module, Wobble};

/// Wobble bands, ± cents (accepted by Pierre 2026-11-21).
pub const SUBTLE_CENTS: f64 = 5.0;
pub const CLEAR_CENTS: f64 = 15.0;
pub const WIDE_CENTS: f64 = 25.0;
/// From this rate up a wobble reads as vibrato or shimmer, not as being out of tune (Demany 1998).
pub const VIBRATO_RATE_HZ: f64 = 5.0;
const BISECTION_STEPS: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Subtle,
    Clear,
    Wide,
    Seasick,
    Vibrato,
}

impl Verdict {
    pub fn of(wobble: &Wobble) -> Self {
        match wobble.cents {
            _ if wobble.rate_hz >= VIBRATO_RATE_HZ && wobble.cents > CLEAR_CENTS => Self::Vibrato,
            cents if cents < SUBTLE_CENTS => Self::Subtle,
            cents if cents <= CLEAR_CENTS => Self::Clear,
            cents if cents <= WIDE_CENTS => Self::Wide,
            _ => Self::Seasick,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Subtle => "subtle",
            Self::Clear => "clear",
            Self::Wide => "wide",
            Self::Seasick => "seasick",
            Self::Vibrato => "vibrato",
        }
    }

    pub fn needs_taming(self) -> bool {
        matches!(self, Self::Wide | Self::Seasick)
    }
}

/// A new Depth for one module, in that module's own unit (ms or octaves).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Suggestion {
    pub module: Module,
    pub depth: f64,
}

fn depth_of(settings: &Settings, module: Module) -> f64 {
    match module {
        Module::Phaser => settings.phaser.depth_octaves,
        Module::Flanger => settings.flanger.depth_ms,
        Module::Chorus => settings.chorus.depth_ms,
    }
}

fn with_depth(settings: &Settings, module: Module, depth: f64) -> Settings {
    let mut changed = *settings;
    match module {
        Module::Phaser => changed.phaser.depth_octaves = depth,
        Module::Flanger => changed.flanger.depth_ms = depth,
        Module::Chorus => changed.chorus.depth_ms = depth,
    }
    changed
}

fn wobble_of(settings: &Settings, module: Module) -> f64 {
    measure::module_wobbles(settings).into_iter().find(|(found, ..)| *found == module).map_or(0.0, |(_, _, cents, _)| cents)
}

/// The Depth that brings the widest module to `CLEAR_CENTS`, if the wobble is wide or seasick.
/// Wobble only grows with Depth, so a bisection between 0 and today's Depth finds it.
pub fn suggest(settings: &Settings) -> Option<Suggestion> {
    let wobble = measure::wobble(settings)?;
    if !Verdict::of(&wobble).needs_taming() {
        return None;
    }
    let (mut low, mut high) = (0.0, depth_of(settings, wobble.module));
    for _ in 0..BISECTION_STEPS {
        let middle = 0.5 * (low + high);
        if wobble_of(&with_depth(settings, wobble.module, middle), wobble.module) > CLEAR_CENTS {
            high = middle;
        } else {
            low = middle;
        }
    }
    Some(Suggestion { module: wobble.module, depth: low })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verdict_bands() {
        let at = |cents: f64, rate_hz: f64| Verdict::of(&Wobble { cents, module: Module::Chorus, rate_hz });
        assert_eq!(at(3.0, 0.5), Verdict::Subtle);
        assert_eq!(at(8.0, 0.5), Verdict::Clear);
        assert_eq!(at(20.0, 0.5), Verdict::Wide);
        assert_eq!(at(40.0, 0.5), Verdict::Seasick);
        assert_eq!(at(40.0, 5.0), Verdict::Vibrato);
        assert_eq!(at(8.0, 6.0), Verdict::Clear);
    }

    /// A seasick setting on any module is brought back to 15 ¢; a clear one is left alone.
    #[test]
    fn suggestion_lands_on_fifteen_cents() {
        assert_eq!(suggest(&Settings::default()), None);
        let mut chorus = Settings::default();
        chorus.chorus.depth_ms = 6.0;
        let mut phaser = Settings::default();
        (phaser.chorus.enabled, phaser.phaser.enabled, phaser.phaser.depth_octaves) = (false, true, 4.5);
        let mut flanger = Settings::default();
        (flanger.chorus.enabled, flanger.flanger.enabled, flanger.flanger.rate_hz) = (false, true, 1.0);
        for settings in [chorus, phaser, flanger] {
            let suggestion = suggest(&settings).expect("seasick");
            let tamed = with_depth(&settings, suggestion.module, suggestion.depth);
            assert!((measure::wobble(&tamed).unwrap().cents - CLEAR_CENTS).abs() < 0.05, "{suggestion:?}");
        }
    }
}
