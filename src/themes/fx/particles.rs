//! common/Particles.qml, with common/Particle.qml as its delegate: a pool of short-lived
//! particles. `emit` starts one at a point with a velocity and a lifetime, and it flies
//! under gravity and drag, spinning, bouncing off a floor if it has one, until its life
//! runs out. Each is a ShaderItem of the theme's particle shader, its `age` (0..1 over its
//! life), `kind`, `seed`, and `size` as uniforms beside the delegate's own properties,
//! centered on the particle and turned. Spent items are reused, the first spent one first,
//! so they draw in the QML's order: by z, then as the pool made them.
//!
//! The pool's EffectClock exists only while a particle lives, as the QML's Loader makes
//! it: made by the spawn that brings a particle to life, it first ticks with the next
//! step, and goes when the last particle dies. Its first tick is a whole step, as a new
//! EffectClock's timer gives it, or the frame's time when it ticks with every frame.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::{ShaderItem, Value};
use crate::themes::fx::target::Frame;

/// Items made ahead (the pool's `prewarm`), so the first effects need not stop to make them.
const PREWARM: usize = 12;

/// What `spawn` and `emit` take, as Particles.spawn's `p`: all optional but x, y, and life.
#[derive(Clone, Copy, Debug)]
pub struct Spawn {
    /// Start, in the pool's coordinates (logical px).
    pub x: f64,
    pub y: f64,
    /// Velocity, px/s.
    pub vx: f64,
    pub vy: f64,
    /// Seconds.
    pub life: f64,
    /// Seconds before it appears.
    pub delay: f64,
    /// px, the item's width and height (16 by default).
    pub size: f64,
    /// px/s², downward, replacing the pool's.
    pub gravity: Option<f64>,
    /// Share of the velocity lost per second.
    pub drag: f64,
    /// Degrees and degrees per second.
    pub angle: f64,
    pub spin: f64,
    /// Turned along the velocity instead.
    pub orient: bool,
    /// The y it bounces off, keeping `bounce` of its speed (0.35 by default).
    pub floor: Option<f64>,
    pub bounce: Option<f64>,
    /// The item's z, as `props: { z }` sets it: items stack by z, then in the pool's
    /// order, as Qt Quick stacks siblings.
    pub z: f64,
    /// The delegate's own properties this particle sets (`props`), beside the pool's.
    pub props: [Option<(&'static str, Value)>; 2],
}

impl Default for Spawn {
    fn default() -> Self {
        Spawn {
            x: 0.0,
            y: 0.0,
            vx: 0.0,
            vy: 0.0,
            life: 0.0,
            delay: 0.0,
            size: 16.0,
            gravity: None,
            drag: 0.0,
            angle: 0.0,
            spin: 0.0,
            orient: false,
            floor: None,
            bounce: None,
            z: 0.0,
            props: [None; 2],
        }
    }
}

struct Part {
    item: ShaderItem,
    alive: bool,
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    life: f64,
    age: f64,
    gravity: f64,
    drag: f64,
    angle: f64,
    spin: f64,
    orient: bool,
    floor: f64,
    bounce: f64,
    // The delegate's properties: its size, kind, seed, and z, and what place() sets.
    size: f64,
    kind: f64,
    seed: f64,
    z: f64,
    props: [Option<(&'static str, Value)>; 2],
    visible: bool,
    left: f64,
    top: f64,
    rotation: f64,
    shown_age: f64,
}

impl Part {
    fn new(shader: &str) -> Part {
        Part {
            item: ShaderItem::new(shader),
            alive: false,
            x: 0.0,
            y: 0.0,
            vx: 0.0,
            vy: 0.0,
            life: 0.0,
            age: 0.0,
            gravity: 0.0,
            drag: 0.0,
            angle: 0.0,
            spin: 0.0,
            orient: false,
            floor: f64::INFINITY,
            bounce: 0.35,
            size: 16.0,
            kind: 0.0,
            seed: 0.0,
            z: 0.0,
            props: [None; 2],
            visible: false,
            left: 0.0,
            top: 0.0,
            rotation: 0.0,
            shown_age: 0.0,
        }
    }

    // Particles.place: the item centered on the particle, turned, and its age.
    fn place(&mut self) {
        self.visible = self.age >= 0.0;
        self.left = self.x - self.size / 2.0;
        self.top = self.y - self.size / 2.0;
        self.rotation = if self.orient && (self.vx != 0.0 || self.vy != 0.0) { self.vy.atan2(self.vx) * 180.0 / std::f64::consts::PI } else { self.angle };
        self.shown_age = (self.age / self.life).clamp(0.0, 1.0);
    }
}

pub struct Particles {
    /// px/s², downward.
    pub gravity: f64,
    /// Spawns past this many live particles are dropped.
    pub capacity: usize,
    /// The pool's opacity, which Qt multiplies into every item's.
    pub opacity: f32,
    shader: &'static str,
    // The delegate's own properties (its colors), set on every item.
    props: Vec<(&'static str, Value)>,
    parts: Vec<Part>,
    live: usize,
    clock: Option<EffectClock>,
    // The rate and speed the pool's clocks are made with (its host's).
    template: EffectClock,
    // The clock was made in this step and ticks from the next; its first tick is to come.
    fresh: bool,
    first_tick: bool,
}

impl Particles {
    /// A pool drawing each particle with `shader` ("sugar/Bits.frag"), the delegate's
    /// `props` set on every item, its clock made like `clock` (its host's frame rate and speed).
    pub fn new(shader: &'static str, props: Vec<(&'static str, Value)>, clock: EffectClock) -> Particles {
        let template = EffectClock::new(clock.frame_rate, clock.time_scale);
        let parts = (0..PREWARM).map(|_| Part::new(shader)).collect();
        Particles { gravity: 0.0, capacity: 64, opacity: 1.0, shader, props, parts, live: 0, clock: None, template, fresh: false, first_tick: false }
    }

    /// How many particles live (the pool's `live`).
    pub fn live(&self) -> usize {
        self.live
    }

    pub fn set_frame_rate(&mut self, fps: u32) {
        self.template.frame_rate = fps;
        if let Some(c) = &mut self.clock {
            c.frame_rate = fps;
        }
    }

    /// Starts a particle of `kind` (a uniform), with a random `seed` (0..1).
    pub fn emit(&mut self, kind: f64, p: Spawn) {
        let seed = crate::themes::fx::random();
        self.spawn(kind, seed, p);
    }

    /// A random number from a to b.
    pub fn rnd(a: f64, b: f64) -> f64 {
        a + crate::themes::fx::random() * (b - a)
    }

    pub fn spawn(&mut self, kind: f64, seed: f64, p: Spawn) {
        if self.live >= self.capacity {
            return;
        }
        let i = match self.parts.iter().position(|q| !q.alive) {
            Some(i) => i,
            None => {
                self.parts.push(Part::new(self.shader));
                self.parts.len() - 1
            }
        };
        let gravity = self.gravity;
        let part = &mut self.parts[i];
        part.x = p.x;
        part.y = p.y;
        part.vx = p.vx;
        part.vy = p.vy;
        part.life = p.life.max(0.01);
        part.age = -p.delay;
        part.gravity = p.gravity.unwrap_or(gravity);
        part.drag = p.drag;
        part.angle = p.angle;
        part.spin = p.spin;
        part.orient = p.orient;
        part.floor = p.floor.unwrap_or(f64::INFINITY);
        part.bounce = p.bounce.unwrap_or(0.35);
        part.alive = true;
        part.size = if p.size != 0.0 { p.size } else { 16.0 };
        part.kind = kind;
        part.seed = seed;
        part.z = p.z;
        part.props = p.props;
        part.place();
        self.live += 1;
        if self.clock.is_none() {
            self.clock = Some(self.template);
            self.fresh = true;
            self.first_tick = true;
        }
    }

    /// Steps by the host's real `dt`, after the step's spawns.
    pub fn advance(&mut self, real_dt: f64) {
        let Some(clock) = &mut self.clock else { return };
        if self.fresh {
            self.fresh = false;
            return;
        }
        // EffectClock's first tick is a whole step, but with every frame (its FrameAnimation)
        // there is no first step: it is the frame's time. Either way the tick is spent.
        let real = if self.first_tick && clock.frame_rate > 0 { clock.step() } else { real_dt };
        self.first_tick = false;
        let dt = clock.advance(real);
        if dt <= 0.0 {
            return;
        }
        self.step(dt);
    }

    fn step(&mut self, dt: f64) {
        for part in self.parts.iter_mut().filter(|p| p.alive) {
            part.age += dt;
            if part.age >= part.life {
                part.alive = false;
                part.visible = false;
                self.live -= 1;
                continue;
            }
            if part.age >= 0.0 {
                let keep = (-part.drag * dt).exp();
                part.vx *= keep;
                part.vy = part.vy * keep + part.gravity * dt;
                part.x += part.vx * dt;
                part.y += part.vy * dt;
                part.angle += part.spin * dt;
                if part.y > part.floor && part.vy > 0.0 {
                    part.y = part.floor;
                    part.vy *= -part.bounce;
                    part.vx *= 0.7;
                    part.spin *= 0.6;
                }
            }
            part.place();
        }
        if self.live == 0 {
            self.clock = None;
        }
    }

    /// Draws the live particles that have appeared, in the QML's order.
    pub fn render(&mut self, frame: &mut Frame) {
        // Qt draws nothing of an item at opacity 0.
        if self.opacity <= 0.0 {
            return;
        }
        let mut items: Vec<(f64, &mut ShaderItem)> = Vec::new();
        for part in self.parts.iter_mut().filter(|p| p.alive && p.visible) {
            let size = part.size as f32;
            part.item.rotation = part.rotation as f32;
            part.item.opacity = self.opacity;
            part.item
                .set_rect(part.left as f32, part.top as f32, size, size)
                .set("age", part.shown_age as f32)
                .set("seed", part.seed as f32)
                .set("kind", part.kind as f32)
                .set("size", size);
            for (name, v) in &self.props {
                part.item.set(name, *v);
            }
            for (name, v) in part.props.iter().flatten() {
                part.item.set(name, *v);
            }
            items.push((part.z, &mut part.item));
        }
        // By z, then in the pool's order: the sort is stable.
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut items: Vec<&mut ShaderItem> = items.into_iter().map(|(_, item)| item).collect();
        if !items.is_empty() {
            frame.draw(&mut items);
        }
    }
}
