//! cosmos/Backdrop.qml on common/BackdropStage.qml: a faint nebula lane and star dust
//! behind the bar, its dropdowns, and the launcher.
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::BackdropStage;

pub fn backdrop(p: &Palette, width: f32, height: f32) -> BackdropStage {
    BackdropStage::new("cosmos/Backdrop.frag", p, vec![("cDeep", p.crust), ("cText", p.text), ("cAccent", p.accent)], width, height)
}
