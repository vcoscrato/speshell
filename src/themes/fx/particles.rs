//! A pool of particles that spin, fall, bounce and expire. Reuses the first free
//! slot and draws by depth, then by slot, so overlapping particles stay in order.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::{ShaderItem, Value};
use crate::themes::fx::target::Frame;

/// Parameters for spawning a particle.
#[derive(Clone, Copy, Debug, Default)]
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
    pub floor: Option<f64>,
    pub bounce: Option<f64>,
    pub z: f64,
    pub props: [Option<(&'static str, Value)>; 2],
}

impl Spawn {
    pub fn at(x: f64, y: f64, life: f64, size: f64) -> Self {
        Self { x, y, life, size, ..Self::default() }
    }
    pub fn vel(mut self, vx: f64, vy: f64) -> Self {
        (self.vx, self.vy) = (vx, vy);
        self
    }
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
    pub fn orient(mut self) -> Self {
        self.orient = true;
        self
    }
    pub fn floor(mut self, y: f64) -> Self {
        self.floor = Some(y);
        self
    }
    pub fn bounce(mut self, b: f64) -> Self {
        self.bounce = Some(b);
        self
    }
    pub fn z(mut self, z: f64) -> Self {
        self.z = z;
        self
    }
    pub fn prop(mut self, name: &'static str, value: impl Into<Value>) -> Self {
        let slot = usize::from(self.props[0].is_some());
        self.props[slot] = Some((name, value.into()));
        self
    }
}

struct Part {
    item: ShaderItem,
    alive: bool,
    p: Spawn,
    age: f64,
    gravity: f64,
    floor: f64,
    bounce: f64,
    kind: f64,
    seed: f64,
    visible: bool,
    left: f64,
    top: f64,
    rotation: f64,
    shown_age: f64,
}

impl Part {
    fn new(shader: &'static str) -> Part {
        Part {
            item: ShaderItem::new(shader),
            alive: false,
            p: Spawn::default(),
            age: 0.0,
            gravity: 0.0,
            floor: f64::INFINITY,
            bounce: 0.35,
            kind: 0.0,
            seed: 0.0,
            visible: false,
            left: 0.0,
            top: 0.0,
            rotation: 0.0,
            shown_age: 0.0,
        }
    }

    fn place(&mut self) {
        self.visible = self.age >= 0.0;
        self.left = self.p.x - self.p.size / 2.0;
        self.top = self.p.y - self.p.size / 2.0;
        self.rotation = if self.p.orient && (self.p.vx != 0.0 || self.p.vy != 0.0) { self.p.vy.atan2(self.p.vx).to_degrees() } else { self.p.angle };
        self.shown_age = (self.age / self.p.life).clamp(0.0, 1.0);
    }
}

pub struct Particles {
    pub gravity: f64,
    pub capacity: usize,
    pub opacity: f32,
    shader: &'static str,
    props: Vec<(&'static str, Value)>,
    parts: Vec<Part>,
    live: usize,
    clock: Option<EffectClock>,
    template: EffectClock,
    first_tick: bool,
}

impl Particles {
    pub fn new(shader: &'static str, props: Vec<(&'static str, Value)>, clock: EffectClock) -> Particles {
        let template = EffectClock::new(clock.frame_rate, clock.time_scale);
        Particles { gravity: 0.0, capacity: 64, opacity: 1.0, shader, props, parts: Vec::new(), live: 0, clock: None, template, first_tick: false }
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
        self.live
    }

    pub fn set_frame_rate(&mut self, fps: u32) {
        self.template.frame_rate = fps;
        if let Some(c) = &mut self.clock {
            c.frame_rate = fps;
        }
    }

    pub fn emit(&mut self, kind: f64, p: Spawn) {
        self.spawn(kind, crate::themes::fx::random(), p);
    }

    pub fn spawn(&mut self, kind: f64, seed: f64, mut p: Spawn) {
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
        p.life = p.life.max(0.01);
        if p.size == 0.0 {
            p.size = 16.0;
        }
        let gravity = self.gravity;
        let part = &mut self.parts[i];
        part.p = p;
        part.age = -p.delay;
        part.gravity = p.gravity.unwrap_or(gravity);
        part.floor = p.floor.unwrap_or(f64::INFINITY);
        part.bounce = p.bounce.unwrap_or(0.35);
        part.alive = true;
        part.kind = kind;
        part.seed = seed;
        part.place();
        self.live += 1;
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
        for part in self.parts.iter_mut().filter(|p| p.alive) {
            part.age += dt;
            if part.age >= part.p.life {
                part.alive = false;
                part.visible = false;
                self.live -= 1;
                continue;
            }
            if part.age >= 0.0 {
                let keep = (-part.p.drag * dt).exp();
                part.p.vx *= keep;
                part.p.vy = part.p.vy * keep + part.gravity * dt;
                part.p.x += part.p.vx * dt;
                part.p.y += part.p.vy * dt;
                part.p.angle += part.p.spin * dt;
                if part.p.y > part.floor && part.p.vy > 0.0 {
                    part.p.y = part.floor;
                    part.p.vy *= -part.bounce;
                    part.p.vx *= 0.7;
                    part.p.spin *= 0.6;
                }
            }
            part.place();
        }
        if self.live == 0 {
            self.clock = None;
        }
    }

    /// Draw visible particles in stable depth order.
    pub fn render(&mut self, frame: &mut Frame) {
        if self.opacity <= 0.0 {
            return;
        }
        let mut items: Vec<(f64, &mut ShaderItem)> = Vec::new();
        for part in self.parts.iter_mut().filter(|p| p.alive && p.visible) {
            let size = part.p.size as f32;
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
            for (name, v) in part.p.props.iter().flatten() {
                part.item.set(name, *v);
            }
            items.push((part.p.z, &mut part.item));
        }
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut items: Vec<&mut ShaderItem> = items.into_iter().map(|(_, item)| item).collect();
        if !items.is_empty() {
            frame.draw(&mut items);
        }
    }
}
