//! air/Interactions.qml: a knob dragged along a slider is blown along by a gust from
//! behind, a plume of breath that opens to it and grows as the drag goes on, carrying a
//! speck or a leaf; let go, it dies away and the knob curls into a little eddy. A pick
//! swirls a curl of wind around it with a leaf caught up. A switch turned on gusts; turned
//! off, it lets a little dust settle.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::Palette;
use crate::themes::fx::particles::{Particles, Spawn};
use crate::themes::fx::{Effect, Frame, InteractionEffect, js_round, random};

const WISP: f64 = 0.0;
const LEAF: f64 = 1.0;
const CURL: f64 = 2.0;
const SPECK: f64 = 3.0;

fn rnd(a: f64, b: f64) -> f64 {
    Particles::rnd(a, b)
}

/// One gust, for one way a knob moves (the QML's Gust).
struct Gust {
    dir: f32,
    at: (f32, f32),
    // Travel this tick, px; how fast the knob goes, smoothed, px/s; 0..1 how long it has
    // blown; and px the air has streamed.
    push: f64,
    speed: f64,
    build: f64,
    phase: f64,
    lead: f32,
    seed: f32,
    item: ShaderItem,
}

impl Gust {
    fn new(dir: f32, p: &Palette) -> Gust {
        let mut item = ShaderItem::new("air/Interactions.gust.frag");
        item.set("area", (260.0, 64.0)).set("dir", dir).set("knob", 10.0).set("cWind", p.text);
        Gust { dir, at: (-1000.0, -1000.0), push: 0.0, speed: 0.0, build: 0.0, phase: 0.0, lead: 0.0, seed: 0.0, item }
    }

    fn blowing(&self) -> bool {
        self.speed > 4.0 || self.push > 0.0
    }

    // Eases in with speed and saturates, so a fast drag is one strong gust, not a frantic one.
    fn strength(&self) -> f64 {
        1.0 - (-self.speed / 380.0).exp()
    }

    // `rival`: the other gust is blowing, so the drag turned back and this one dies fast.
    fn step(&mut self, dt: f64, rival: bool) {
        let target = (self.push / dt.max(0.004)).min(1500.0);
        self.push = 0.0;
        let rate = if target > self.speed {
            14.0
        } else if rival {
            12.0
        } else {
            4.5
        };
        self.speed += (target - self.speed) * (1.0 - (-dt * rate).exp());
        if self.speed < 4.0 {
            self.speed = 0.0;
        }
        self.build = (self.build + dt * if target > 40.0 { 1.6 } else { -1.2 }).clamp(0.0, 1.0);
        self.phase += dt * (70.0 + 170.0 * self.strength());
    }

    fn render<'a>(&'a mut self, items: &mut Vec<&'a mut ShaderItem>) {
        if self.speed <= 0.0 {
            return;
        }
        let strength = self.strength();
        self.item
            .set_rect(self.at.0 - 130.0, self.at.1 - 32.0, 260.0, 64.0)
            .set("strength", strength as f32)
            .set("build", self.build as f32)
            .set("phase", self.phase as f32)
            .set("lead", self.lead)
            .set("seed", self.seed);
        items.push(&mut self.item);
    }
}

pub struct Interactions {
    bits: Particles,
    right: Gust,
    left: Gust,
    // Runs while a gust blows, made like the host's.
    clock: Option<EffectClock>,
    template: EffectClock,
    // Travel not yet paid out in specks and leaves, px, and time since the last of each, s.
    speck_owed: f64,
    leaf_owed: f64,
    leaf_every: f64,
    since_speck: f64,
    since_leaf: f64,
}

impl Interactions {
    pub fn new(p: &Palette, clock: EffectClock) -> Interactions {
        let props = vec![("cWind", p.text.into()), ("cLeaf", p.accent.into()), ("cLeafBack", p.peach.into()), ("cOutline", p.crust.into())];
        Interactions {
            bits: Particles::new("air/Interactions.frag", props, clock),
            right: Gust::new(1.0, p),
            left: Gust::new(-1.0, p),
            clock: None,
            template: EffectClock::new(clock.frame_rate, clock.time_scale),
            speck_owed: 0.0,
            leaf_owed: 0.0,
            leaf_every: 120.0,
            since_speck: 1.0,
            since_leaf: 1.0,
        }
    }

    fn wisp(&mut self, x: f64, y: f64, vx: f64, vy: f64, size: f64) {
        let life = rnd(0.4, 0.6);
        self.bits.emit(WISP, Spawn { x, y, vx, vy, drag: 2.5, life, size, orient: true, ..Spawn::default() });
    }

    fn leaf(&mut self, x: f64, y: f64, vx: f64, vy: f64) {
        let (life, size, angle, spin) = (rnd(0.8, 1.0), js_round(rnd(12.0, 16.0)), rnd(0.0, 360.0), rnd(-420.0, 420.0));
        self.bits.emit(LEAF, Spawn { x, y, vx, vy, gravity: Some(160.0), drag: 1.5, life, size, angle, spin, z: 2.0, ..Spawn::default() });
    }

