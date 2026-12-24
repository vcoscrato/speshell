//! Relâmpago theme effects: cartoon lightning, racing tachometer clock, rolling wheel knob,
//! sparks/smoke/strikes interactions, racing launcher, and split-bolt wallpaper transition.
use std::{f64::consts::PI, rc::Rc};

use crate::themes::fx::{
    Look, Rect, Shader,
    clock::EffectClock,
    gpu::{Sampler, Texture},
    knob::{Hand, KnobEffect, KnobStage, Spring},
    particles::{Particle, Particles, Spawn},
    random, rnd,
    shader::{lighter, mix, shaders},
    stage::{Animated, Hands, LauncherBody, LauncherStage, Owed, ParticlesOnly, WallpaperBody, WallpaperStage, switch_thumb},
    target::{Frame, InteractionEffect},
};

shaders! {
    // `core` is the white-hot heart of a bolt or a spark.
    colors(theme) {
        core = lighter(mix(theme.yellow, theme.text, 0.55), 1.15);
        car_red = mix(theme.red, theme.crust, 0.06);
    }

    Clock: Hands = "Clock.frag" {}
    Knob = "Knob.frag" {
        center: (f32, f32),
        size: f32,
        travel: f32,
        lag: f32,
        glow: f32,
        dim: f32,
        /// Which way the car faces, -1 to 1 as it turns round.
        face: f32,
        slider: bool,
    }
    /// Sparks, smoke, starbursts and strikes.
    Bit[many]: Particle = "Star.glsl" "Bits.frag" {}
    /// What the panel leaves and strikes: speed lines, arcs along its border, skid marks and fire.
    Track = "Star.glsl" "Track.frag" {
        /// How far the panel is from its place.
        drive: f32,
        /// How far the lines have run.
        travel: f32,
        lines: f32,
        /// 0 while lines run all round the panel, 1 when they only trail it.
        calm: f32,
        spread: f32,
        arcs: f32,
        skid: f32,
        fire: f32,
        /// The last bolts to strike the border: where, how long ago, and a seed.
        hits: [[f32; 4]; 2],
    }
    /// The panel, drawn out behind itself as it races.
    Racer = "Racer.frag" { source: Sampler, drive: f32, speed: f32, lean: f32, stretch: f32 }
    Tear = "Tear.glsl" "Tear.frag" { seed: f32 }
    Embers = "Tear.glsl" "Embers.frag" { tear: Sampler, split: f32 }
    Split = "Star.glsl" "Tear.glsl" "Split.frag" {
        source: Sampler,
        tear: Sampler,
        embers: Sampler,
        progress: f32,
        /// How far the halves have come apart.
        split: f32,
        seed: f32,
    }
}

// ── Particles, Clock & Knob ──

const SPARK: f64 = 0.0;
const SMOKE: f64 = 1.0;
const STAR: f64 = 2.0;
const STRIKE: f64 = 3.0;
const GLINT: f64 = 4.0;
const BARE_STRIKE: f64 = 5.0;

struct RaceKnob {
    stage: KnobStage,
    dim: Animated,
    trail: Spring,
    face: Animated,
}

fn dim(hand: &Hand) -> f32 {
    if hand.checked { 0.0 } else { 1.0 }
}

impl KnobEffect for RaceKnob {
    fn set(&mut self, hand: &Hand) {
        let moved = hand.travel - self.stage.hand.travel;
        if moved.abs() > 0.4 {
            self.face.set(moved.signum());
        }
        self.stage.set(hand);
        self.dim.set(dim(hand));
        self.trail.set(hand.travel);
    }

    fn advance(&mut self, dt: f64) {
        self.stage.advance(dt);
        self.dim.advance(dt);
        self.trail.advance(dt);
        self.face.advance(dt);
    }

    fn animating(&self) -> bool {
        self.stage.animating() || self.dim.running() || self.trail.running() || self.face.running()
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.stage.set_frame_rate(fps);
    }

    fn time(&self) -> f32 {
        self.stage.time()
    }

