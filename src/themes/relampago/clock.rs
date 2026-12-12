//! relampago/Clock.qml on common/Face.qml: a racing tachometer. Asphalt under a scale of
//! minute ticks with a redline before twelve, needles for hands on a checkered cap, and a
//! bolt of lightning that strikes from the cap to the second's tick, crackling.
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::Face;

pub fn clock_face(p: &Palette, x: f32, y: f32, size: f32) -> Face {
    let colors = vec![
        ("cAsphalt", p.bg),
        ("cRubber", super::rubber(p)),
        ("cBezel", p.surface2),
        ("cTick", p.text),
        ("cDim", p.overlay),
        ("cPaint", super::paint(p)),
        ("cCore", super::core(p)),
        ("cGlow", super::glow(p)),
        ("cEdge", super::edge(p)),
    ];
    let mut face = Face::new("relampago/Clock.frag", colors, x, y, size);
    // The whole second, so each bolt takes its own shape.
    face.uniforms = |time, item| {
        item.set("secondIndex", time.seconds as f32);
    };
    face
}
