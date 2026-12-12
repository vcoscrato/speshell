//! air/Backdrop.qml on common/BackdropStage.qml: two banks of cloud, threads of wind
//! curling across the panel, and a few leaves caught in them. Drawn once.
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::BackdropStage;

pub fn backdrop(p: &Palette, width: f32, height: f32) -> BackdropStage {
    let colors = vec![("cDeep", p.crust), ("cText", p.text), ("cAccent", p.accent), ("cLeafBack", p.peach)];
    BackdropStage::new("air/Backdrop.frag", p, colors, width, height)
}
