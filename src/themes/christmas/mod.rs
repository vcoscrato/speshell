//! The Christmas theme's effects, ported from shell/themes/christmas. Their shaders are
//! the originals, unchanged.
mod backdrop;
mod bits;
mod clock;
mod interactions;
mod knob;
mod launcher;
mod wallpaper;

pub use backdrop::backdrop;
pub use clock::clock_face;
pub use interactions::Interactions;
pub use knob::Knob;
pub use launcher::LauncherTransition;
pub use wallpaper::{Picks, WallpaperTransition};

use crate::themes::fx::palette::{Color, Palette, mix};

// Christmas.js: the theme's colors, from a palette.

/// Fresh snow, lit by the moon.
pub fn snow(t: &Palette) -> Color {
    mix(t.text, t.sky, 0.12)
}

/// Snow in shade.
pub fn snow_shade(t: &Palette) -> Color {
    mix(mix(t.text, t.blue, 0.4), t.bg, 0.35)
}

/// Clear ice and frost.
pub fn ice(t: &Palette) -> Color {
    mix(t.sky, t.text, 0.35)
}

/// Fir needles: lit, mid, and deep in a bough.
pub fn pine_light(t: &Palette) -> Color {
    mix(t.success, t.teal, 0.25)
}

pub fn pine(t: &Palette) -> Color {
    mix(t.success, t.crust, 0.5)
}

pub fn pine_deep(t: &Palette) -> Color {
    mix(t.success, t.crust, 0.75)
}

/// Holly berries and cranberry red.
pub fn berry(t: &Palette) -> Color {
    t.error
}

pub fn berry_deep(t: &Palette) -> Color {
    mix(t.error, t.crust, 0.45)
}

pub fn berry_light(t: &Palette) -> Color {
    mix(t.error, t.text, 0.35)
}

/// Holly leaves: glossy, darker and warmer than fir, and their sheen.
pub fn holly(t: &Palette) -> Color {
    mix(t.success, t.crust, 0.4)
}

pub fn holly_light(t: &Palette) -> Color {
    mix(t.success, t.text, 0.25)
}

/// Gilt: ribbon, star, and the light of a candle.
pub fn gold(t: &Palette) -> Color {
    mix(t.yellow, t.peach, 0.2)
}

pub fn gold_deep(t: &Palette) -> Color {
    mix(gold(t), t.crust, 0.4)
}

pub fn glow(t: &Palette) -> Color {
    t.yellow.lighter(1.25)
}

/// The bulbs of a string of fairy lights, in turn.
pub fn bulbs(t: &Palette) -> [Color; 5] {
    [t.error, t.yellow, t.success, t.sky, t.peach]
}
