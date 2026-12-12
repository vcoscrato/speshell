//! christmas/Clock.qml on common/Face.qml: an evergreen wreath from above round a night
//! with a few snowflakes falling, holly and berries at the hours and a red bow at six,
//! gilt hands, and a bead of light running round inside the wreath with the seconds.
use crate::themes::fx::palette::{Palette, mix};
use crate::themes::fx::stage::Face;

pub fn clock_face(p: &Palette, x: f32, y: f32, size: f32) -> Face {
    let colors = vec![
        ("cNight", mix(p.crust, p.blue, 0.06)),
        ("cShadow", p.crust),
        ("cPineDeep", super::pine_deep(p)),
        ("cPine", super::pine(p)),
        ("cPineLight", super::pine_light(p)),
        ("cHolly", super::holly(p)),
        ("cHollyLight", super::holly_light(p)),
        ("cBerry", super::berry(p)),
        ("cBerryDeep", super::berry_deep(p)),
        ("cBerryLight", super::berry_light(p)),
        ("cGold", super::gold(p)),
        ("cGoldDeep", super::gold_deep(p)),
        ("cGlint", p.text),
        ("cGlow", super::glow(p)),
        ("cSnow", super::snow(p)),
    ];
    Face::new("christmas/Clock.frag", colors, x, y, size)
}
