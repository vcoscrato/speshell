//! air/Knob.qml on common/KnobStage.qml: a ball of wind whose spiral arms spin as it
//! travels, with wisps circling it while held or hovered.
use crate::themes::fx::Frame;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::knob::{Hand, KnobEffect, KnobStage};
use crate::themes::fx::palette::Palette;

pub struct Knob {
    stage: KnobStage,
    item: ShaderItem,
}

impl Knob {
    pub fn new(p: &Palette, hand: &Hand) -> Knob {
        let mut item = ShaderItem::new("air/Knob.frag");
        item.set("cBody", p.bg).set("cWind", p.text).set("cAccent", p.accent).set("cOutline", p.crust);
        Knob { stage: KnobStage::new(hand, true), item }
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

    // Twice the knob, to fit the wisps.
    fn bounds(&self) -> Rect {
        let s = self.stage.size();
        Rect::new(-s / 2.0, -s / 2.0, s * 2.0, s * 2.0)
    }

    fn render(&mut self, frame: &mut Frame, at: (f32, f32)) {
        let (s, h) = (self.stage.size(), self.stage.hand);
        let b = self.bounds();
        self.item
            .set_rect(at.0 + b.x, at.1 + b.y, b.w, b.h)
            .set("area", (b.w, b.h))
            .set("size", s)
            // Spinning twice as fast as it would roll.
            .set("turn", h.travel / (s / 4.0).max(1.0))
            .set("glow", self.stage.glow.value)
            .set("dim", if h.checked { 0.0 } else { 1.0 })
            .set("time", self.stage.time());
        frame.draw(&mut [&mut self.item]);
    }
}