    fn bounds(&self) -> Rect {
        let h = self.stage.hand;
        // The rail runs back along the track.
        let r = if h.switch_area.is_none() { (h.travel + h.size / 2.0).max(h.size * 1.2) } else { h.size };
        Rect::new(h.size / 2.0 - r - 4.0, h.size / 2.0 - h.size * 1.2, r + 4.0 + h.size * 1.3, h.size * 2.2)
    }

    fn render(&mut self, frame: &Frame, at: (f32, f32)) {
        let (h, b) = (self.stage.hand, self.bounds());
        let knob = Knob {
            center: (at.0 + h.size / 2.0, at.1 + h.size / 2.0),
            size: h.size,
            travel: h.travel,
            lag: h.travel - self.trail.value,
            glow: self.stage.glow.value,
            dim: self.dim.value,
            face: self.face.value,
            slider: h.switch_area.is_none(),
        };
        frame.draw(knob.at(Rect::new(at.0 + b.x, at.1 + b.y, b.w, b.h)));
    }
}

pub fn knob(hand: &Hand) -> impl KnobEffect + use<> {
    RaceKnob {
        stage: KnobStage::new(hand, true),
        dim: Animated::new(dim(hand), 0.0),
        trail: Spring::new(hand.travel, 0.96, 0.22),
        face: Animated::new(1.0, 0.24),
    }
}

// ── Interactions ──

#[derive(Default)]
struct RelampagoInteract {
    spark: Owed,
}

fn sparks(bits: &mut Particles<Bit>, p: Spawn, count: u32, longest: f64, velocity: impl Fn() -> (f64, f64)) {
    for _ in 0..count {
        let (vx, vy) = velocity();
        bits.emit(SPARK, Spawn { vx, vy, life: rnd(0.28, longest), orient: true, ..p });
    }
}

impl InteractionEffect for ParticlesOnly<Bit, RelampagoInteract> {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        let ((x, y), fwd, d) = ((at.0 as f64, at.1 as f64), if dx > 0.0 { 1.0 } else { -1.0 }, dx.abs() as f64);
        // Off the road behind the rear wheel, low and fast.
        for _ in 0..self.state.spark.drain(d, 40.0, 1.9) {
            let p = Spawn::at(x - fwd * rnd(9.0, 13.0), y + rnd(5.0, 8.0), rnd(0.14, 0.38), rnd(14.0, 28.0).round())
                .vel(-fwd * rnd(120.0, 520.0), -rnd(0.0, 250.0))
                .gravity(900.0)
                .orient();
            self.bits.emit(SPARK, p);
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        self.bits.emit(STAR, Spawn::at(x, y, 0.38, 46.0).angle(rnd(0.0, 360.0)));
        sparks(&mut self.bits, Spawn::at(x, y, 0.0, 20.0).gravity(700.0).delay(0.03), 9, 0.42, || (rnd(-170.0, 170.0), -rnd(80.0, 200.0)));
        self.bits.emit(GLINT, Spawn::at(x + rnd(8.0, 14.0), y - rnd(8.0, 14.0), 0.35, 16.0).delay(0.08));
    }

    fn pick(&mut self, area: Rect, at: (f32, f32)) {
        let ((cx, cy), size) = ((at.0 as f64, at.1 as f64), (area.w.max(area.h) as f64 * 3.0).clamp(70.0, 100.0).round());
        self.bits.emit(STRIKE, Spawn::at(cx, cy, 0.45, size).angle(rnd(-20.0, 20.0)));
        sparks(&mut self.bits, Spawn::at(cx, cy, 0.0, 20.0).gravity(500.0).delay(0.05), 11, 0.42, || {
            let a = -PI / 2.0 + rnd(-1.0, 1.0);
            (a.cos() * rnd(90.0, 190.0), a.sin() * rnd(120.0, 220.0))
        });
        self.bits.emit(GLINT, Spawn::at((area.x + area.w) as f64 - 2.0, area.y as f64 + 2.0, 0.4, 18.0).delay(0.12));
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        let (x, cy) = switch_thumb(area, on);
        if on {
            self.bits.emit(STRIKE, Spawn::at(x, cy, 0.45, 80.0).angle(rnd(-15.0, 15.0)));
            sparks(&mut self.bits, Spawn::at(x, cy, 0.0, 18.0).gravity(700.0).delay(0.05), 9, 0.4, || (rnd(-150.0, 150.0), -rnd(80.0, 180.0)));
        } else {
            self.bits.emit(SMOKE, Spawn::at(x, cy - 4.0, 0.7, 30.0).vel(rnd(-15.0, 15.0), -rnd(25.0, 45.0)).drag(2.0));
            self.bits.emit(SMOKE, Spawn::at(x + rnd(-6.0, 6.0), cy - 2.0, 0.55, 20.0).vel(rnd(-25.0, 25.0), -rnd(15.0, 30.0)).drag(2.0).delay(0.08));
        }
    }
}

