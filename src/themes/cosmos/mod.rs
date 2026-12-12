//! The Cosmos theme's effects, ported from shell/themes/cosmos. Their shaders are the
//! originals, unchanged.
mod backdrop;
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

/// Cosmos.js hot(): a star's white-hot core, brighter than any theme color.
pub fn hot(p: &Palette) -> Color {
    mix(p.text, p.yellow, 0.15).lighter(1.2)
}
