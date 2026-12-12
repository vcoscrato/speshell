//! earth/Knob.qml: a lopsided stone that rolls as it moves, its jade vein brightening
//! while it is held. It fills its square, its glow and dim easing over 150 ms.
use crate::themes::fx::Frame;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::knob::{Hand, KnobEffect, KnobStage};
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::Animated;

pub struct Knob {
    // Its glow, without a clock: the stone has nothing that moves on its own.
    stage: KnobStage,
    dim: Animated,
    item: ShaderItem,
}

impl Knob {
    pub fn new(p: &Palette, hand: &Hand) -> Knob {
        let mut item = ShaderItem::new("earth/Knob.frag");
        item.set("cStone", p.overlay).set("cLight", p.subtext_bright).set("cShade", p.crust).set("cJade", p.accent).set("cGlint", p.text);
        let dim = Animated::new(if hand.checked { 0.0 } else { 1.0 }, 0.15);
        Knob { stage: KnobStage::new(hand, false), dim, item }
    }
}

impl KnobEffect for Knob {
    fn set(&mut self, hand: &Hand) {
        self.stage.set(hand);
        self.dim.set(if hand.checked { 0.0 } else { 1.0 });
    }

    fn advance(&mut self, dt: f64) {
        self.stage.advance(dt);
        self.dim.advance(dt);
    }

    fn animating(&self) -> bool {
        self.stage.animating() || self.dim.running()
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.stage.set_frame_rate(fps);
    }

    fn bounds(&self) -> Rect {
        let s = self.stage.size();
        Rect::new(0.0, 0.0, s, s)
    }

    fn render(&mut self, frame: &mut Frame, at: (f32, f32)) {
        let (s, h) = (self.stage.size(), self.stage.hand);
        self.item
            .set_rect(at.0, at.1, s, s)
            .set("size", s)
            // Rolling without slipping.
            .set("turn", h.travel / (s / 2.0).max(1.0))
            .set("glow", self.stage.glow.value)
            .set("dim", self.dim.value);
        frame.draw(&mut [&mut self.item]);
    }
}
