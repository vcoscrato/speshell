//! fire/Backdrop.qml on common/BackdropStage.qml: banked heat glowing up from the bottom
//! edge in flame tongues, embers rising off it, and smoke darkening the top. Drawn once.
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::BackdropStage;

pub fn backdrop(p: &Palette, width: f32, height: f32) -> BackdropStage {
    let colors = vec![("cDeep", p.crust), ("cAccent", p.accent), ("cEmber", p.peach), ("cFlame", p.error)];
    BackdropStage::new("fire/Backdrop.frag", p, colors, width, height)
}