pub fn interactions(look: Look, clock: EffectClock) -> impl InteractionEffect {
    ParticlesOnly::<Bit, RelampagoInteract>::new(look, Particles::new(Bit {}, clock))
}

// ── Launcher transition ──

const ARRIVE_TIME: f64 = 0.25;
const SETTLE_TIME: f64 = 0.20;
const ENTER_TIME: f64 = ARRIVE_TIME + SETTLE_TIME;
const EXIT_TIME: f64 = 0.42;
const TAIL_TIME: f64 = 0.18;
const ARRIVE_END: f64 = ARRIVE_TIME / (ARRIVE_TIME + SETTLE_TIME);
const STAR_LIFE: f64 = 0.32;

struct RelampagoLauncher {
    radius: f32,
    stage_width: Option<f64>,
    drive_x: f64,
    speed: f64,
    lean: f64,
    stretch: f64,
    stretch_vel: f64,
    travel: f64,
    skid_age: f64,
    fire_age: f64,
    spark_owed: Owed,
    primed: bool,
    next_strike: f64,
    hits: [[f32; 4]; 2],
    next_hit: usize,
    was_stopped: bool,
    was_leaving: bool,
    star: Option<(f64, f32, f32)>,
    bits: Particles<Bit>,
}

impl RelampagoLauncher {
    fn far_left(rect: Rect) -> f64 {
        rect.x as f64 + rect.w as f64 + 140.0
    }
    fn far_right(&self, rect: Rect) -> f64 {
        self.stage_width.unwrap_or((rect.x * 2.0 + rect.w) as f64) - rect.x as f64 + 140.0
    }
    fn rear(&self, rect: Rect) -> f64 {
        rect.x as f64 + self.drive_x + rect.w as f64 * 0.2
    }

    fn position(&self, stage: &LauncherStage, rect: Rect) -> f64 {
        if stage.leave > 0.0 {
            self.far_right(rect) * stage.leave.powf(2.4)
        } else if stage.enter < ARRIVE_END {
            -Self::far_left(rect) * (1.0 - stage.enter / ARRIVE_END).powf(3.2)
        } else {
            let s = (stage.enter - ARRIVE_END) / (1.0 - ARRIVE_END);
            9.0 * (PI * (s * 1.15).min(1.0)).sin() * (1.0 - s)
        }
    }

    fn stopped(&mut self, rect: Rect) {
        (self.skid_age, self.stretch_vel) = (0.0, self.stretch_vel - 4.5);
        let (x0, w, floor_y) = (rect.x as f64, rect.w as f64, rect.y as f64 + rect.h as f64);
        for i in 0..6 {
            let p = Spawn::at(x0 + w * rnd(-0.08, 0.06), floor_y + rnd(8.0, 18.0), rnd(0.42, 0.64), rnd(55.0, 96.0).round())
                .vel(rnd(-220.0, -80.0), rnd(-45.0, -10.0))
                .drag(1.8)
                .delay(i as f64 * 0.035);
            self.bits.emit(SMOKE, p);
        }
        for i in 0..4 {
            let p = Spawn::at(x0 + w * rnd(0.9, 1.04), floor_y + rnd(8.0, 16.0), rnd(0.4, 0.58), rnd(44.0, 72.0).round())
                .vel(rnd(50.0, 140.0), rnd(-40.0, -10.0))
                .drag(1.8)
                .delay(0.05 + i as f64 * 0.04);
            self.bits.emit(SMOKE, p);
        }
        for _ in 0..26 {
            let p = Spawn::at(x0 + w * rnd(0.78, 0.95), floor_y + 6.0, rnd(0.35, 0.6), rnd(18.0, 28.0).round())
                .vel(rnd(60.0, 320.0), rnd(-260.0, -60.0))
                .gravity(800.0)
                .orient();
            self.bits.emit(SPARK, p);
        }
        self.star = Some((0.0, rnd(0.0, 360.0) as f32, random() as f32));
        self.bits.emit(GLINT, Spawn::at(x0 + 18.0, rect.y as f64 + 6.0, 0.45, 30.0).delay(0.12));
        let left = random() < 0.5;
        self.strike_border(rect, 0.04, if left { -0.08 } else { 0.55 }, if left { 0.45 } else { 1.08 });
    }

