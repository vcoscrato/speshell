//! christmas/Bits.qml on common/Particles.qml: Christmas's particles, glints, snowflakes
//! that grow and break, tiny flakes, and a warm bloom of fairy lights, each a small shader
//! drawn by its age (Bits.frag).
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::palette::Palette;
use crate::themes::fx::particles::Particles;

pub const GLINT: f64 = 0.0;
/// Turned by its `turn`.
pub const FLAKE: f64 = 1.0;
pub const MOTE: f64 = 2.0;
pub const BLOOM: f64 = 3.0;

pub fn bits(t: &Palette, clock: EffectClock) -> Particles {
    let props = vec![
        ("turn", 0.0.into()),
        ("cSnow", super::snow(t).into()),
        ("cIce", super::ice(t).into()),
        ("cShade", super::pine_deep(t).into()),
        ("cSheen", t.text.into()),
        ("cGlow", super::glow(t).into()),
        ("cGold", super::gold(t).into()),
    ];
    Particles::new("christmas/Bits.frag", props, clock)
}
