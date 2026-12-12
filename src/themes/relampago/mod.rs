//! The Relâmpago theme's effects, ported from shell/themes/relampago. Their shaders are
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
pub use wallpaper::WallpaperTransition;

use crate::themes::fx::palette::{Color, Palette, mix};

// Bolt.js: Relâmpago's colors, from a theme. Lightning burns brighter than any theme color.

/// A bolt's white-hot core.
pub fn core(t: &Palette) -> Color {
    mix(t.yellow, t.text, 0.55).lighter(1.15)
}

/// The yellow glow around it.
pub fn glow(t: &Palette) -> Color {
    t.yellow
}

/// Its orange outer edge.
pub fn edge(t: &Palette) -> Color {
    t.peach
}

/// The racing red of the paint.
pub fn paint(t: &Palette) -> Color {
    t.accent
}

/// Tires, skid marks, and outlines.
pub fn rubber(t: &Palette) -> Color {
    t.crust
}

/// Tire smoke, lit.
pub fn smoke(t: &Palette) -> Color {
    mix(t.subtext, t.text, 0.25)
}

/// Tire smoke, shaded.
pub fn smoke_shade(t: &Palette) -> Color {
    mix(t.overlay, t.bg, 0.25)
}
