//! earth/Interactions.qml: a knob dragged along a slider kicks up chips of rock and dust
//! behind it, which arc, bounce on the track, and tumble away; let go, it settles in dust.
//! A pick knocks plain stones loose from it: a couple of pebbles thrown high, chips flung
//! wider, and a spray of grit, all bouncing where they land, over a burst of dust. A
//! switch turned on throws stones off its thumb; turned off, it settles in dust.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::Rect;
use crate::themes::fx::palette::{Palette, mix};
use crate::themes::fx::particles::{Particles, Spawn};
use crate::themes::fx::{Effect, Frame, InteractionEffect, js_round, random};

const CHIP: f64 = 0.0;
const DUST: f64 = 1.0;
const GRIT: f64 = 2.0;

fn rnd(a: f64, b: f64) -> f64 {
    Particles::rnd(a, b)
}

pub struct Interactions {
    bits: Particles,
    // Travel not yet paid out in chips and dust, px.
    chip_owed: f64,
    dust_owed: f64,
}

impl Interactions {
    pub fn new(p: &Palette, clock: EffectClock) -> Interactions {
        let props =
            vec![("cStone", mix(p.overlay, p.subtext, 0.4).into()), ("cLight", p.subtext_bright.into()), ("cShade", p.crust.into()), ("cDust", p.peach.into())];
        let mut bits = Particles::new("earth/Interactions.frag", props, clock);
        bits.gravity = 900.0;
        Interactions { bits, chip_owed: 0.0, dust_owed: 0.0 }
    }

    fn chip(&mut self, x: f64, y: f64, vx: f64, vy: f64, floor: f64) {
        let (life, size, angle, spin) = (rnd(0.55, 0.85), js_round(rnd(8.0, 12.0)), rnd(0.0, 360.0), rnd(-600.0, 600.0));
        self.bits.emit(CHIP, Spawn { x, y, vx, vy, floor: Some(floor), life, size, angle, spin, z: 1.0, ..Spawn::default() });
    }

    // A big stone, thrown high and slow-turning, that lands with a bounce.
    fn pebble(&mut self, x: f64, y: f64, vx: f64, vy: f64, floor: f64) {
        let (life, size, angle, spin) = (rnd(0.8, 0.95), js_round(rnd(13.0, 16.0)), rnd(0.0, 360.0), rnd(-320.0, 320.0));
        let p = Spawn { x, y, vx, vy, floor: Some(floor), bounce: Some(0.45), life, size, angle, spin, z: 2.0, ..Spawn::default() };
        self.bits.emit(CHIP, p);
    }

    fn grit(&mut self, x: f64, y: f64, vx: f64, vy: f64, floor: f64) {
        let (life, size) = (rnd(0.4, 0.65), js_round(rnd(5.0, 7.0)));
        self.bits.emit(GRIT, Spawn { x, y, vx, vy, floor: Some(floor), drag: 0.8, life, size, z: 1.0, ..Spawn::default() });
    }

    fn puff(&mut self, x: f64, y: f64, vx: f64, size: f64) {
        let (vy, life) = (-rnd(10.0, 30.0), rnd(0.4, 0.6));
        self.bits.emit(DUST, Spawn { x, y, vx, vy, drag: 5.0, gravity: Some(-20.0), life, size, ..Spawn::default() });
    }
}

impl InteractionEffect for Interactions {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        let (x, y, dx) = (at.0 as f64, at.1 as f64, dx as f64);
        let back = if dx > 0.0 { -1.0 } else { 1.0 };
        self.chip_owed = (self.chip_owed + dx.abs()).min(40.0);
        while self.chip_owed >= 9.0 {
            self.chip_owed -= 9.0;
            let (cx, cy, vx, vy) = (x + back * rnd(2.0, 7.0), y + rnd(0.0, 3.0), back * rnd(50.0, 170.0), -rnd(140.0, 300.0));
            self.chip(cx, cy, vx, vy, y + 9.0);
        }
        self.dust_owed += dx.abs();
        if self.dust_owed >= 24.0 {
            self.dust_owed = 0.0;
            let vx = back * rnd(20.0, 50.0);
            self.puff(x + back * 6.0, y + 5.0, vx, 18.0);
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        self.puff(x - 7.0, y + 5.0, -35.0, 16.0);
        self.puff(x + 7.0, y + 5.0, 35.0, 16.0);
        let (vx, vy) = (rnd(-50.0, 50.0), -rnd(90.0, 140.0));
        self.chip(x, y, vx, vy, y + 9.0);
        let (vx, vy) = (-rnd(30.0, 80.0), -rnd(80.0, 140.0));
        self.grit(x - 3.0, y, vx, vy, y + 9.0);
        let (vx, vy) = (rnd(30.0, 80.0), -rnd(80.0, 140.0));
        self.grit(x + 3.0, y, vx, vy, y + 9.0);
    }

    fn pick(&mut self, area: Rect, at: (f32, f32)) {
        let (cx, cy) = (at.0 as f64, at.1 as f64);
        let floor = (area.y + area.h) as f64 + 6.0;
        let side = if random() < 0.5 { -1.0 } else { 1.0 };
        self.puff(cx, cy, 0.0, 26.0);
        let (vx, vy) = (side * rnd(30.0, 90.0), -rnd(300.0, 360.0));
        self.pebble(cx + side * 3.0, cy, vx, vy, floor);
        let (vx, vy) = (-side * rnd(60.0, 130.0), -rnd(220.0, 280.0));
        self.pebble(cx - side * 3.0, cy, vx, vy, floor);
        for i in 0..5 {
            let s = if i % 2 == 1 { side } else { -side };
            let (x, vx, vy) = (cx + rnd(-6.0, 6.0), s * rnd(70.0, 200.0), -rnd(160.0, 320.0));
            self.chip(x, cy, vx, vy, floor);
        }
        for _ in 0..8 {
            let (x, vx, vy) = (cx + rnd(-5.0, 5.0), rnd(-240.0, 240.0), -rnd(120.0, 380.0));
            self.grit(x, cy, vx, vy, floor);
        }
        self.puff(cx - 14.0, floor - 6.0, -35.0, 18.0);
        self.puff(cx + 14.0, floor - 6.0, 35.0, 18.0);
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        let x = if on { area.x + area.w - area.h / 2.0 } else { area.x + area.h / 2.0 } as f64;
        let (cy, floor) = ((area.y + area.h / 2.0) as f64, (area.y + area.h) as f64 + 6.0);
        if on {
            let (vx, vy) = (rnd(20.0, 90.0), -rnd(260.0, 320.0));
            self.pebble(x, cy, vx, vy, floor);
            for _ in 0..3 {
                let (vx, vy) = (rnd(-40.0, 160.0), -rnd(180.0, 300.0));
                self.chip(x, cy, vx, vy, floor);
            }
            for _ in 0..5 {
                let (vx, vy) = (rnd(-80.0, 200.0), -rnd(120.0, 320.0));
                self.grit(x, cy, vx, vy, floor);
            }
        } else {
            self.puff(x - 5.0, floor - 6.0, -30.0, 18.0);
            self.puff(x + 5.0, floor - 6.0, 30.0, 18.0);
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
