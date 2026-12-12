//! water/Knob.qml on common/KnobStage.qml: a drop that stretches along its motion and
//! wobbles back, ringed by a ripple while held or hovered.
use crate::themes::fx::Frame;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::knob::{Hand, KnobEffect, KnobStage, Spring};
use crate::themes::fx::palette::Palette;

pub struct Knob {
    stage: KnobStage,
    // Lags the knob, overshooting a little, so the gap between them is its motion and the
    // wobble after it.
    trail: Spring,
    item: ShaderItem,
}

impl Knob {
    pub fn new(p: &Palette, hand: &Hand) -> Knob {
        let mut item = ShaderItem::new("water/Knob.frag");
        item.set("cWater", p.accent).set("cLight", p.sky).set("cFoam", p.text).set("cDeep", p.crust);
        Knob { stage: KnobStage::new(hand, true), trail: Spring::new(hand.travel, 6.0, 0.25), item }
    }
}

impl KnobEffect for Knob {
    fn set(&mut self, hand: &Hand) {
        self.stage.set(hand);
        self.trail.set(hand.travel);
    }

    fn advance(&mut self, dt: f64) {
        self.stage.advance(dt);
        self.trail.advance(dt);
    }

    fn animating(&self) -> bool {
        self.stage.animating() || self.trail.running()
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.stage.set_frame_rate(fps);
    }

    // Twice the knob, to fit the ripple.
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
            .set("stretch", ((h.travel - self.trail.value) / 14.0).clamp(-1.0, 1.0))
            .set("glow", self.stage.glow.value)
            .set("dim", if h.checked { 0.0 } else { 1.0 })
            .set("time", self.stage.time());
        frame.draw(&mut [&mut self.item]);
    }
}