    fn strike_border(&mut self, rect: Rect, delay: f64, from: f64, to: f64) {
        let (rx, ry, rw) = (rect.x as f64, rect.y as f64, rect.w as f64);
        let (k, f) = ((self.radius as f64 * 0.29).min(rw * 0.5), rnd(from, to));
        let (x, y) = (rx + (rw * f).clamp(k, rw - k), ry + if !(0.0..=1.0).contains(&f) { k } else { 0.0 });
        let angle = if f < 0.0 {
            -30.0
        } else if f > 1.0 {
            30.0
        } else {
            0.0
        } + rnd(-18.0, 18.0);
        let life = rnd(0.5, 0.62);
        self.bits.emit(BARE_STRIKE, Spawn::at(x, y, life, rnd(520.0, 720.0).round()).angle(angle).delay(delay));
        let land = delay + life * 0.07;
        self.hits[self.next_hit] = [x as f32, y as f32, (-land) as f32, random() as f32];
        self.next_hit = 1 - self.next_hit;
        let out = angle * PI / 180.0;
        for _ in 0..12 {
            let (a, v) = (out - PI / 2.0 + rnd(-1.1, 1.1), rnd(120.0, 260.0));
            let p = Spawn::at(x, y, rnd(0.3, 0.5), rnd(16.0, 24.0).round()).vel(a.cos() * v, a.sin() * v).gravity(700.0).orient().delay(land);
            self.bits.emit(SPARK, p);
        }
    }

    fn launched(&mut self, rect: Rect) {
        (self.fire_age, self.stretch_vel, self.skid_age) = (0.0, self.stretch_vel - 3.0, self.skid_age.max(0.8));
        let (rear, floor_y) = (self.rear(rect), rect.y as f64 + rect.h as f64);
        for i in 0..6 {
            let p = Spawn::at(rear + rnd(-30.0, 10.0), floor_y + rnd(0.0, 12.0), rnd(0.5, 0.7), rnd(56.0, 90.0).round())
                .vel(rnd(-140.0, -40.0), rnd(-60.0, -10.0))
                .drag(1.8)
                .delay(i as f64 * 0.02);
            self.bits.emit(SMOKE, p);
        }
        for _ in 0..22 {
            let p = Spawn::at(rear, floor_y + 8.0, rnd(0.3, 0.5), rnd(18.0, 26.0).round()).vel(rnd(-340.0, -100.0), rnd(-220.0, -40.0)).gravity(800.0).orient();
            self.bits.emit(SPARK, p);
        }
    }
}

impl LauncherBody for RelampagoLauncher {
    fn set_frame_rate(&mut self, fps: u32) {
        self.bits.set_frame_rate(fps);
    }

