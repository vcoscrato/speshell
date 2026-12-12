//! sugar/Bits.qml on common/Particles.qml: Sugar's particles, sugar sparkles, powdered
//! sugar sifted down, puffs of it, and cake crumbs, each a small shader drawn by its age
//! (Bits.frag).
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::palette::Palette;
use crate::themes::fx::particles::Particles;

pub const SPARKLE: f64 = 0.0;
/// Falls from the item's top over its height.
pub const SIFT: f64 = 1.0;
pub const PUFF: f64 = 2.0;
pub const CRUMB: f64 = 3.0;

pub fn bits(t: &Palette, clock: EffectClock) -> Particles {
    let props = vec![
        ("cInk", super::ink(t).into()),
        ("cFrost", super::frosting(t).into()),
        ("cFrostLight", super::frosting_light(t).into()),
        ("cFrostShade", super::frosting_shade(t).into()),
        ("cSparkle", super::sparkle(t).into()),
        ("cCream", super::cream(t).into()),
        ("cSponge", super::sponge(t).into()),
    ];
    Particles::new("sugar/Bits.frag", props, clock)
}
