//! relampago/Bits.qml on common/Particles.qml: Relâmpago's particles, drawn like cartoons:
//! sparks, tire smoke, comic starbursts, lightning strikes and arcs, and glints, each a
//! small shader drawn by its age (Bits.frag).
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::palette::Palette;
use crate::themes::fx::particles::Particles;

pub const SPARK: f64 = 0.0;
pub const SMOKE: f64 = 1.0;
pub const STAR: f64 = 2.0;
/// A strike from the item's top, landing in a little starburst; turn it with `angle`.
pub const STRIKE: f64 = 3.0;
pub const ARC: f64 = 4.0;
pub const GLINT: f64 = 5.0;
/// A strike landing without its burst, from the item's top; turn it with `angle`.
pub const BARE_STRIKE: f64 = 6.0;

pub fn bits(t: &Palette, clock: EffectClock) -> Particles {
    let props = vec![
        ("cCore", super::core(t).into()),
        ("cGlow", super::glow(t).into()),
        ("cEdge", super::edge(t).into()),
        ("cPaint", super::paint(t).into()),
        ("cRubber", super::rubber(t).into()),
        ("cSmoke", super::smoke(t).into()),
        ("cSmokeShade", super::smoke_shade(t).into()),
    ];
    Particles::new("relampago/Bits.frag", props, clock)
}
