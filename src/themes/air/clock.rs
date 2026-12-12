//! air/Clock.qml on common/Face.qml: a dusky sky with cloud banks drifting and wind
//! circling its middle, a compass rose under a leaf and a feather for hands, and a leaf
//! riding the wind round the rim with the seconds.
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::Face;

pub fn clock_face(p: &Palette, x: f32, y: f32, size: f32) -> Face {
    let colors = vec![
        ("cSky", p.mantle),
        ("cDeep", p.crust),
        ("cCloud", p.card),
        ("cCloudLight", p.surface2),
        ("cRim", p.overlay),
        ("cWind", p.text),
        ("cDim", p.subtext),
        ("cAccent", p.accent),
        ("cLeaf", p.peach),
    ];
    Face::new("air/Clock.frag", colors, x, y, size)
}
