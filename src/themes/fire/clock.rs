//! fire/Clock.qml on common/Face.qml: a disc of charcoal cracked with embers inside a
//! ring of low flames, forged blades for hands, their edges hot, and an ember running
//! round with the seconds.
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::Face;

pub fn clock_face(p: &Palette, x: f32, y: f32, size: f32) -> Face {
    let colors = vec![
        ("cCoal", p.crust),
        ("cAsh", p.mantle),
        ("cIron", p.card_hover),
        ("cRim", p.surface2),
        ("cCore", super::core(p)),
        ("cMid", super::mid(p)),
        ("cOuter", super::outer(p)),
        ("cEdge", super::edge(p)),
    ];
    Face::new("fire/Clock.frag", colors, x, y, size)
}
