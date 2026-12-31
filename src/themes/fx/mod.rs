//! Theme effects share the shell's GL context. Their GLSL 4.40 shaders draw
//! into Slint images or directly over a finished window.
pub mod check;
pub mod clock;
pub mod gpu;
pub mod host;
pub mod knob;
#[cfg(feature = "paint")]
mod painting;
pub mod particles;
#[cfg(feature = "diagnostics")]
mod scenes;
pub mod shader;
pub mod stage;
pub mod target;
pub mod theme;

pub use gpu::{Texture, gpu};
pub use host::Picture;
pub use shader::Shader;
pub use target::{Effect, Frame, InteractionEffect, LauncherEffect};

pub use super::{Look, Theme};

shader::shaders! {
    /// A texture as it is.
    Copy = "Copy.frag" { source: gpu::Sampler }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    /// The square of side `size` about a point.
    pub fn about((x, y): (f32, f32), size: f32) -> Rect {
        Rect::new(x - size / 2.0, y - size / 2.0, size, size)
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// The rectangle with `by` more on every side.
    pub fn grown(&self, by: f32) -> Rect {
        Rect::new(self.x - by, self.y - by, self.w + 2.0 * by, self.h + 2.0 * by)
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

/// A random index into `n` things.
pub fn random_index(n: usize) -> usize {
    ((random() * n as f64) as usize).min(n - 1)
}

/// Eases 0..1 in and out.
pub fn smooth(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

pub fn rnd(a: f64, b: f64) -> f64 {
    a + random() * (b - a)
}
