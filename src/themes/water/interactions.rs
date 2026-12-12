//! water/Interactions.qml: a knob dragged down a slider pours water out, dripping off the
//! track it leaves empty; dragged up, water pours in, drops falling onto the track it fills
//! and splashing there. Either way it ripples the track now and then; let go, it rings out
//! in one more. A pick drops water onto the pointer: it splashes up in a crown, flings
//! drops that land in ripples all around, and leaps back up in a jet. A switch turned on
//! splashes the same, smaller; turned off, it ripples and drips.
use std::f64::consts::PI;

use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::Rect;
use crate::themes::fx::palette::Palette;
use crate::themes::fx::particles::{Particles, Spawn};
use crate::themes::fx::{Effect, Frame, InteractionEffect, js_round, random};

const DROP: f64 = 0.0;
const RIPPLE: f64 = 1.0;
const CROWN: f64 = 2.0;
const JET: f64 = 3.0;

fn rnd(a: f64, b: f64) -> f64 {
    Particles::rnd(a, b)
}

/// A drop's `arrive`: 0 fades out, 1 swells in and vanishes where it lands, 2 vanishes there.
fn arriving(arrive: f32) -> [Option<(&'static str, crate::themes::fx::item::Value)>; 2] {
    [Some(("arrive", arrive.into())), None]
}

pub struct Interactions {
    bits: Particles,
    // Travel not yet paid out in drops and ripples, px.
    drop_owed: f64,
    ripple_owed: f64,
    ripple_every: f64,
}

impl Interactions {
    pub fn new(p: &Palette, clock: EffectClock) -> Interactions {
        let props = vec![
            ("arrive", 0.0.into()),
            ("squash", 1.0.into()),
            ("lean", 0.0.into()),
            ("cWater", p.accent.into()),
            ("cLight", p.sky.into()),
            ("cFoam", p.text.into()),
            ("cDeep", p.crust.into()),
        ];
        let mut bits = Particles::new("water/Interactions.frag", props, clock);
        bits.capacity = 128;
        Interactions { bits, drop_owed: 0.0, ripple_owed: 0.0, ripple_every: 30.0 }
    }

    fn drop(&mut self, x: f64, y: f64, vx: f64, vy: f64) {
        let (life, size) = (rnd(0.4, 0.6), js_round(rnd(7.0, 11.0)));
        self.bits.emit(DROP, Spawn { x, y, vx, vy, gravity: Some(900.0), life, size, orient: true, z: 2.0, props: arriving(0.0), ..Spawn::default() });
    }

    // A drop falling from the track, slow to let go.
    fn drip(&mut self, x: f64, y: f64, size: f64, delay: f64) {
        let (vx, vy, life) = (rnd(-8.0, 8.0), rnd(10.0, 60.0), rnd(0.45, 0.6));
        let p = Spawn { x, y, vx, vy, gravity: Some(1100.0), life, delay, size, orient: true, z: 2.0, props: arriving(0.0), ..Spawn::default() };
        self.bits.emit(DROP, p);
    }

    // A drop poured in from above, landing on (tx, ty) after `t` seconds with a splash.
    fn pour(&mut self, tx: f64, ty: f64, t: f64) {
        let g = 1400.0;
        let (x, y) = (tx + rnd(-4.0, 4.0), ty - rnd(46.0, 72.0));
        let size = js_round(rnd(15.0, 20.0));
        let (vx, vy) = ((tx - x) / t, (ty - y) / t - 0.5 * g * t);
        self.bits.emit(DROP, Spawn { x, y, vx, vy, gravity: Some(g), life: t, size, orient: true, z: 2.0, props: arriving(1.0), ..Spawn::default() });
        let size = js_round(rnd(16.0, 22.0));
        self.bits.emit(RIPPLE, Spawn { x: tx, y: ty, life: 0.3, delay: t, size, props: [Some(("squash", 0.35.into())), None], ..Spawn::default() });
        if random() < 0.5 {
            for _ in 0..2 {
                let (vx, vy, life) = (rnd(-80.0, 80.0), -rnd(90.0, 150.0), rnd(0.2, 0.3));
                let p = Spawn {
                    x: tx,
                    y: ty - 2.0,
                    vx,
                    vy,
                    gravity: Some(900.0),
                    life,
                    delay: t,
                    size: 6.0,
                    orient: true,
                    z: 2.0,
                    props: arriving(0.0),
                    ..Spawn::default()
                };
                self.bits.emit(DROP, p);
            }
        }
    }

    fn ripple(&mut self, x: f64, y: f64, size: f64, squash: f32, delay: f64) {
        self.bits.emit(RIPPLE, Spawn { x, y, life: 0.55, delay, size, props: [Some(("squash", squash.into())), None], ..Spawn::default() });
    }

    // A drop flung from (x, y) at (vx, vy) after `delay` s that lands on the surface
    // `ground` px lower and ripples there.
    fn fling(&mut self, (x, y): (f64, f64), (vx, vy): (f64, f64), ground: f64, size: f64, delay: f64) {
        let g = 900.0;
        let t = (-vy + (vy * vy + 2.0 * g * ground.max(0.0)).sqrt()) / g;
        self.bits.emit(DROP, Spawn { x, y, vx, vy, gravity: Some(g), life: t, delay, size, orient: true, z: 2.0, props: arriving(2.0), ..Spawn::default() });
        let size = js_round(size * rnd(1.6, 2.4));
        self.ripple(x + vx * t, y + ground, size, 0.3, delay + t);
    }

    // A drop falls onto (x, y) at a slant: a crown splashes up, leaning the way it went,
    // drops fly off and ripple where they land, spray hangs, and a jet may leap back up.
    fn splash(&mut self, x: f64, y: f64, scale: f64, jet: bool) {
        let (t, g) = (0.13, 1400.0);
        let fall = (y + 14.0).min(70.0) * scale;
        let vx = rnd(-70.0, 70.0) * scale;
        let vy = fall / t - 0.5 * g * t;
        let p = Spawn {
            x: x - vx * t,
            y: y - fall,
            vx,
            vy,
            gravity: Some(g),
            life: t,
            size: js_round(16.0 * scale),
            orient: true,
            z: 2.0,
            props: arriving(1.0),
            ..Spawn::default()
        };
        self.bits.emit(DROP, p);
        let lean = vx / 70.0;
        let p =
            Spawn { x, y, life: 0.42, delay: t, size: js_round(46.0 * scale), z: 1.0, props: [Some(("lean", (lean as f32).into())), None], ..Spawn::default() };
        self.bits.emit(CROWN, p);
        self.ripple(x, y + 2.0, js_round(50.0 * scale), 0.3, t + 0.04);
        let size = js_round(rnd(56.0, 70.0) * scale);
        self.ripple(x + vx * 0.08, y + 3.0, size, 0.28, t + 0.2);
        let flung = js_round(rnd(6.0, 10.0) * scale) as u32;
        for _ in 0..flung {
            // Mostly the way the drop was going, some back, a few high.
            let a = -PI / 2.0 + rnd(-1.35, 1.35) + lean * 0.4;
            let v = rnd(70.0, 220.0) * scale.sqrt();
            let size = js_round(rnd(4.0, 10.0) * scale.sqrt());
            let ground = rnd(-1.0, 8.0) * scale + 3.0;
            let delay = t + rnd(0.02, 0.09);
            self.fling((x, y - 3.0), (a.cos() * v, a.sin() * v), ground, size, delay);
        }
        for _ in 0..6 {
            let b = -PI / 2.0 + rnd(-1.5, 1.5);
            let sv = rnd(150.0, 300.0) * scale;
            let life = rnd(0.2, 0.35);
            let p = Spawn {
                x,
                y: y - 2.0,
                vx: b.cos() * sv,
                vy: b.sin() * sv,
                drag: 5.0,
                gravity: Some(300.0),
                delay: t,
                life,
                size: 4.0,
                orient: true,
                z: 2.0,
                props: arriving(0.0),
                ..Spawn::default()
            };
            self.bits.emit(DROP, p);
        }
        if jet {
            let lean = rnd(-0.35, 0.35) + lean * 0.2;
            let p = Spawn {
                x,
                y: y - 0.9 * 15.0 * scale,
                life: 0.55,
                delay: t + 0.16,
                size: js_round(30.0 * scale),
                z: 1.0,
                props: [Some(("lean", (lean as f32).into())), None],
                ..Spawn::default()
            };
            self.bits.emit(JET, p);
        }
        // Now and then a smaller drop follows it in, off to the side.
        if random() < 0.6 {
            let ox = rnd(8.0, 16.0) * if random() < 0.5 { -1.0 } else { 1.0 } * scale;
            let p = Spawn {
                x: x + ox - vx * t,
                y: y - fall,
                vx,
                vy,
                gravity: Some(g),
                life: t,
                delay: 0.07,
                size: js_round(9.0 * scale),
                orient: true,
                z: 2.0,
                props: arriving(1.0),
                ..Spawn::default()
            };
            self.bits.emit(DROP, p);
            self.ripple(x + ox, y + 3.0, js_round(28.0 * scale), 0.32, t + 0.07);
            for _ in 0..2 {
                let (fvx, fvy) = (rnd(-70.0, 70.0), -rnd(90.0, 150.0));
                self.fling((x + ox, y + 1.0), (fvx, fvy), 3.0, 5.0, t + 0.07);
            }
        }
    }
}

impl InteractionEffect for Interactions {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        let (x, y, dx) = (at.0 as f64, at.1 as f64, dx as f64);
        let back = if dx > 0.0 { -1.0 } else { 1.0 };
        let every = if dx < 0.0 { 5.0 } else { 8.0 };
        self.drop_owed = (self.drop_owed + dx.abs()).min(48.0);
        while self.drop_owed >= every {
            self.drop_owed -= every;
            if dx < 0.0 {
                // Down: the track just emptied pours off its underside.
                let (dx, size, delay) = (rnd(2.0, 8.0), js_round(rnd(10.0, 15.0)), rnd(0.0, 0.05));
                self.drip(x + self.drop_owed + dx, y + 4.0, size, delay);
            } else {
                // Up: water pours onto the track just filled.
                let (dx, t) = (rnd(4.0, 22.0), rnd(0.16, 0.22));
                self.pour(x - self.drop_owed - dx, y + 1.0, t);
            }
        }
        self.ripple_owed += dx.abs();
        if self.ripple_owed >= self.ripple_every {
            self.ripple_owed = 0.0;
            self.ripple_every = rnd(24.0, 48.0);
            let (rx, ry, size, squash) = (x + back * rnd(0.0, 6.0), y + rnd(1.0, 4.0), js_round(rnd(26.0, 44.0)), rnd(0.28, 0.42));
            self.ripple(rx, ry, size, squash as f32, 0.0);
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        self.ripple(x, y + 2.0, 48.0, 0.35, 0.0);
        for _ in 0..3 {
            let (vx, vy) = (rnd(-80.0, 80.0), -rnd(160.0, 240.0));
            self.drop(x, y - 3.0, vx, vy);
        }
    }

    fn pick(&mut self, _area: Rect, at: (f32, f32)) {
        self.splash(at.0 as f64, at.1 as f64, 1.0, true);
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        let x = if on { area.x + area.w - area.h / 2.0 } else { area.x + area.h / 2.0 } as f64;
        let cy = (area.y + area.h / 2.0) as f64;
        if on {
            self.splash(x, cy, 0.6, false);
        } else {
            self.ripple(x, cy + area.h as f64 / 2.0, 40.0, 0.35, 0.0);
            let vx = rnd(-20.0, 20.0);
            self.drop(x, cy + 4.0, vx, 40.0);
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
