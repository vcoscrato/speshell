//! christmas/Backdrop.qml on common/BackdropStage.qml: a winter pine night. Low down,
//! snow-laden firs at two depths on a far snowfield, one hung with a string of warm
//! lights, and a snow bank along the bottom; a few still snowflakes in the air.
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::BackdropStage;

pub fn backdrop(p: &Palette, width: f32, height: f32) -> BackdropStage {
    let colors = vec![
        ("cDeep", p.crust),
        ("cIce", super::ice(p)),
        ("cSnow", super::snow(p)),
        ("cSnowShade", super::snow_shade(p)),
        ("cGold", super::gold(p)),
        ("cGlow", super::glow(p)),
        ("cBerry", super::berry(p)),
    ];
    BackdropStage::new("christmas/Backdrop.frag", p, colors, width, height)
}
