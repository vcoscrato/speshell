//! water/Clock.qml on common/Face.qml: a pool seen from above, caustics drifting over
//! its floor, drops for the hours, glassy currents for hands around a whirlpool, and a
//! drop that falls each second and ripples where it lands.
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::Face;

pub fn clock_face(p: &Palette, x: f32, y: f32, size: f32) -> Face {
    let colors = vec![
        ("cDeep", super::deep(p)),
        ("cMid", super::mid(p)),
        ("cLight", super::light(p)),
        ("cFoam", super::foam(p)),
        ("cAbyss", p.crust),
        ("cRim", p.surface2),
        ("cTeal", p.teal),
    ];
    Face::new("water/Clock.frag", colors, x, y, size)
}
