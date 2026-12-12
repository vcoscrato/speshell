//! sugar/Clock.qml on common/Face.qml: a raspberry tart from above, its fluted shell
//! dusted with powdered sugar, glazed vanilla cream, raspberries at the hours, lancet hands
//! of dark chocolate, and a thread of coulis for the seconds.
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::Face;

pub fn clock_face(p: &Palette, x: f32, y: f32, size: f32) -> Face {
    let colors = vec![
        ("cCrust", super::choux(p)),
        ("cCrustDeep", super::choux_deep(p)),
        ("cCrustLight", super::sponge(p)),
        ("cCream", super::cream(p)),
        ("cCreamShade", super::cream_shade(p)),
        ("cSheen", super::sparkle(p)),
        ("cChocolate", super::chocolate(p)),
        ("cChocolateDark", super::chocolate_dark(p)),
        ("cBerry", super::berry(p)),
        ("cBerryDeep", super::berry_deep(p)),
        ("cBerryLight", super::berry_light(p)),
    ];
    Face::new("sugar/Clock.frag", colors, x, y, size)
}
