//! The Earth theme's effects, ported from shell/themes/earth. Their shaders are the
//! originals, unchanged.
mod backdrop;
mod boulders;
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

// Stone.js: one of a theme's neutral colors warmed toward its peach by `warmth`.
pub fn tone(color: Color, t: &Palette, warmth: f32) -> Color {
    mix(color, t.peach, warmth)
}
