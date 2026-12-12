//! water/Whip.qml: a water whip along a log spiral (Whip.frag).
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::{Color, Palette};

pub struct WhipParams {
    pub rect: Rect,
    pub visible: bool,
    pub time: f32,
    pub center: (f32, f32),
    pub r0: f32,
    pub k: f32,
    pub th0: f32,
    pub spin: f32,
    pub head: f32,
    pub len: f32,
    pub tube_width: f32,
}

pub struct Whip {
    c_deep: Color,
    c_mid: Color,
    c_light: Color,
    c_foam: Color,
    pub item: ShaderItem,
}

impl Whip {
    pub fn new(t: &Palette) -> Whip {
        Whip { c_deep: super::deep(t), c_mid: super::mid(t), c_light: super::light(t), c_foam: super::foam(t), item: ShaderItem::new("water/Whip.frag") }
    }

    pub fn prepare(&mut self, p: &WhipParams) {
        self.item.visible = p.visible;
        self.item.set_rect(p.rect.x, p.rect.y, p.rect.w, p.rect.h);
        if !self.item.visible || p.rect.w <= 0.0 || p.rect.h <= 0.0 {
            return;
        }
        self.item
            .set("time", p.time)
            .set("resolution", (p.rect.w, p.rect.h))
            .set("center", p.center)
            .set("r0", p.r0)
            .set("k", p.k)
            .set("th0", p.th0)
            .set("spin", p.spin)
            .set("head", p.head)
            .set("len", p.len)
            .set("tubeWidth", p.tube_width)
            .set("cDeep", self.c_deep)
            .set("cMid", self.c_mid)
            .set("cLight", self.c_light)
            .set("cFoam", self.c_foam);
    }
}
