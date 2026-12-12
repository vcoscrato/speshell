//! christmas/Interactions.qml: a dragged bauble now and then glints or shakes off a little
//! snow, and glints where it is let go. A pick grows a snowflake at the pointer, which
//! glints and breaks into tiny flakes that drift down. A switch turned on blooms warm round
//! its bulbs; turned off, a few flakes puff off it.
use std::f64::consts::PI;

use super::bits::{self, BLOOM, FLAKE, GLINT, MOTE};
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
    // Travel since the last glint or snow, and how far the next one waits.
    moved: f64,
    due: f64,
    snow_next: bool,
}

impl Interactions {
    pub fn new(p: &Palette, clock: EffectClock) -> Interactions {
        Interactions { bits: bits::bits(p, clock), moved: 0.0, due: 70.0, snow_next: false }
    }

    // A tiny flake at (x, y), drifting off with velocity (vx, vy).
    fn mote(&mut self, x: f64, y: f64, vx: f64, vy: f64, delay: f64, life: f64) {
        let (size, angle, spin) = (js_round(rnd(6.0, 9.0)), rnd(0.0, 60.0), rnd(-120.0, 120.0));
        let p = Spawn { x, y, vx, vy, gravity: Some(70.0), drag: 2.2, life, delay, size, angle, spin, ..Spawn::default() };
        self.bits.emit(MOTE, p);
    }
}

impl InteractionEffect for Interactions {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        self.moved += dx.abs() as f64;
        if self.moved < self.due {
            return;
        }
        self.moved = 0.0;
        self.due = rnd(55.0, 100.0);
        let (x, y) = (at.0 as f64, at.1 as f64);
        let away = if dx > 0.0 { -1.0 } else { 1.0 };
        if self.snow_next {
            for i in 0..2 {
                let (mx, my, vx, vy) = (x + away * rnd(3.0, 7.0), y - rnd(4.0, 8.0), away * rnd(15.0, 45.0), -rnd(25.0, 50.0));
                self.mote(mx, my, vx, vy, i as f64 * 0.06, 0.55);
            }
        } else {
            let (gx, gy, size) = (x - rnd(2.0, 4.0), y - rnd(3.0, 5.0), js_round(rnd(8.0, 11.0)));
            self.bits.emit(GLINT, Spawn { x: gx, y: gy, life: 0.35, size, ..Spawn::default() });
        }
        self.snow_next = !self.snow_next;
    }

    fn release(&mut self, at: (f32, f32)) {
        self.bits.emit(GLINT, Spawn { x: at.0 as f64 - 3.0, y: at.1 as f64 - 4.0, life: 0.4, size: 11.0, ..Spawn::default() });
    }

    // The flake is turned at random; the tiny flakes it breaks into leave from its arms,
    // every other one from a random first.
    fn pick(&mut self, _area: Rect, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        let turn = rnd(0.0, PI / 3.0);
        self.bits.emit(FLAKE, Spawn { x, y, life: 0.8, size: 56.0, props: [Some(("turn", (turn as f32).into())), None], ..Spawn::default() });
        let first = rnd(0.0, 6.0).floor();
        let n = 3 + rnd(0.0, 2.0).floor() as u32;
        for i in 0..n {
            let a = turn + (first + i as f64 * if n == 3 { 2.0 } else { 1.5 }) * PI / 3.0;
            let r = rnd(8.0, 14.0);
            let (vx, vy) = (a.cos() * rnd(8.0, 20.0), a.sin() * 8.0 + rnd(0.0, 10.0));
            let (delay, life) = (0.4 + rnd(0.0, 0.06), rnd(0.42, 0.55));
            self.mote(x + a.cos() * r, y + a.sin() * r, vx, vy, delay, life);
        }
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        let (ax, ay, aw, ah) = (area.x as f64, area.y as f64, area.w as f64, area.h as f64);
        if on {
            let p = Spawn { x: ax + aw * 0.36, y: ay + ah * 0.5, life: 0.5, delay: 0.08, size: js_round(aw * 0.95), ..Spawn::default() };
            self.bits.emit(BLOOM, p);
            return;
        }
        for i in 0..3 {
            let (x, y, vx, vy) = (ax + aw * rnd(0.5, 0.85), ay + ah * rnd(0.2, 0.4), rnd(-15.0, 15.0), -rnd(30.0, 50.0));
            self.mote(x, y, vx, vy, i as f64 * 0.05, 0.6);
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
