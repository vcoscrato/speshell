//! fire/Interactions.qml: a knob dragged along a slider sets the track alight behind it, a
//! burning streak with flames standing on it that die down as it cools, throwing the odd
//! spark; let go, it spits a few more. A pick lights it under the pointer without hiding
//! it: a brief flash and a low flame you see through, embers rising off it clear of the
//! text, and a wisp of smoke. A switch turned on catches in full; turned off, it smokes.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::Rect;
use crate::themes::fx::palette::Palette;
use crate::themes::fx::particles::{Particles, Spawn};
use crate::themes::fx::{Effect, Frame, InteractionEffect, js_round, random};

const TONGUE: f64 = 0.0;
const SPARK: f64 = 1.0;
const SMOKE: f64 = 2.0;
const STREAK: f64 = 3.0;
const EMBER: f64 = 4.0;
const FLASH: f64 = 5.0;

pub struct Interactions {
    bits: Particles,
    // Travel not yet paid out in streaks and flames, px.
    streak_owed: f64,
    flame_owed: f64,
}

fn rnd(a: f64, b: f64) -> f64 {
    Particles::rnd(a, b)
}

impl Interactions {
    pub fn new(p: &Palette, clock: EffectClock) -> Interactions {
        let props = vec![
            ("alpha", 1.0.into()),
            ("cCore", super::core(p).into()),
            ("cMid", super::mid(p).into()),
            ("cOuter", super::outer(p).into()),
            ("cEdge", super::edge(p).into()),
            ("cSmoke", p.overlay.into()),
            ("cGlint", p.text.into()),
        ];
        let mut bits = Particles::new("fire/Interactions.frag", props, clock);
        bits.capacity = 128;
        Interactions { bits, streak_owed: 0.0, flame_owed: 0.0 }
    }

    /// Starts a particle of `kind`, `alpha` solid.
    fn put(&mut self, kind: f64, p: Spawn, alpha: f32) {
        self.bits.emit(kind, Spawn { props: [Some(("alpha", alpha.into())), None], ..p });
    }

    fn tongue(&mut self, x: f64, y: f64, vx: f64, size: f64) {
        let (vy, gravity, life) = (-rnd(10.0, 70.0), -rnd(90.0, 220.0), rnd(0.3, 0.6));
        self.put(TONGUE, Spawn { x, y, vx, vy, gravity: Some(gravity), drag: 2.0, life, size, z: 1.0, ..Spawn::default() }, 1.0);
    }

    fn spark(&mut self, x: f64, y: f64, vx: f64, vy: f64) {
        let life = rnd(0.35, 0.6);
        self.put(SPARK, Spawn { x, y, vx, vy, gravity: Some(380.0), life, size: 12.0, orient: true, z: 2.0, ..Spawn::default() }, 1.0);
    }

    // A flame standing where it was lit, its base on the track.
    fn trail_flame(&mut self, x: f64, y: f64, size: f64) {
        let life = rnd(0.4, 0.7);
        self.put(TONGUE, Spawn { x, y: y - size * 0.28, life, size, z: 1.0, ..Spawn::default() }, 1.0);
    }

    fn streak(&mut self, x: f64, y: f64) {
        let life = rnd(0.55, 0.7);
        self.put(STREAK, Spawn { x, y, life, size: 18.0, ..Spawn::default() }, 1.0);
    }

    fn smoke(&mut self, x: f64, y: f64, vx: f64, alpha: f32) {
        let (vy, life) = (-rnd(30.0, 50.0), rnd(0.6, 0.8));
        self.put(SMOKE, Spawn { x, y, vx, vy, drag: 2.0, life, size: 20.0, ..Spawn::default() }, alpha);
    }

    fn ember(&mut self, x: f64, y: f64, delay: f64) {
        let (vx, vy, gravity, life, size) = (rnd(-25.0, 25.0), -rnd(40.0, 90.0), -rnd(40.0, 90.0), rnd(0.6, 1.0), js_round(rnd(9.0, 13.0)));
        self.put(EMBER, Spawn { x, y, vx, vy, gravity: Some(gravity), drag: 1.2, life, delay, size, z: 2.0, ..Spawn::default() }, 1.0);
    }

