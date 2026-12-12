//! relampago/Knob.qml on common/KnobStage.qml: a cartoon racing wheel that rolls as it
//! travels, blurring and trailing speed dashes as it speeds along, and carries a bolt decal
//! along the filled track behind it; held or hovered, a charge runs along the decal and
//! zaps flick out round the wheel.
use crate::themes::fx::Frame;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::knob::{Hand, KnobEffect, KnobStage, Spring};
use crate::themes::fx::palette::{Palette, mix};

pub struct Knob {
    stage: KnobStage,
    // Lags the knob, so the gap between them is how fast it moves.
    trail: Spring,
    item: ShaderItem,
}

impl Knob {
    pub fn new(p: &Palette, hand: &Hand) -> Knob {
        let mut item = ShaderItem::new("relampago/Knob.frag");
        item.set("cTire", super::rubber(p))
            .set("cWall", mix(p.crust, p.text, 0.22))
            .set("cGold", super::glow(p))
            .set("cPaint", super::paint(p))
            .set("cCore", super::core(p))
            .set("cEdge", super::edge(p));
        Knob { stage: KnobStage::new(hand, true), trail: Spring::new(hand.travel, 9.0, 1.0), item }
    }

    // From the wheel's center back to the track's start, for the charge in the fill.
    fn reach(&self) -> f32 {
        let h = self.stage.hand;
        if h.checked { h.travel + h.size / 2.0 } else { 0.0 }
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

    // Back along the track to its start, and around the wheel.
    fn bounds(&self) -> Rect {
        let (s, reach) = (self.stage.size(), self.reach());
        Rect::new(s / 2.0 - reach - 4.0, s / 2.0 - s * 1.2, reach + 4.0 + s * 1.6, s * 2.4)
    }

    fn render(&mut self, frame: &mut Frame, at: (f32, f32)) {
        let (s, h, reach) = (self.stage.size(), self.stage.hand, self.reach());
        let b = self.bounds();
        self.item
            .set_rect(at.0 + b.x, at.1 + b.y, b.w, b.h)
            .set("area", (b.w, b.h))
            .set("center", (reach + 4.0, s * 1.2))
            .set("size", s)
            .set("back", reach)
            // Rolling: one turn per circumference travelled.
            .set("turn", h.travel / (s / 2.0).max(1.0))
            .set("speed", ((h.travel - self.trail.value) / 24.0).clamp(-1.0, 1.0))
            .set("glow", self.stage.glow.value)
            .set("dim", if h.checked { 0.0 } else { 1.0 })
            .set("time", self.stage.time());
        frame.draw(&mut [&mut self.item]);
    }
}