    fn advance(&mut self, real_dt: f64, stage: &mut LauncherStage, rect: Rect) {
        let Some(dt) = stage.advance(real_dt) else { return };
        let x = self.position(stage, rect);
        if !self.primed {
            (self.primed, self.drive_x) = (true, x);
        }
        let v = (x - self.drive_x) / dt;
        let accel = (v - self.speed) / dt;
        (self.drive_x, self.speed) = (x, v);

        let want = (-accel * 0.0009).clamp(-14.0, 14.0) * (1.0 - LauncherStage::span(stage.enter, 0.85, 1.0) * f64::from(stage.leave <= 0.0));
        self.lean += (want - self.lean) * (dt * 18.0).min(1.0);
        if stage.enter >= 1.0 && stage.leave == 0.0 {
            self.lean = 0.0;
        }
        let stretch_to = (v.abs() / 9000.0).min(0.2);
        let steps = (dt / 0.016).ceil().max(1.0) as u32;
        let h = dt / steps as f64;
        for _ in 0..steps {
            self.stretch_vel += (380.0 * (stretch_to - self.stretch) - 13.0 * self.stretch_vel) * h;
            self.stretch = (self.stretch + self.stretch_vel * h).clamp(-0.2, 0.25);
        }
        self.travel += dt * (650.0 + v.abs() * 0.5);
        if self.skid_age >= 0.0 {
            self.skid_age += dt;
        }
        if self.fire_age >= 0.0 {
            self.fire_age += dt;
        }
        for hit in &mut self.hits {
            if hit[2] < 1.0 {
                hit[2] = (hit[2] as f64 + dt) as f32;
            }
        }
        if stage.leave == 0.0 && stage.enter < ARRIVE_END && x > -320.0 {
            let (rear, floor_y) = (self.rear(rect), rect.y as f64 + rect.h as f64);
            for _ in 0..self.spark_owed.drain(v.abs() * dt, 260.0, 9.0) {
                let p = Spawn::at(rear, floor_y + rnd(4.0, 14.0), rnd(0.3, 0.5), rnd(16.0, 24.0).round())
                    .vel(rnd(-260.0, -60.0), rnd(-200.0, -40.0))
                    .gravity(700.0)
                    .orient();
                self.bits.emit(SPARK, p);
            }
        }
        if stage.active && stage.enter >= 1.0 && stage.leave == 0.0 {
            self.next_strike -= dt;
            if self.next_strike <= 0.0 {
                self.next_strike = rnd(2.2, 4.2);
                self.strike_border(rect, 0.0, -0.08, 1.08);
            }
        }
        if !self.was_stopped && stage.enter >= ARRIVE_END * 0.94 && stage.leave == 0.0 {
            self.stopped(rect);
        }
        if !self.was_leaving && stage.leave > 0.0 && !stage.active {
            self.launched(rect);
        }
        (self.was_stopped, self.was_leaving) = (stage.enter >= ARRIVE_END * 0.94, stage.leave > 0.0);
        self.star = self.star.and_then(|(age, angle, seed)| (age + dt < STAR_LIFE).then_some((age + dt, angle, seed)));
        self.bits.advance(real_dt);
    }

    fn render(&mut self, frame: &Frame, stage: &LauncherStage, panel: Option<&Texture>, rect: Rect) {
        self.stage_width = Some(frame.size.0 as f64);
        let ((enter, leave), span) = ((stage.enter, stage.leave), LauncherStage::span);

        let lines = span(enter, 0.0, 0.12) * (1.0 - span(leave, 0.5, 1.0));
        let calm = if leave > 0.0 { 1.0 - span(leave, 0.0, 0.3) } else { span(enter, ARRIVE_END, 1.0) };
        let skid = if self.skid_age < 0.0 { f64::from(self.drive_x > -300.0 && leave == 0.0) } else { (1.0 - self.skid_age / 1.4).max(0.0) };
        let fire = if self.fire_age < 0.0 { 0.0 } else { (1.0 - (self.fire_age - 0.18) / 0.42).clamp(0.0, 1.0) };
        if lines > 0.0 || skid > 0.0 || fire > 0.0 || self.hits.iter().any(|hit| hit[2] < 0.75) {
            let from_x = (rect.x - 700.0).max(0.0);
            let area = if leave == 0.0 && calm >= 1.0 {
                Rect::new(from_x, rect.y - 50.0, rect.x + rect.w + 50.0 - from_x, rect.h + 100.0)
            } else {
                Rect::new(0.0, 0.0, frame.size.0, frame.size.1)
            };
            let track = Track {
                drive: self.drive_x as f32,
                travel: (self.travel % 1e6) as f32,
                lines: lines as f32,
                calm: calm as f32,
                spread: (1.0 + (self.speed.abs() / 900.0).min(2.5)) as f32,
                arcs: (span(enter, ARRIVE_END, 1.0) * (1.0 - span(leave, 0.0, 0.15))) as f32,
                skid: skid as f32,
                fire: fire as f32,
                hits: self.hits,
            };
            frame.draw(track.at(area));
        }

        if let Some(panel) = panel.filter(|_| stage.capturing()) {
            if let Some((age, angle, seed)) = self.star {
                let (middle, size) = ((rect.x + rect.w + 6.0, rect.y + rect.h * 0.65), 200.0f32.min(rect.h * 0.55).round());
                let base = Particle { age: (age / STAR_LIFE) as f32, seed, kind: STAR as f32 };
                frame.draw(Bit {}.with(base, Rect::about(middle, size)).rotated(angle));
            }
            let stretch = self.stretch * if leave > 0.0 { 1.0 } else { 1.0 - span(enter, 0.28, ARRIVE_END) };
            let racer = Racer { source: panel.smooth(), drive: self.drive_x as f32, speed: self.speed as f32, lean: self.lean as f32, stretch: stretch as f32 };
            frame.draw(racer.at(Rect::new(0.0, rect.y - 24.0 - rect.h * 0.25, frame.size.0, rect.h * 1.25 + 48.0)));
        }
        self.bits.render(frame);
    }
}

