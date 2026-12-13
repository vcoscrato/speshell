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

/// Each fragment has one vertex stage. Most draw a plain rectangle, even when
/// another pass in the same effect needs a mesh.
fn vertex_shader(frag: &str) -> &'static str {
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

thread_local! {
    /// Numbers for random() to give first, in order: a Qt run's, replayed by fx-check.
    static REPLAY: std::cell::RefCell<std::collections::VecDeque<f64>> = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

/// Makes random() give `values` first, in order, as fx-check replays the Math.random()
/// values a Qt run logged; returns how many the last replay left unused.
pub fn replay_random(values: Vec<f64>) -> usize {
    REPLAY.with(|r| r.replace(values.into()).len())
}

/// Math.random(): a number in 0..1, for the choices effects make at random.
pub fn random() -> f64 {
    if let Some(v) = REPLAY.with(|r| r.borrow_mut().pop_front()) {
        return v;
    }
    use std::hash::{BuildHasher, Hasher};
    // Each RandomState is keyed afresh, so hashing nothing gives a new number each time.
    let bits = std::collections::hash_map::RandomState::new().build_hasher().finish();
    (bits >> 11) as f64 / (1u64 << 53) as f64
}

/// Math.round, as V4 has it: half up.
pub fn js_round(v: f64) -> f64 {
    (v + 0.5).floor()
}
