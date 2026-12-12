//! The Sugar theme's effects, ported from shell/themes/sugar. Their shaders are the
//! originals, unchanged.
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
pub use wallpaper::WallpaperTransition;

use crate::themes::fx::palette::{Color, Palette, mix};

// Sugar.js: the theme's colors, from a palette.

/// Frosting: the accent, lit and shaded.
pub fn frosting(t: &Palette) -> Color {
    t.accent
}

pub fn frosting_light(t: &Palette) -> Color {
    mix(t.accent, t.text, 0.55)
}

pub fn frosting_shade(t: &Palette) -> Color {
    mix(t.accent, t.crust, 0.3)
}

/// Vanilla cream, and the sponge inside a cake.
pub fn cream(t: &Palette) -> Color {
    mix(t.text, t.yellow, 0.18)
}

pub fn cream_shade(t: &Palette) -> Color {
    mix(cream(t), chocolate(t), 0.3)
}

pub fn sponge(t: &Palette) -> Color {
    mix(mix(t.yellow, t.peach, 0.35), t.text, 0.25)
}

/// Choux pastry, baked golden, and browner where it baked most.
pub fn choux(t: &Palette) -> Color {
    mix(sponge(t), chocolate(t), 0.42)
}

pub fn choux_deep(t: &Palette) -> Color {
    mix(sponge(t), chocolate(t), 0.72)
}

/// Chocolate, and the darkest of it, for shadows and soft edges.
pub fn chocolate(t: &Palette) -> Color {
    mix(t.bg, t.peach, 0.12)
}

pub fn chocolate_dark(t: &Palette) -> Color {
    mix(chocolate(t), t.crust, 0.55)
}

pub fn ink(t: &Palette) -> Color {
    t.crust
}

/// Sugar's sparkle, brighter than any theme color.
pub fn sparkle(t: &Palette) -> Color {
    t.text.lighter(1.04)
}

/// Raspberry, from the theme's red, lit and in shadow.
pub fn berry(t: &Palette) -> Color {
    mix(t.error, t.crust, 0.12)
}

pub fn berry_deep(t: &Palette) -> Color {
    mix(t.error, t.crust, 0.6)
}

pub fn berry_light(t: &Palette) -> Color {
    mix(t.error, t.text, 0.3)
}

/// A cherry's stem, green turning to wood.
pub fn stem(t: &Palette) -> Color {
    mix(t.success, wood(t), 0.55)
}

/// Gold, for leaf and dragées.
pub fn gold(t: &Palette) -> Color {
    mix(t.yellow, t.peach, 0.3)
}

pub fn gold_shade(t: &Palette) -> Color {
    mix(gold(t), chocolate(t), 0.5)
}

/// A spatula's wooden handle.
pub fn wood(t: &Palette) -> Color {
    mix(t.peach, t.bg, 0.45)
}

/// A piping bag's nozzle.
pub fn metal(t: &Palette) -> Color {
    mix(t.subtext, t.text, 0.35)
}

pub fn metal_shade(t: &Palette) -> Color {
    mix(t.overlay, t.bg, 0.2)
}
