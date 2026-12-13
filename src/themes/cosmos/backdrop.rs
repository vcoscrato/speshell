//! A faint nebula and star dust behind the reference scenes.
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::BackdropStage;

pub fn backdrop(p: &Palette, width: f32, height: f32) -> BackdropStage {
    BackdropStage::new("cosmos/Backdrop.frag", p, vec![("cDeep", p.crust), ("cText", p.text), ("cAccent", p.accent)], width, height)
}