pub fn launcher_transition(rect: Rect, radius: f32, clock: EffectClock) -> (LauncherStage, impl LauncherBody) {
    let body = RelampagoLauncher {
        radius,
        stage_width: None,
        drive_x: -RelampagoLauncher::far_left(rect),
        speed: 0.0,
        lean: 0.0,
        stretch: 0.0,
        stretch_vel: 0.0,
        travel: 0.0,
        skid_age: -1.0,
        fire_age: -1.0,
        spark_owed: Owed::default(),
        primed: false,
        next_strike: 1.6,
        hits: [[0.0, 0.0, 9.0, 0.0]; 2],
        next_hit: 0,
        was_stopped: false,
        was_leaving: false,
        star: None,
        bits: Particles::new(Bit {}, clock),
    };
    (LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock), body)
}

// ── Wallpaper transition ──

const SPLIT_TIME: f64 = 1.15;

struct RelampagoWallpaper {
    outgoing: Texture,
    seed: f32,
    /// The bolt and its embers, for a frame of this size: Tear.glsl says how they are laid out.
    tables: Option<((f32, f32), Texture, Texture)>,
}

impl WallpaperBody for RelampagoWallpaper {
    fn render(&mut self, frame: &Frame, stage: &WallpaperStage) {
        let progress = (stage.clock.clock / SPLIT_TIME).min(1.0);
        if progress >= 1.0 {
            return;
        }
        let (w, h) = frame.size;
        let (_, tear, embers) = match self.tables.take().filter(|t| t.0 == frame.size) {
            Some(tables) => self.tables.insert(tables),
            None => {
                let tear = frame.gpu.layer_f32((h.ceil() as u32 + 2).max(2 * 4 + 2 * 32), 2);
                frame.fill(&tear, Tear { seed: self.seed });
                self.tables.insert((frame.size, tear, frame.gpu.layer_f32((h / 16.0).ceil() as u32, 16)))
            }
        };
        let split = ((progress - 0.16) / 0.84).clamp(0.0, 1.0) as f32;
        if split > 0.0 && split < 0.32 {
            frame.fill(embers, Embers { tear: tear.nearest(), split });
        }
        let halves =
            Split { source: self.outgoing.smooth(), tear: tear.nearest(), embers: embers.nearest(), progress: progress as f32, split, seed: self.seed };
        frame.draw(halves.at(Rect::new(0.0, 0.0, w, h)));
    }
}

pub fn wallpaper_transition(_: (f32, f32), outgoing: Texture, _: &Rc<Texture>, clock: EffectClock) -> (WallpaperStage, impl WallpaperBody + use<>) {
    (WallpaperStage::new(SPLIT_TIME, clock), RelampagoWallpaper { outgoing, seed: random() as f32, tables: None })
}
