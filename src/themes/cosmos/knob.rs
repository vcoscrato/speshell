//! cosmos/Knob.qml on common/KnobStage.qml: a banded planet whose moon orbits as it
//! travels, ringed while held or hovered.
use crate::themes::fx::Frame;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::knob::{Hand, KnobEffect, KnobStage};
use crate::themes::fx::palette::{Palette, mix};

pub struct Knob {
    stage: KnobStage,
    item: ShaderItem,
}

impl Knob {
    pub fn new(p: &Palette, hand: &Hand) -> Knob {
        let mut item = ShaderItem::new("cosmos/Knob.frag");
        // Taken toward the darkest, so the bands show whatever the accent.
        item.set("cBody", p.accent).set("cBand", mix(p.peach, p.crust, 0.3)).set("cLight", p.text).set("cShade", p.crust).set("cRing", p.subtext_bright);
        Knob { stage: KnobStage::new(hand, false), item }
    }
}

impl KnobEffect for Knob {
    fn set(&mut self, hand: &Hand) {
        self.stage.set(hand);
    }

    fn advance(&mut self, dt: f64) {
        self.stage.advance(dt);
    }

    fn animating(&self) -> bool {
        self.stage.animating()
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.stage.set_frame_rate(fps);
    }

    fn bounds(&self) -> Rect {
        let s = self.stage.size();
        Rect::new(s / 2.0 - s * 1.2, s / 2.0 - s * 1.2, s * 2.4, s * 2.4)
    }

    fn render(&mut self, frame: &mut Frame, at: (f32, f32)) {
        let (s, h) = (self.stage.size(), self.stage.hand);
        let b = self.bounds();
        self.item
            .set_rect(at.0 + b.x, at.1 + b.y, b.w, b.h)
            .set("area", (b.w, b.h))
            .set("size", s)
            .set("turn", h.travel / (s / 2.0).max(1.0))
            .set("glow", self.stage.glow.value)
            .set("dim", if h.checked { 0.0 } else { 1.0 });
        frame.draw(&mut [&mut self.item]);
    }
}
