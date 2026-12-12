//! earth/Clock.qml on common/Face.qml: a carved stone dial, layered and cracked, with
//! jade set at the hours, a pale stone hour hand and a jade minute hand, and a gold
//! pebble rolling round a groove with the seconds.
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::Face;

pub fn clock_face(p: &Palette, x: f32, y: f32, size: f32) -> Face {
    let colors = vec![
        ("cStone", p.card),
        ("cStoneLight", p.surface2),
        ("cRock", p.overlay),
        ("cLight", p.subtext_bright),
        ("cShade", p.crust),
        ("cWarm", p.peach),
        ("cJade", p.accent),
        ("cGlint", p.text),
        ("cGold", p.yellow),
    ];
    Face::new("earth/Clock.frag", colors, x, y, size)
}
