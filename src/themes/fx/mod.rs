//! Theme effects share the shell's GL context. Their GLSL 4.40 shaders draw
//! into Slint images or directly over a finished window.
pub mod check;
pub mod clock;
pub mod gpu;
pub mod host;
pub mod item;
pub mod knob;
pub mod palette;
pub mod particles;
#[cfg(feature = "diagnostics")]
mod scenes;
pub mod stage;
pub mod target;
pub mod theme;

pub use gpu::{Texture, gpu};
pub use host::Picture;
pub use item::Rect;
pub use target::{Effect, Frame, InteractionEffect, LauncherEffect};
pub use theme::Theme;

include!(concat!(env!("OUT_DIR"), "/fx_shaders.rs"));

/// A theme shader's source, includes inlined ("cosmos/Clock.frag"; "qt.vert").
pub fn shader_source(name: &str) -> Option<&'static str> {
    SHADERS.binary_search_by(|s| s.0.cmp(name)).ok().map(|i| SHADERS[i].1)
}

/// A theme's wallpaper painting shader: lowercase filename ("air/cloud-sea.frag"), as
/// opposed to PascalCase effect shaders.
pub fn is_painting(name: &str) -> bool {
    name.split_once('/').is_some_and(|(_, file)| file.starts_with(|c: char| c.is_ascii_lowercase()) && file.ends_with(".frag"))
}

/// Each fragment has one vertex stage. Most draw a plain rectangle, even when
/// another pass in the same effect needs a mesh.
pub(crate) fn vertex_shader(frag: &str) -> &'static str {
    match frag {
        "air/Debris.frag" => "air/Debris.vert",
        "christmas/LauncherTransition.decor.frag" => "christmas/LauncherTransition.decor.vert",
        "earth/Boulders.frag" | "earth/Boulders.rock.frag" => "earth/Boulders.vert",
        "earth/LauncherTransition.ground.frag" => "earth/LauncherTransition.ground.vert",
        "earth/LauncherTransition.frag" => "earth/LauncherTransition.vert",
        "earth/WallpaperTransition.chip.frag" | "earth/WallpaperTransition.dust.frag" | "earth/WallpaperTransition.shard.frag" => {
            "earth/WallpaperTransition.vert"
        }
        _ => "qt.vert",
    }
}

/// A random number in 0..1 for effect variation.
pub fn random() -> f64 {
    #[cfg(feature = "diagnostics")]
    if let Some(value) = scenes::next_random() {
        return value;
    }
    use std::hash::{BuildHasher, Hasher};
    // Each RandomState is keyed afresh, so hashing nothing gives a new number each time.
    let bits = std::collections::hash_map::RandomState::new().build_hasher().finish();
    (bits >> 11) as f64 / (1u64 << 53) as f64
}

pub fn rnd(a: f64, b: f64) -> f64 {
    a + random() * (b - a)
}
