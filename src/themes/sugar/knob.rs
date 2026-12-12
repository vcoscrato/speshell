//! sugar/Knob.qml on common/KnobStage.qml. On a slider, frosting piped along the track back
//! to its start, ending at the knob in a kiss. As the pointer nears, a piping bag comes down
//! onto the kiss, and going back, a spatula scrapes the frosting off. A switch is an éclair
//! with a disc of chocolate for its thumb, glazed in fondant behind the disc: the whole
//! length when on, bare when off.
use crate::themes::fx::Frame;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::knob::{Hand, KnobEffect, KnobStage, Smoothed, Spring, out_back};
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::Animated;

pub struct Knob {
    stage: KnobStage,
    // The pointer along the track, so it stays put as the knob moves under the wheel.
    pointer_x: f32,
    // How near the pointer is: a tool comes down as it nears, and stays while held or while
    // the wheel moves the knob out from under a still pointer.
    near: Smoothed,
    // The wheel moved the knob under a hovering pointer, for `settle` s more.
    moving: bool,
    settle: f64,
    // Whether the knob last went back, which brings the spatula instead of the bag.
    back: bool,
    scrape: Animated,
    squeeze: Animated,
    // Lags the knob, so the gap between them is how fast it moves.
    trail: Spring,
    fill: Animated,
    // The furthest the knob has gone in its current direction: the tools swap only once it
    // has come well back from there, so a hand trembling on the knob never swaps them.
    turn: f32,
    // The éclair's disc, raised off it while hovered and pressed into it while held.
    lift: Animated,
    slider: ShaderItem,
    switch: ShaderItem,
}

fn lift_of(hand: &Hand) -> f32 {
    if hand.pressed {
        0.0
    } else if hand.hovered {
        1.0
    } else {
        0.5
    }
}

impl Knob {
    pub fn new(p: &Palette, hand: &Hand) -> Knob {
        let mut slider = ShaderItem::new("sugar/Knob.frag");
        slider
            .set("cFrost", super::frosting(p))
            .set("cFrostLight", super::frosting_light(p))
            .set("cFrostShade", super::frosting_shade(p))
            .set("cFilm", super::sparkle(p))
            .set("cMetal", super::metal(p))
            .set("cMetalShade", super::metal_shade(p))
            .set("cMeringue", super::cream(p))
            .set("cHandle", super::wood(p));
        let mut switch = ShaderItem::new("sugar/Knob.switch.frag");
        switch
            .set("cChoux", super::choux(p))
            .set("cChouxDeep", super::choux_deep(p))
            .set("cChouxLight", super::sponge(p))
            .set("cGlaze", super::frosting(p))
            .set("cGlazeLight", super::frosting_light(p))
            .set("cGlazeShade", super::frosting_shade(p))
            .set("cSheen", super::sparkle(p))
            .set("cChocolate", super::chocolate(p))
            .set("cGold", super::gold(p))
            .set("cGoldShade", super::gold_shade(p));
        let mut knob = Knob {
            stage: KnobStage::new(hand, false),
            pointer_x: hand.pointer.0 - hand.size / 2.0 + hand.travel,
            near: Smoothed::new(0.0, 5.0),
            moving: false,
            settle: 0.0,
            back: false,
            scrape: Animated::new(0.0, 0.14),
            squeeze: Animated::new(if hand.pressed { 1.0 } else { 0.0 }, 0.2),
            trail: Spring::new(hand.travel, 5.0, 0.7),
            fill: Animated::new(if hand.checked { 1.0 } else { 0.0 }, 0.18),
            turn: hand.travel,
            lift: Animated::new(lift_of(hand), 0.14),
            slider,
            switch,
        };
        let near = knob.near_target();
        knob.near.snap(near);
        knob
    }

    fn near_target(&self) -> f32 {
        let h = self.stage.hand;
        if h.pressed || h.hovered && self.moving {
            1.0
        } else if !h.hovered {
            0.0
        } else {
            1.0 - (((self.pointer_x - h.travel).abs() - h.size) / (h.size * 5.0)).clamp(0.0, 1.0)
        }
    }

