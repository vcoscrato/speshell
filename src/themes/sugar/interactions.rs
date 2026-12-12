//! sugar/Interactions.qml, kept small and light, since the knob's bag and spatula do the
//! work on a slider: a glint now and then on frosting freshly piped, and one where it is let
//! go. A pick sifts a little powdered sugar down over where it was clicked; a switch turned
//! on glints on its fresh fondant.
use super::bits::{self, SIFT, SPARKLE};
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::Rect;
use crate::themes::fx::palette::Palette;
use crate::themes::fx::particles::{Particles, Spawn};
use crate::themes::fx::{Effect, Frame, InteractionEffect, js_round};

fn rnd(a: f64, b: f64) -> f64 {
    Particles::rnd(a, b)
}

pub struct Interactions {
    bits: Particles,
    // Travel piped since the last glint, px.
    piped: f64,
}

impl Interactions {
    pub fn new(p: &Palette, clock: EffectClock) -> Interactions {
        Interactions { bits: bits::bits(p, clock), piped: 0.0 }
    }
}

impl InteractionEffect for Interactions {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        if dx < 0.0 {
            return;
        }
        self.piped += dx as f64;
        if self.piped >= 70.0 {
            self.piped = 0.0;
            let (x, y, size) = (at.0 as f64 - rnd(10.0, 30.0), at.1 as f64 - rnd(2.0, 5.0), js_round(rnd(7.0, 10.0)));
            self.bits.emit(SPARKLE, Spawn { x, y, life: 0.35, size, ..Spawn::default() });
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        let (x, y) = (at.0 as f64 + rnd(-3.0, 3.0), at.1 as f64 - rnd(9.0, 12.0));
        self.bits.emit(SPARKLE, Spawn { x, y, life: 0.4, size: 10.0, ..Spawn::default() });
    }

    fn pick(&mut self, _area: Rect, at: (f32, f32)) {
        self.bits.emit(SIFT, Spawn { x: at.0 as f64, y: at.1 as f64 + 4.0, life: 0.95, size: 48.0, ..Spawn::default() });
    }

    // A switch turned on glints along its fresh fondant.
    fn toggle(&mut self, area: Rect, on: bool) {
        if !on {
            return;
        }
        let cy = (area.y + area.h * 0.35) as f64;
        for i in 0..2 {
            let f = i as f64;
            let x = area.x as f64 + area.w as f64 * (0.22 + f * 0.25);
            self.bits.emit(SPARKLE, Spawn { x, y: cy + f * 2.0, life: 0.4, size: 8.0 + f, delay: 0.12 + f * 0.1, ..Spawn::default() });
        }
    }
}

impl Effect for Interactions {
    fn advance(&mut self, dt: f64) {
        self.bits.advance(dt);
    }

    fn render(&mut self, frame: &mut Frame) {
        self.bits.render(frame);
    }

    fn animating(&self) -> bool {
        self.bits.live() > 0
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.bits.set_frame_rate(fps);
    }
}