    fn curl(&mut self, x: f64, y: f64, size: f64) {
        self.bits.emit(CURL, Spawn { x, y, life: 0.55, size, z: 1.0, ..Spawn::default() });
    }

    fn speck(&mut self, x: f64, y: f64) {
        let (vx, vy, life) = (rnd(-25.0, 25.0), rnd(10.0, 40.0), rnd(0.5, 0.8));
        self.bits.emit(SPECK, Spawn { x, y, vx, vy, drag: 1.0, life, size: 4.0, z: 1.0, ..Spawn::default() });
    }
}

impl InteractionEffect for Interactions {
    // A gust from behind blows the knob along: the one blowing its way takes the travel,
    // and the other, if a drag turned back, dies away.
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        let g = if dx > 0.0 { &mut self.right } else { &mut self.left };
        // Starting from still, or on another slider: the gust starts afresh.
        if g.speed == 0.0 || (g.at.1 - at.1).abs() > 4.0 || (g.at.0 - at.0).abs() > 80.0 {
            g.speed = 0.0;
            g.build = 0.0;
            g.seed = random() as f32;
        }
        g.at = at;
        g.lead = dx.abs().min(40.0);
        g.push += dx.abs() as f64;
        let (dir, s) = (g.dir as f64, g.strength());
        let (x, y, dx) = (at.0 as f64, at.1 as f64, dx.abs() as f64);
        // Specks and the odd leaf carried in it, by travel but never faster than a few a second.
        self.speck_owed += dx;
        if self.speck_owed >= 40.0 && self.since_speck > 0.08 {
            self.speck_owed = 0.0;
            self.since_speck = 0.0;
            let (sx, sy) = (x - dir * rnd(14.0, 26.0 + 30.0 * s), y + rnd(-6.0, 6.0));
            let (vx, vy, life) = (dir * rnd(160.0, 220.0 + 160.0 * s), rnd(-25.0, 25.0), rnd(0.35, 0.5));
            self.bits.emit(SPECK, Spawn { x: sx, y: sy, vx, vy, drag: 2.0, life, size: 6.0, z: 1.0, ..Spawn::default() });
        }
        self.leaf_owed += dx;
        if self.leaf_owed >= self.leaf_every && self.since_leaf > 0.35 {
            self.leaf_owed = 0.0;
            self.since_leaf = 0.0;
            self.leaf_every = rnd(110.0, 170.0);
            let (lx, ly) = (x - dir * rnd(18.0, 30.0), y - rnd(2.0, 8.0));
            let (vx, vy) = (dir * rnd(200.0, 280.0), -rnd(70.0, 120.0));
            self.leaf(lx, ly, vx, vy);
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        self.curl(x, y, 46.0);
        self.speck(x - 4.0, y - 6.0);
        self.speck(x + 5.0, y - 3.0);
    }

    fn pick(&mut self, area: Rect, at: (f32, f32)) {
        let (cx, cy) = (at.0 as f64, at.1 as f64);
        let size = (area.w.max(area.h) as f64 * 2.0).clamp(44.0, 96.0);
        self.curl(cx, cy, size);
        let (vx, vy) = (rnd(40.0, 100.0), -rnd(80.0, 140.0));
        self.leaf(cx + size * 0.3, cy - size * 0.2, vx, vy);
        self.wisp(cx - size * 0.4, cy + size * 0.15, 30.0, -60.0, 34.0);
        self.wisp(cx + size * 0.4, cy - size * 0.15, -30.0, 60.0, 34.0);
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        let x = if on { area.x + area.w - area.h / 2.0 } else { area.x + area.h / 2.0 } as f64;
        let cy = (area.y + area.h / 2.0) as f64;
        if on {
            self.curl(x, cy, 36.0);
            let (vx, vy) = (rnd(40.0, 110.0), -rnd(90.0, 150.0));
            self.leaf(x, cy - 6.0, vx, vy);
        } else {
            for _ in 0..3 {
                let (sx, sy) = (x + rnd(-6.0, 6.0), cy - rnd(0.0, 8.0));
                self.speck(sx, sy);
            }
        }
    }
}

impl Effect for Interactions {
    fn advance(&mut self, dt: f64) {
        if self.right.blowing() || self.left.blowing() {
            let clock = self.clock.get_or_insert(self.template);
            let dt = clock.advance(dt);
            if dt > 0.0 {
                self.since_speck += dt;
                self.since_leaf += dt;
                let (right, left) = (self.right.push > 0.0, self.left.push > 0.0);
                self.right.step(dt, left);
                self.left.step(dt, right);
            }
        } else {
            self.clock = None;
        }
        self.bits.advance(dt);
    }

    fn render(&mut self, frame: &mut Frame) {
        let mut gusts = Vec::new();
        self.right.render(&mut gusts);
        self.left.render(&mut gusts);
        if !gusts.is_empty() {
            frame.draw(&mut gusts);
        }
        self.bits.render(frame);
    }

    fn animating(&self) -> bool {
        self.bits.live() > 0 || self.right.blowing() || self.left.blowing()
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.template.frame_rate = fps;
        if let Some(c) = &mut self.clock {
            c.frame_rate = fps;
        }
        self.bits.set_frame_rate(fps);
    }
}
