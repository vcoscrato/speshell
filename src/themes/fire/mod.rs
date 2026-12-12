//! The Fire theme's effects, ported from shell/themes/fire. Their shaders are the
//! originals, unchanged.
mod backdrop;
mod clock;
mod flames;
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

// Flame.js: Fire's colors, from a theme's warm colors. Flames burn brighter than any theme color.

pub fn core(t: &Palette) -> Color {
    mix(t.accent, t.text, 0.2).lighter(1.5)
}

pub fn mid(t: &Palette) -> Color {
    mix(t.accent, t.peach, 0.35).lighter(1.05)
}

pub fn outer(t: &Palette) -> Color {
    mix(t.error, t.peach, 0.2)
}

pub fn edge(t: &Palette) -> Color {
    mix(t.error, t.crust, 0.35)
}

/// The glow ahead of a burn front.
pub fn glow(t: &Palette) -> Color {
    t.peach
}

/// The char band behind a burn front; deeper over the wallpaper.
pub fn charred(t: &Palette, deep: bool) -> Color {
    mix(t.crust, t.error, if deep { 0.1 } else { 0.2 })
}

/// The scorch on what a burn front is about to consume.
pub fn scorch(t: &Palette) -> Color {
    mix(t.crust, t.peach, 0.3)
}
