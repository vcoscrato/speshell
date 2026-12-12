//! relampago/Interactions.qml, drawn like cartoons: a knob dragged along a slider throws
//! fat sparks off behind it with zigzag arcs crackling into it; let go, it pops in a little
//! starburst. A pick calls a bolt down onto it, with a glint. A switch turned on is struck
//! too; turned off, it puffs smoke.
use std::f64::consts::PI;

use super::bits::{self, ARC, GLINT, SMOKE, SPARK, STAR, STRIKE};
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
    // Travel not yet paid out in sparks and arcs, px.
    spark_owed: f64,
    arc_owed: f64,
}

impl Interactions {
    pub fn new(p: &Palette, clock: EffectClock) -> Interactions {
        Interactions { bits: bits::bits(p, clock), spark_owed: 0.0, arc_owed: 0.0 }
    }

    // `count` fat sparks flying off `p` (its place, size, gravity, and delay), living up to
    // `longest` s.
    fn sparks(&mut self, p: Spawn, count: u32, longest: f64, velocity: impl Fn() -> (f64, f64)) {
        for _ in 0..count {
            let (vx, vy) = velocity();
            let life = rnd(0.28, longest);
            self.bits.emit(SPARK, Spawn { vx, vy, life, orient: true, ..p });
        }
    }
}

impl InteractionEffect for Interactions {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        let fwd = if dx > 0.0 { 1.0 } else { -1.0 };
        let d = dx.abs() as f64;
        self.spark_owed = (self.spark_owed + d).min(40.0);
        while self.spark_owed >= 11.0 {
            self.spark_owed -= 11.0;
            let (sx, sy, vx, vy) = (x - fwd * rnd(4.0, 9.0), y + rnd(-2.0, 5.0), -fwd * rnd(90.0, 240.0), -rnd(80.0, 220.0));
            let (life, size) = (rnd(0.28, 0.45), js_round(rnd(18.0, 26.0)));
            self.bits.emit(SPARK, Spawn { x: sx, y: sy, vx, vy, gravity: Some(800.0), life, size, orient: true, ..Spawn::default() });
        }
        // Arcs reaching into the knob from the track behind it.
        self.arc_owed += d;
        if self.arc_owed >= 18.0 {
            self.arc_owed = 0.0;
            let size = js_round(rnd(26.0, 40.0));
            let (ay, vy, life) = (y + rnd(-2.0, 2.0), rnd(-4.0, 4.0), rnd(0.22, 0.32));
            let p = Spawn { x: x - fwd * size * 0.45, y: ay, vx: fwd * 30.0, vy, drag: 3.0, life, size, orient: true, ..Spawn::default() };
            self.bits.emit(ARC, p);
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        let angle = rnd(0.0, 360.0);
        self.bits.emit(STAR, Spawn { x, y, life: 0.38, size: 46.0, angle, ..Spawn::default() });
        self.sparks(Spawn { x, y, gravity: Some(700.0), size: 20.0, delay: 0.03, ..Spawn::default() }, 3, 0.42, || (rnd(-170.0, 170.0), -rnd(80.0, 200.0)));
        let (gx, gy) = (x + rnd(8.0, 14.0), y - rnd(8.0, 14.0));
        self.bits.emit(GLINT, Spawn { x: gx, y: gy, life: 0.35, size: 16.0, delay: 0.08, ..Spawn::default() });
    }

    fn pick(&mut self, area: Rect, at: (f32, f32)) {
        let (cx, cy) = (at.0 as f64, at.1 as f64);
        let size = (area.w.max(area.h) as f64 * 3.0).clamp(70.0, 100.0);
        let angle = rnd(-20.0, 20.0);
        self.bits.emit(STRIKE, Spawn { x: cx, y: cy, life: 0.45, size: js_round(size), angle, ..Spawn::default() });
        // Sparks fly up and out of the line picked, not along it.
        self.sparks(Spawn { x: cx, y: cy, gravity: Some(500.0), size: 20.0, delay: 0.05, ..Spawn::default() }, 4, 0.42, || {
            let a = -PI / 2.0 + rnd(-1.0, 1.0);
            (a.cos() * rnd(90.0, 190.0), a.sin() * rnd(120.0, 220.0))
        });
        let (gx, gy) = ((area.x + area.w) as f64 - 2.0, area.y as f64 + 2.0);
        self.bits.emit(GLINT, Spawn { x: gx, y: gy, life: 0.4, size: 18.0, delay: 0.12, ..Spawn::default() });
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        let x = if on { area.x + area.w - area.h / 2.0 } else { area.x + area.h / 2.0 } as f64;
        let cy = (area.y + area.h / 2.0) as f64;
        if on {
            let angle = rnd(-15.0, 15.0);
            self.bits.emit(STRIKE, Spawn { x, y: cy, life: 0.45, size: 80.0, angle, ..Spawn::default() });
            self.sparks(Spawn { x, y: cy, gravity: Some(700.0), size: 18.0, delay: 0.05, ..Spawn::default() }, 3, 0.4, || {
                (rnd(-150.0, 150.0), -rnd(80.0, 180.0))
            });
        } else {
            let (vx, vy) = (rnd(-15.0, 15.0), -rnd(25.0, 45.0));
            self.bits.emit(SMOKE, Spawn { x, y: cy - 4.0, vx, vy, drag: 2.0, life: 0.7, size: 30.0, ..Spawn::default() });
            let (sx, vx, vy) = (x + rnd(-6.0, 6.0), rnd(-25.0, 25.0), -rnd(15.0, 30.0));
            self.bits.emit(SMOKE, Spawn { x: sx, y: cy - 2.0, vx, vy, drag: 2.0, life: 0.55, size: 20.0, delay: 0.08, ..Spawn::default() });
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
