//! sugar/Backdrop.qml on common/BackdropStage.qml: dark chocolate drizzled with cream,
//! and a piped shell border of frosting along the bottom. Drawn once.
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::BackdropStage;

pub fn backdrop(p: &Palette, width: f32, height: f32) -> BackdropStage {
    let colors = vec![("cInk", super::ink(p)), ("cCream", super::cream(p)), ("cFrost", super::frosting(p))];
    BackdropStage::new("sugar/Backdrop.frag", p, colors, width, height)
}
