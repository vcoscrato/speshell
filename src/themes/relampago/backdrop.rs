//! relampago/Backdrop.qml on common/BackdropStage.qml: asphalt, a checkered flag in the
//! corner, pinstripes, and a forked bolt. Drawn once.
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::BackdropStage;

pub fn backdrop(p: &Palette, width: f32, height: f32) -> BackdropStage {
    let colors = vec![("cDeep", super::rubber(p)), ("cText", p.text), ("cPaint", super::paint(p)), ("cGlow", super::glow(p))];
    BackdropStage::new("relampago/Backdrop.frag", p, colors, width, height)
}
