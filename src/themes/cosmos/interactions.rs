//! cosmos/Interactions.qml: a knob dragged along a slider leaves star dust that twinkles
//! out, now and then a glint; let go, a star flares where it stops. A pick draws a
//! constellation out from the pointer, star by star, off the control so it never lies over
//! its label. A switch turned on flares and strings a few stars off it; turned off, a
//! little dust drifts off it.
use std::f64::consts::PI;

use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::Rect;
use crate::themes::fx::palette::Palette;
use crate::themes::fx::particles::{Particles, Spawn};
use crate::themes::fx::{Effect, Frame, InteractionEffect, js_round, random};

pub struct Interactions {
    bits: Particles,
    // Travel not yet paid out in dust and glints, px.
    dust_owed: f64,
    glint_owed: f64,
    glint_every: f64,
}

impl Interactions {
    pub fn new(p: &Palette, clock: EffectClock) -> Interactions {
        let props = vec![
            ("cStar", p.text.into()),
            ("cHot", super::hot(p).into()),
            ("cGlow", p.accent.into()),
            ("cHaze", p.pink.into()),
            ("room", 10000.0.into()),
            ("keepOff", [0.0f32; 4].into()),
        ];
        Interactions { bits: Particles::new("cosmos/Interactions.frag", props, clock), dust_owed: 0.0, glint_owed: 0.0, glint_every: 60.0 }
    }

    fn mote(&mut self, x: f64, y: f64, vx: f64, vy: f64) {
        let life = Particles::rnd(0.5, 0.9);
        let size = js_round(Particles::rnd(4.0, 7.0));
        self.bits.emit(0.0, Spawn { x, y, vx, vy, drag: 2.0, life, size, z: 1.0, ..Spawn::default() });
    }

    fn glint(&mut self, x: f64, y: f64, size: f64) {
        self.bits.emit(1.0, Spawn { x, y, life: 0.4, size, z: 2.0, ..Spawn::default() });
    }

    // Stars strung out from (x, y) one by one; `room` px above it to lean into, and `area`
    // (if any) the control to keep off.
    fn constellation(&mut self, x: f64, y: f64, size: f64, life: f64, room: f64, area: Option<Rect>) {
        let keep_off = area.map_or([0.0; 4], |a| [a.x - x as f32, a.y - y as f32, a.w, a.h]);
        let props = [Some(("room", (room as f32).into())), Some(("keepOff", keep_off.into()))];
        self.bits.emit(2.0, Spawn { x, y, life, size, z: 1.0, props, ..Spawn::default() });
    }

    fn burst(&mut self, x: f64, y: f64, count: u32, speed: f64) {
        for i in 0..count {
            let a = (i as f64 + random() * 0.8) / count as f64 * 2.0 * PI;
            let v = Particles::rnd(0.5, 1.0) * speed;
            self.mote(x, y, a.cos() * v, a.sin() * v);
        }
    }
}

impl InteractionEffect for Interactions {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        let (x, y, dx) = (at.0 as f64, at.1 as f64, dx as f64);
        let back = if dx > 0.0 { -1.0 } else { 1.0 };
        self.dust_owed = (self.dust_owed + dx.abs()).min(30.0);
        while self.dust_owed >= 5.0 {
            self.dust_owed -= 5.0;
            let (mx, my) = (x + back * Particles::rnd(2.0, 8.0), y + Particles::rnd(-7.0, 7.0));
            let (vx, vy) = (back * Particles::rnd(5.0, 35.0), Particles::rnd(-20.0, 20.0));
            self.mote(mx, my, vx, vy);
        }
        self.glint_owed += dx.abs();
        if self.glint_owed >= self.glint_every {
            self.glint_owed = 0.0;
            self.glint_every = Particles::rnd(40.0, 90.0);
            let (gx, gy) = (x + back * Particles::rnd(6.0, 14.0), y + Particles::rnd(-8.0, 8.0));
            let size = js_round(Particles::rnd(14.0, 20.0));
            self.glint(gx, gy, size);
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        self.glint(x, y, 28.0);
        self.burst(x, y, 4, 70.0);
    }

    fn pick(&mut self, area: Rect, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        self.constellation(x, y, 130.0, 1.0, y, Some(area));
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        let x = if on { area.x + area.w - area.h / 2.0 } else { area.x + area.h / 2.0 } as f64;
        let cy = (area.y + area.h / 2.0) as f64;
        if on {
            self.glint(x, cy, 26.0);
            self.constellation(x, cy, 76.0, 0.8, cy, None);
        } else {
            self.mote(x - 2.0, cy - 4.0, -15.0, -25.0);
            self.mote(x + 2.0, cy - 2.0, 15.0, -20.0);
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