    // Lets go of the spatula once nothing is near.
    fn follow_near(&mut self) {
        if self.near.value == 0.0 {
            self.back = false;
        }
        self.scrape.set(if self.back { 1.0 } else { 0.0 });
    }
}

impl KnobEffect for Knob {
    fn set(&mut self, hand: &Hand) {
        let was = self.stage.hand;
        self.stage.set(hand);
        if hand.travel != was.travel {
            let (t, s) = (hand.travel, hand.size);
            if if self.back { t < self.turn } else { t > self.turn } {
                self.turn = t;
            } else if (t - self.turn).abs() > (s * 0.7).max(12.0) {
                self.back = !self.back;
                self.turn = t;
            }
            if hand.hovered {
                self.moving = true;
                self.settle = 0.7;
            }
        }
        if hand.pointer != was.pointer {
            self.pointer_x = hand.pointer.0 - hand.size / 2.0 + hand.travel;
        }
        self.near.set(self.near_target());
        self.scrape.set(if self.back { 1.0 } else { 0.0 });
        self.squeeze.set(if hand.pressed { 1.0 } else { 0.0 });
        self.trail.set(hand.travel);
        self.fill.set(if hand.checked { 1.0 } else { 0.0 });
        self.lift.set(lift_of(hand));
    }

    fn advance(&mut self, dt: f64) {
        self.stage.advance(dt);
        if self.moving {
            self.settle -= dt;
            if self.settle <= 0.0 {
                self.moving = false;
                self.near.set(self.near_target());
            }
        }
        self.near.advance(dt);
        self.follow_near();
        for a in [&mut self.scrape, &mut self.squeeze, &mut self.fill, &mut self.lift] {
            a.advance(dt);
        }
        self.trail.advance(dt);
    }

    fn animating(&self) -> bool {
        self.stage.animating()
            || self.moving
            || self.near.running()
            || self.trail.running()
            || [&self.scrape, &self.squeeze, &self.fill, &self.lift].iter().any(|a| a.running())
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.stage.set_frame_rate(fps);
    }

    // A slider's reaches back along the track to its start for the piped frosting, and up
    // over the knob for the bag and the spatula; a switch's covers its body and a little past.
    fn bounds(&self) -> Rect {
        let h = self.stage.hand;
        let s = h.size;
        match h.switch_area {
            Some(a) => Rect::new(a.x - 3.0, a.y - 3.0, a.w + 6.0, a.h + 6.0),
            None => {
                let (reach, margin) = (h.travel + s / 2.0, s * 0.3);
                Rect::new(s / 2.0 - reach - margin, s / 2.0 - s * 3.2, reach + margin + s * 2.9, s * 4.0)
            }
        }
    }

    fn render(&mut self, frame: &mut Frame, at: (f32, f32)) {
        let h = self.stage.hand;
        let s = h.size;
        let b = self.bounds();
        let item = match h.switch_area {
            Some(a) => self
                .switch
                .set("body", (a.w, a.h))
                .set("origin", (3.0, 3.0))
                .set("thumb", (s / 2.0 - a.x, s / 2.0 - a.y))
                .set("radius", s / 2.0)
                .set("lift", self.lift.value),
            None => {
                let (reach, margin) = (h.travel + s / 2.0, s * 0.3);
                self.slider
                    .set("center", (reach + margin, s * 3.2))
                    .set("size", s)
                    .set("back", reach)
                    .set("lag", ((h.travel - self.trail.value) / 20.0).clamp(-1.0, 1.0))
                    .set("squeeze", self.squeeze.eased(out_back))
                    .set("fill", self.fill.value)
                    .set("near", self.near.value)
                    .set("scrape", self.scrape.value)
            }
        };
        item.set_rect(at.0 + b.x, at.1 + b.y, b.w, b.h).set("area", (b.w, b.h));
        frame.draw(&mut [item]);
    }
}
