//! water/Backdrop.qml on common/BackdropStage.qml: the panel seen from under water,
//! with light shafts and caustics near the surface, deepening below, and bubbles rising.
//! Drawn once.
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::BackdropStage;

pub fn backdrop(p: &Palette, width: f32, height: f32) -> BackdropStage {
    let colors = vec![("cDeep", p.crust), ("cText", p.text), ("cLight", p.sky)];
    BackdropStage::new("water/Backdrop.frag", p, colors, width, height)
}
