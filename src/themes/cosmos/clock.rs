//! cosmos/Clock.qml on common/Face.qml and common/ClockTime.qml: an orrery whose hour
//! planet and ringed minute giant circle the sun, a comet running the seconds.
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::Face;

pub fn clock_face(p: &Palette, x: f32, y: f32, size: f32) -> Face {
    let colors = vec![
        ("cSpace", p.mantle),
        ("cDeep", p.crust),
        ("cRim", p.surface2),
        ("cText", p.text),
        ("cDim", p.subtext),
        ("cSun", p.yellow),
        ("cSunEdge", p.accent),
        ("cHour", p.error),
        ("cHourBand", p.peach),
        ("cMinute", p.sky),
        ("cMinuteBand", p.teal),
        ("cNebula", p.pink),
    ];
    Face::new("cosmos/Clock.frag", colors, x, y, size)
}
