//! The Air theme's effects, ported from shell/themes/air. Their shaders are the originals,
//! unchanged.
mod backdrop;
mod clock;
mod debris;
mod interactions;
mod knob;
mod launcher;
mod wallpaper;
mod wind;

pub use backdrop::backdrop;
pub use clock::clock_face;
pub use interactions::Interactions;
pub use knob::Knob;
pub use launcher::LauncherTransition;
pub use wallpaper::WallpaperTransition;
