//! christmas/Knob.qml on common/KnobStage.qml: a glass bauble with a metal cap and a gilt
//! band, rolling as it travels. On a slider it trails a string of fairy lights on a dark wire
//! along the filled track, back to the track's start; on a switch it draws the whole switch,
//! a short string of bulbs dark when off and lit when on, the bauble rolling along it. Held,
//! it warms and glows; hovered, it sways a little.
use crate::themes::fx::Frame;
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::knob::{Hand, KnobEffect, KnobStage};
use crate::themes::fx::palette::{Palette, mix};
use crate::themes::fx::stage::Animated;

pub struct Knob {
    stage: KnobStage,
    palette: Palette,
    // The knob's size at rest, which sets the lights' spacing and the rolling, so neither
    // jumps as the knob grows under the hand.
    unit: f32,
    warm: Animated,
    fill: Animated,
    near: Animated,
    // Switched on, the bulbs come on one by one, flickering, over 420 ms.
    kindle: Animated,
    // Hovered, it swings from a nudge and keeps a slight sway, on a clock that runs only then.
    swaying: Option<EffectClock>,
    frame_rate: u32,
    item: ShaderItem,
}

fn on(b: bool) -> f32 {
    if b { 1.0 } else { 0.0 }
}

impl Knob {
    pub fn new(p: &Palette, hand: &Hand) -> Knob {
        let mut item = ShaderItem::new("christmas/Knob.frag");
        let bulbs = super::bulbs(p);
        item.set("cCap", super::gold_deep(p))
            .set("cCapLight", mix(super::gold(p), p.text, 0.25))
            .set("cSheen", p.text)
            .set("cGlow", super::glow(p))
            .set("cNight", mix(p.crust, super::pine_deep(p), 0.3))
            .set("cRim", mix(p.crust, p.overlay, 0.4))
            .set("cWire", super::pine(p))
            .set("cBulb0", bulbs[0])
            .set("cBulb1", bulbs[1])
            .set("cBulb2", bulbs[2])
            .set("cBulb3", bulbs[3])
            .set("cBulb4", bulbs[4]);
        let mut knob = Knob {
            stage: KnobStage::new(hand, false),
            palette: *p,
            unit: 0.0,
            warm: Animated::new(on(hand.pressed), 0.22),
            fill: Animated::new(on(hand.checked), 0.2),
            near: Animated::new(on(hand.hovered), 0.3),
            kindle: Animated::new(1.0, 0.42),
            swaying: None,
            frame_rate: 0,
            item,
        };
        knob.follow_size();
        knob.follow_near();
        knob
    }

    fn follow_size(&mut self) {
        let s = self.stage.size();
        if s > 4.0 && (self.unit == 0.0 || s < self.unit) {
            self.unit = s;
        }
    }

    fn follow_near(&mut self) {
        let active = self.near.value > 0.0;
        if active != self.swaying.is_some() {
            self.swaying = active.then(|| EffectClock::new(self.frame_rate, 1.0));
        }
    }

    fn sway(&self) -> f32 {
        let t = self.swaying.map_or(0.0, |c| c.clock as f32);
        self.near.value * (0.17 * (-2.6 * t).exp() * (9.0 * t).sin() + 0.045 * (2.4 * t).sin())
    }
}

impl KnobEffect for Knob {
    fn set(&mut self, hand: &Hand) {
        let was = self.stage.hand;
        self.stage.set(hand);
        self.follow_size();
        if hand.checked != was.checked {
            self.kindle = Animated::new(0.0, 0.42);
            if hand.checked {
                self.kindle.set(1.0);
            }
        }
        self.warm.set(on(hand.pressed));
        self.fill.set(on(hand.checked));
        self.near.set(on(hand.hovered));
        self.follow_near();
    }

    fn advance(&mut self, dt: f64) {
        self.stage.advance(dt);
        for a in [&mut self.warm, &mut self.fill, &mut self.near, &mut self.kindle] {
            a.advance(dt);
        }
        self.follow_near();
        if let Some(c) = &mut self.swaying {
            c.advance(dt);
        }
    }

    fn animating(&self) -> bool {
        self.stage.animating() || self.swaying.is_some() || [&self.warm, &self.fill, &self.near, &self.kindle].iter().any(|a| a.running())
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.frame_rate = fps;
        self.stage.set_frame_rate(fps);
        if let Some(c) = &mut self.swaying {
            c.frame_rate = fps;
        }
    }

    // On a slider, back along the track to its start and round the bauble; on a switch, the
    // whole switch and a little past it for the glow.
    fn bounds(&self) -> Rect {
        let h = self.stage.hand;
        let s = h.size;
        match h.switch_area {
            Some(a) => {
                let m = s * 0.35;
                Rect::new(a.x - m, a.y - m, a.w + 2.0 * m, a.h + 2.0 * m)
            }
            None => {
                let (reach, m) = (h.travel + s / 2.0, s * 0.6);
                Rect::new(s / 2.0 - reach - m, s / 2.0 - s * 1.1, reach + m + s * 1.1, s * 2.2)
            }
        }
    }

    fn render(&mut self, frame: &mut Frame, at: (f32, f32)) {
        let (h, p) = (self.stage.hand, self.palette);
        let s = h.size;
        let b = self.bounds();
        let switch = h.switch_area.is_some();
        let area = h.switch_area.unwrap_or_default();
        let (reach, body) = match h.switch_area {
            Some(a) => (0.0, [a.x - b.x, a.y - b.y, a.w, a.h]),
            None => (h.travel + s / 2.0, [0.0; 4]),
        };
        // A slider's bauble is cranberry glass with a gilt band; a switch's is gilt when on,
        // with a cranberry band, and dull cranberry when off.
        let gilt = if switch { self.fill.value } else { 0.0 };
        let ball = if switch { mix(mix(super::berry(&p), p.crust, 0.3), super::gold(&p), gilt) } else { super::berry(&p) };
        let band = if switch { mix(super::gold_deep(&p), super::berry(&p), gilt) } else { super::gold(&p) };
        let shift = if switch { (area.w - s) / 2.0 } else { 0.0 };
        let turn = (h.travel - shift) / (self.unit * 0.41).max(1.0) + self.sway();
        self.item
            .set_rect(at.0 + b.x, at.1 + b.y, b.w, b.h)
            .set("area", (b.w, b.h))
            .set("center", (s / 2.0 - b.x, s / 2.0 - b.y))
            .set("body", body)
            .set("size", s)
            .set("unit", self.unit.max(1.0))
            .set("back", reach)
            // Rolling, clockwise as it moves right; a switch's is upright halfway along.
            .set("turn", turn)
            .set("warm", self.warm.value)
            .set("lit", if switch { self.fill.value } else { 1.0 })
            .set("kindle", if switch { self.kindle.value } else { 1.0 })
            .set("cBall", ball)
            .set("cBallLight", mix(ball, p.text, 0.3))
            .set("cBallShade", mix(ball, p.crust, 0.3))
            .set("cBallDeep", mix(ball, p.crust, 0.58))
            .set("cBand", band)
            .set("cBandShade", mix(band, p.crust, 0.35));
        frame.draw(&mut [&mut self.item]);
    }
}
