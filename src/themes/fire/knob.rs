//! fire/Knob.qml on common/KnobStage.qml: an ember whose cracks roll as it moves,
//! burning hotter while held or hovered, when a flame rises off it, leaning from its motion.
use crate::themes::fx::Frame;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::knob::{Hand, KnobEffect, KnobStage};
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::Animated;

pub struct Knob {
    stage: KnobStage,
    // Lags the knob, so the gap between them is its motion.
    trail: Animated,
    item: ShaderItem,
}

impl Knob {
    pub fn new(p: &Palette, hand: &Hand) -> Knob {
        let mut item = ShaderItem::new("fire/Knob.frag");
        item.set("cCore", super::core(p))
            .set("cMid", super::mid(p))
            .set("cOuter", super::outer(p))
            .set("cEdge", super::edge(p))
            .set("cCoal", p.crust)
            .set("cAsh", p.subtext);
        Knob { stage: KnobStage::new(hand, true), trail: Animated::new(hand.travel, 0.14), item }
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

    // Taller than the knob, above it, to fit the flame.
    fn bounds(&self) -> Rect {
        let s = self.stage.size();
        Rect::new(-s / 2.0, s / 2.0 - s * 2.4, s * 2.0, s * 3.4)
    }

    fn render(&mut self, frame: &mut Frame, at: (f32, f32)) {
        let (s, h) = (self.stage.size(), self.stage.hand);
        let b = self.bounds();
        self.item
            .set_rect(at.0 + b.x, at.1 + b.y, b.w, b.h)
            .set("area", (b.w, b.h))
            .set("center", (0.0, s * 0.7))
            .set("size", s)
            .set("turn", h.travel / (s / 2.0).max(1.0))
            .set("glow", self.stage.glow.value)
            .set("dim", if h.checked { 0.0 } else { 1.0 })
            .set("lean", ((self.trail.value - h.travel) / 12.0).clamp(-1.0, 1.0))
            .set("time", self.stage.time());
        frame.draw(&mut [&mut self.item]);
    }
}
