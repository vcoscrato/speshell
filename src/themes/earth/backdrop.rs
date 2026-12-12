//! earth/Backdrop.qml on common/BackdropStage.qml: the panel as a cut through layered
//! rock, cracked here and there, with pebbles in it. Drawn once.
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::BackdropStage;

pub fn backdrop(p: &Palette, width: f32, height: f32) -> BackdropStage {
    let colors = vec![("cDeep", p.crust), ("cText", p.text)];
    BackdropStage::new("earth/Backdrop.frag", p, colors, width, height)
}
