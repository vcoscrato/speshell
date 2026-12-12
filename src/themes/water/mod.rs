//! The Water theme's effects, ported from shell/themes/water. Their shaders are the
//! originals, unchanged.
mod backdrop;
mod clock;
mod interactions;
mod knob;
mod launcher;
mod wallpaper;
mod whip;

pub use backdrop::backdrop;
pub use clock::clock_face;
pub use interactions::Interactions;
pub use knob::Knob;
pub use launcher::LauncherTransition;
pub use wallpaper::WallpaperTransition;

use crate::themes::fx::palette::{Color, Palette, mix};

// Water.js: the theme's colors, from a palette.

pub fn deep(t: &Palette) -> Color {
    mix(t.accent, t.bg, 0.45)
}

pub fn mid(t: &Palette) -> Color {
    mix(t.accent, t.crust, 0.1)
}

pub fn light(t: &Palette) -> Color {
    t.sky
}

/// Foam and spray, brighter than any theme color.
pub fn foam(t: &Palette) -> Color {
    mix(t.text, t.sky, 0.2).lighter(1.15)
}