    fn flash(&mut self, x: f64, y: f64, size: f64, life: f64, alpha: f32) {
        self.put(FLASH, Spawn { x, y, life, size, z: 2.0, ..Spawn::default() }, alpha);
    }

    // A flash where it lit, flames standing on (x, y) at `scale`, embers floating up.
    fn ignite(&mut self, x: f64, y: f64, scale: f64, embers: u32) {
        self.flash(x, y, js_round(26.0 * scale), 0.2, 1.0);
        for (i, (size, offset)) in [(28.0, 0.0), (21.0, -7.0), (18.0, 7.0)].into_iter().enumerate() {
            let size = js_round(size * scale);
            let fx = x + (offset + rnd(-2.0, 2.0)) * scale;
            let (vy, life) = (-rnd(5.0, 15.0), rnd(0.45, 0.65));
            self.put(TONGUE, Spawn { x: fx, y: y - size * 0.28, vy, life, delay: 0.03 + i as f64 * 0.04, size, z: 1.0, ..Spawn::default() }, 1.0);
        }
        for j in 0..embers {
            let (ex, ey) = (x + rnd(-8.0, 8.0) * scale, y - rnd(2.0, 10.0) * scale);
            self.ember(ex, ey, 0.08 + j as f64 * 0.06);
        }
    }
}

impl InteractionEffect for Interactions {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        let (x, y, dx) = (at.0 as f64, at.1 as f64, dx as f64);
        let back = if dx > 0.0 { -1.0 } else { 1.0 };
        self.streak_owed = (self.streak_owed + dx.abs()).min(48.0);
        while self.streak_owed >= 8.0 {
            self.streak_owed -= 8.0;
            self.streak(x + back * (self.streak_owed + 4.0), y);
        }
        self.flame_owed = (self.flame_owed + dx.abs()).min(48.0);
        while self.flame_owed >= 9.0 {
            self.flame_owed -= 9.0;
            let fx = x + back * (self.flame_owed + rnd(4.0, 9.0));
            let size = js_round(rnd(13.0, 24.0));
            self.trail_flame(fx, y, size);
            if random() < 0.2 {
                let (vx, vy) = (back * rnd(30.0, 110.0) + rnd(-30.0, 30.0), -rnd(140.0, 280.0));
                self.spark(x + back * 6.0, y - 4.0, vx, vy);
            }
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        for _ in 0..5 {
            let (vx, vy) = (rnd(-110.0, 110.0), -rnd(170.0, 320.0));
            self.spark(x, y - 3.0, vx, vy);
        }
        self.tongue(x, y - 3.0, 0.0, 22.0);
    }

    fn pick(&mut self, _area: Rect, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        self.flash(x, y, 16.0, 0.14, 0.45);
        let size = js_round(rnd(17.0, 21.0));
        let (fx, vy, life) = (x + rnd(-1.5, 1.5), -rnd(5.0, 15.0), rnd(0.3, 0.4));
        self.put(TONGUE, Spawn { x: fx, y: y - size * 0.28, vy, life, delay: 0.02, size, z: 1.0, ..Spawn::default() }, 0.5);
        // Embers rising quickly off it, out of the line of text.
        for j in 0..5 {
            let (ex, ey, vx, vy) = (x + rnd(-5.0, 5.0), y - rnd(2.0, 6.0), rnd(-55.0, 55.0), -rnd(110.0, 170.0));
            let (gravity, life, size) = (-rnd(20.0, 60.0), rnd(0.6, 0.9), js_round(rnd(8.0, 11.0)));
            let delay = 0.04 + j as f64 * 0.05;
            self.put(EMBER, Spawn { x: ex, y: ey, vx, vy, gravity: Some(gravity), drag: 1.4, life, delay, size, z: 2.0, ..Spawn::default() }, 1.0);
        }
        let vx = rnd(-8.0, 8.0);
        self.smoke(x, y - 22.0, vx, 0.7);
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        let x = if on { area.x + area.w - area.h / 2.0 } else { area.x + area.h / 2.0 } as f64;
        let cy = (area.y + area.h / 2.0) as f64;
        if on {
            self.ignite(x, cy, 0.7, 3);
        } else {
            self.smoke(x - 4.0, cy - 6.0, -15.0, 1.0);
            self.smoke(x + 4.0, cy - 10.0, 15.0, 1.0);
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
