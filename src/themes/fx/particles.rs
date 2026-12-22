//! A pool of particles that spin, fall, bounce and expire. Reuses the first free
//! slot and draws by depth, then by slot, so overlapping particles stay in order.
use crate::themes::fx::{
    Rect,
    clock::EffectClock,
    shader::{Shader, Sprite, params},
    target::Frame,
};

params! {
    /// What every particle's shader is told.
    Particle {
        /// 0 to 1 over its life.
        age: f32,
        seed: f32,
        kind: f32,
    }
}

/// How a particle starts and moves.
#[derive(Clone, Copy, Debug)]
pub struct Spawn {
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
    pub life: f64,
    pub delay: f64,
    pub size: f64,
    pub gravity: Option<f64>,
    pub drag: f64,
    pub angle: f64,
    pub spin: f64,
    pub orient: bool,
    pub floor: f64,
    pub bounce: f64,
    pub z: f64,
}

impl Spawn {
    pub fn at(x: f64, y: f64, life: f64, size: f64) -> Self {
        Self {
            x,
            y,
            vx: 0.0,
            vy: 0.0,
            life,
            delay: 0.0,
            size,
            gravity: None,
            drag: 0.0,
            angle: 0.0,
            spin: 0.0,
            orient: false,
            floor: f64::INFINITY,
            bounce: 0.35,
            z: 0.0,
        }
    }
    pub fn vel(mut self, vx: f64, vy: f64) -> Self {
        (self.vx, self.vy) = (vx, vy);
        self
    }
    /// In place of the pool's.
    pub fn gravity(mut self, g: f64) -> Self {
        self.gravity = Some(g);
        self
    }
    pub fn drag(mut self, d: f64) -> Self {
        self.drag = d;
        self
    }
    pub fn delay(mut self, d: f64) -> Self {
        self.delay = d;
        self
    }
    pub fn spin(mut self, angle: f64, spin: f64) -> Self {
        (self.angle, self.spin) = (angle, spin);
        self
    }
    pub fn angle(mut self, angle: f64) -> Self {
        self.angle = angle;
        self
    }
    /// Turns it the way it moves.
    pub fn orient(mut self) -> Self {
        self.orient = true;
        self
    }
    pub fn floor(mut self, y: f64) -> Self {
        self.floor = y;
        self
    }
    pub fn bounce(mut self, b: f64) -> Self {
        self.bounce = b;
        self
    }
    pub fn z(mut self, z: f64) -> Self {
        self.z = z;
        self
    }
}

struct Part<S> {
    p: Spawn,
    look: S,
    /// Below 0 while it waits out its delay.
    age: f64,
    kind: f64,
    seed: f64,
}

impl<S: Shader<Base = Particle> + Copy> Part<S> {
    fn step(&mut self, dt: f64, gravity: f64) {
        self.age += dt;
        if self.age < 0.0 {
            return;
        }
        let p = &mut self.p;
        let keep = (-p.drag * dt).exp();
        p.vx *= keep;
        p.vy = p.vy * keep + p.gravity.unwrap_or(gravity) * dt;
        p.x += p.vx * dt;
        p.y += p.vy * dt;
        p.angle += p.spin * dt;
        if p.y > p.floor && p.vy > 0.0 {
            p.y = p.floor;
            p.vy *= -p.bounce;
            p.vx *= 0.7;
            p.spin *= 0.6;
        }
    }

    fn sprite(&self, opacity: f32) -> Sprite<S> {
        let p = &self.p;
        let rotation = if p.orient && (p.vx != 0.0 || p.vy != 0.0) { p.vy.atan2(p.vx).to_degrees() } else { p.angle };
        Sprite {
            rect: Rect::new((p.x - p.size / 2.0) as f32, (p.y - p.size / 2.0) as f32, p.size as f32, p.size as f32),
            rotation: rotation as f32,
            opacity,
            base: Particle { age: (self.age / p.life).clamp(0.0, 1.0) as f32, seed: self.seed as f32, kind: self.kind as f32 },
            own: self.look,
        }
    }
}

/// Particles drawn by the shader `S`, whose own parameters are each one's look.
pub struct Particles<S> {
    pub gravity: f64,
    pub capacity: usize,
    pub opacity: f32,
    look: S,
    slots: Vec<Option<Part<S>>>,
    /// Runs while any live.
    clock: Option<EffectClock>,
    template: EffectClock,
    first_tick: bool,
}

impl<S: Shader<Base = Particle> + Copy> Particles<S> {
    pub fn new(look: S, clock: EffectClock) -> Self {
        let template = EffectClock::new(clock.frame_rate, clock.time_scale);
        Particles { gravity: 0.0, capacity: 64, opacity: 1.0, look, slots: Vec::new(), clock: None, template, first_tick: false }
    }

    pub fn with_gravity(mut self, gravity: f64) -> Self {
        self.gravity = gravity;
        self
    }

    pub fn with_capacity(mut self, capacity: usize) -> Self {
        self.capacity = capacity;
        self
    }

    pub fn live(&self) -> usize {
        self.slots.iter().flatten().count()
    }

    pub fn set_frame_rate(&mut self, fps: u32) {
        self.template.frame_rate = fps;
        if let Some(c) = &mut self.clock {
            c.frame_rate = fps;
        }
    }

    pub fn emit(&mut self, kind: f64, p: Spawn) {
        self.emit_as(kind, p, self.look);
    }

    pub fn emit_as(&mut self, kind: f64, mut p: Spawn, look: S) {
        let seed = crate::themes::fx::random();
        if self.live() >= self.capacity {
            return;
        }
        p.life = p.life.max(0.01);
        if p.size == 0.0 {
            p.size = 16.0;
        }
        let part = Some(Part { p, look, age: -p.delay, kind, seed });
        match self.slots.iter_mut().find(|slot| slot.is_none()) {
            Some(slot) => *slot = part,
            None => self.slots.push(part),
        }
        if self.clock.is_none() {
            self.clock = Some(self.template);
            self.first_tick = true;
        }
    }

    /// Steps by the host's real `dt`, after the step's spawns.
    pub fn advance(&mut self, real_dt: f64) {
        let Some(clock) = &mut self.clock else { return };
        let real = if self.first_tick && clock.frame_rate > 0 { real_dt.max(clock.step()) } else { real_dt };
        self.first_tick = false;
        let dt = clock.advance(real);
        if dt <= 0.0 {
            return;
        }
        for slot in &mut self.slots {
            slot.take_if(|part| part.age + dt >= part.p.life);
            if let Some(part) = slot {
                part.step(dt, self.gravity);
            }
        }
        if self.live() == 0 {
            self.clock = None;
        }
    }

    pub fn render(&self, frame: &Frame) {
        let mut parts: Vec<&Part<S>> = self.slots.iter().flatten().filter(|p| p.age >= 0.0).collect();
        parts.sort_by(|a, b| a.p.z.total_cmp(&b.p.z));
        frame.draw_all(parts.into_iter().map(|p| p.sprite(self.opacity)));
    }
}
