//! Relâmpago theme effects: cartoon lightning, racing tachometer clock, rolling wheel knob,
//! sparks/smoke/strikes interactions, racing launcher, and split-bolt wallpaper transition.
use std::{f64::consts::PI, rc::Rc};

use crate::{
    fx_set, fx_with,
    themes::fx::{
        Effect, Frame, InteractionEffect, LauncherEffect, Rect, Texture,
        clock::EffectClock,
        item::ShaderItem,
        knob::{Hand, KnobEffect, KnobTrail, SimpleKnob},
        palette::{Color, Palette, mix},
        particles::{Particles, Spawn},
        random, rnd,
        stage::{Face, Launcher, LauncherBody, LauncherStage, Owed, ParticlesOnly, Wallpaper, WallpaperBody, WallpaperStage, switch_thumb},
    },
};

fn core(t: &Palette) -> Color {
    mix(t.yellow, t.text, 0.55).lighter(1.15)
}

// ── Particles, Clock & Knob ──

const SPARK: f64 = 0.0;
const SMOKE: f64 = 1.0;
const STAR: f64 = 2.0;
const STRIKE: f64 = 3.0;
const ARC: f64 = 4.0;
const GLINT: f64 = 5.0;
const BARE_STRIKE: f64 = 6.0;

fn bits(t: &Palette, clock: EffectClock) -> Particles {
    let props = vec![
        ("cCore", core(t).into()),
        ("cGlow", t.yellow.into()),
        ("cEdge", t.peach.into()),
        ("cPaint", t.accent.into()),
        ("cRubber", t.crust.into()),
        ("cSmoke", mix(t.subtext, t.text, 0.25).into()),
        ("cSmokeShade", mix(t.overlay, t.bg, 0.25).into()),
    ];
    Particles::new("relampago/Bits.frag", props, clock)
}

pub fn clock_face(p: &Palette, x: f32, y: f32, size: f32) -> Face {
    Face::new(
        "relampago/Clock.frag",
        [
            ("cAsphalt", p.bg),
            ("cRubber", p.crust),
            ("cBezel", p.surface2),
            ("cTick", p.text),
            ("cDim", p.overlay),
            ("cPaint", p.accent),
            ("cCore", core(p)),
            ("cGlow", p.yellow),
            ("cEdge", p.peach),
        ],
        x,
        y,
        size,
    )
}

pub fn knob(p: &Palette, hand: &Hand) -> impl KnobEffect + use<> {
    SimpleKnob::new(
        "relampago/Knob.frag",
        [("cTire", p.crust), ("cWall", mix(p.crust, p.text, 0.22)), ("cGold", p.yellow), ("cPaint", p.accent), ("cCore", core(p)), ("cEdge", p.peach)],
        hand,
        true,
        None,
        KnobTrail::spring(hand.travel, 9.0, 1.0, "speed", 24.0),
        0.5,
        |h| {
            let r = if h.checked { h.travel + h.size / 2.0 } else { 0.0 };
            (Rect::new(h.size / 2.0 - r - 4.0, h.size / 2.0 - h.size * 1.2, r + 4.0 + h.size * 1.6, h.size * 2.4), Some((r + 4.0, h.size * 1.2)), Some(r))
        },
    )
}

// ── Interactions ──

#[derive(Default)]
struct RelampagoInteract {
    spark: Owed,
    arc: Owed,
}

fn sparks(bits: &mut Particles, p: Spawn, count: u32, longest: f64, velocity: impl Fn() -> (f64, f64)) {
    for _ in 0..count {
        let (vx, vy) = velocity();
        bits.emit(SPARK, Spawn { vx, vy, life: rnd(0.28, longest), orient: true, ..p });
    }
}

impl InteractionEffect for ParticlesOnly<RelampagoInteract> {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        let ((x, y), fwd, d) = ((at.0 as f64, at.1 as f64), if dx > 0.0 { 1.0 } else { -1.0 }, dx.abs() as f64);
        for _ in 0..self.state.spark.drain(d, 40.0, 11.0) {
            let p = Spawn::at(x - fwd * rnd(4.0, 9.0), y + rnd(-2.0, 5.0), rnd(0.28, 0.45), rnd(18.0, 26.0).round())
                .vel(-fwd * rnd(90.0, 240.0), -rnd(80.0, 220.0))
                .gravity(800.0)
                .orient();
            self.bits.emit(SPARK, p);
        }
        if self.state.arc.trigger(d, 18.0) {
            let size = rnd(26.0, 40.0).round();
            let p = Spawn::at(x - fwd * size * 0.45, y + rnd(-2.0, 2.0), rnd(0.22, 0.32), size).vel(fwd * 30.0, rnd(-4.0, 4.0)).drag(3.0).orient();
            self.bits.emit(ARC, p);
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        self.bits.emit(STAR, Spawn::at(x, y, 0.38, 46.0).angle(rnd(0.0, 360.0)));
        sparks(&mut self.bits, Spawn::at(x, y, 0.0, 20.0).gravity(700.0).delay(0.03), 3, 0.42, || (rnd(-170.0, 170.0), -rnd(80.0, 200.0)));
        self.bits.emit(GLINT, Spawn::at(x + rnd(8.0, 14.0), y - rnd(8.0, 14.0), 0.35, 16.0).delay(0.08));
    }

    fn pick(&mut self, area: Rect, at: (f32, f32)) {
        let ((cx, cy), size) = ((at.0 as f64, at.1 as f64), (area.w.max(area.h) as f64 * 3.0).clamp(70.0, 100.0).round());
        self.bits.emit(STRIKE, Spawn::at(cx, cy, 0.45, size).angle(rnd(-20.0, 20.0)));
        sparks(&mut self.bits, Spawn::at(cx, cy, 0.0, 20.0).gravity(500.0).delay(0.05), 4, 0.42, || {
            let a = -PI / 2.0 + rnd(-1.0, 1.0);
            (a.cos() * rnd(90.0, 190.0), a.sin() * rnd(120.0, 220.0))
        });
        self.bits.emit(GLINT, Spawn::at((area.x + area.w) as f64 - 2.0, area.y as f64 + 2.0, 0.4, 18.0).delay(0.12));
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        let (x, cy) = switch_thumb(area, on);
        if on {
            self.bits.emit(STRIKE, Spawn::at(x, cy, 0.45, 80.0).angle(rnd(-15.0, 15.0)));
            sparks(&mut self.bits, Spawn::at(x, cy, 0.0, 18.0).gravity(700.0).delay(0.05), 3, 0.4, || (rnd(-150.0, 150.0), -rnd(80.0, 180.0)));
        } else {
            self.bits.emit(SMOKE, Spawn::at(x, cy - 4.0, 0.7, 30.0).vel(rnd(-15.0, 15.0), -rnd(25.0, 45.0)).drag(2.0));
            self.bits.emit(SMOKE, Spawn::at(x + rnd(-6.0, 6.0), cy - 2.0, 0.55, 20.0).vel(rnd(-25.0, 25.0), -rnd(15.0, 30.0)).drag(2.0).delay(0.08));
        }
    }
}

pub fn interactions(p: &Palette, clock: EffectClock) -> impl InteractionEffect + use<> {
    ParticlesOnly::<RelampagoInteract>::new(bits(p, clock))
}

// ── Launcher transition ──

const ARRIVE_TIME: f64 = 0.5;
const SETTLE_TIME: f64 = 0.3;
const ENTER_TIME: f64 = ARRIVE_TIME + SETTLE_TIME;
const EXIT_TIME: f64 = 0.42;
const TAIL_TIME: f64 = 0.18;
const ARRIVE_END: f64 = ARRIVE_TIME / (ARRIVE_TIME + SETTLE_TIME);
const STAR_LIFE: f64 = 0.32;

#[derive(Default)]
struct RaceState {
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
    hit_a: [f32; 4],
    hit_b: [f32; 4],
    hit_turn: bool,
    was_stopped: bool,
    was_leaving: bool,
    star: Option<(f64, f32, f32)>,
}

struct RelampagoLauncher {
    s: RaceState,
    track: ShaderItem,
    star_item: ShaderItem,
    panel_item: ShaderItem,
    bits: Particles,
}

impl RelampagoLauncher {
    fn far_left(rect: Rect) -> f64 {
        rect.x as f64 + rect.w as f64 + 140.0
    }
    fn far_right(&self, rect: Rect) -> f64 {
        self.s.stage_width.unwrap_or((rect.x * 2.0 + rect.w) as f64) - rect.x as f64 + 140.0
    }
    fn rear(&self, rect: Rect) -> f64 {
        rect.x as f64 + self.s.drive_x + rect.w as f64 * 0.2
    }

    fn position(&self, stage: &LauncherStage, rect: Rect) -> f64 {
        if stage.leave > 0.0 {
            self.far_right(rect) * stage.leave.powf(2.4)
        } else if stage.enter < ARRIVE_END {
            -Self::far_left(rect) * (1.0 - stage.enter / ARRIVE_END).powf(3.2)
        } else {
            let s = (stage.enter - ARRIVE_END) / (1.0 - ARRIVE_END);
            16.0 * (PI * (s * 1.15).min(1.0)).sin() * (1.0 - s)
        }
    }

    fn stopped(&mut self, rect: Rect) {
        (self.s.skid_age, self.s.stretch_vel) = (0.0, self.s.stretch_vel - 4.5);
        let (x0, w, floor_y) = (rect.x as f64, rect.w as f64, rect.y as f64 + rect.h as f64);
        for i in 0..6 {
            let p = Spawn::at(x0 + w * rnd(-0.08, 0.06), floor_y + rnd(8.0, 18.0), rnd(1.0, 1.4), rnd(70.0, 120.0).round())
                .vel(rnd(-220.0, -80.0), rnd(-45.0, -10.0))
                .drag(1.8)
                .delay(i as f64 * 0.035);
            self.bits.emit(SMOKE, p);
        }
        for i in 0..4 {
            let p = Spawn::at(x0 + w * rnd(0.9, 1.04), floor_y + rnd(8.0, 16.0), rnd(0.8, 1.1), rnd(50.0, 84.0).round())
                .vel(rnd(50.0, 140.0), rnd(-40.0, -10.0))
                .drag(1.8)
                .delay(0.05 + i as f64 * 0.04);
            self.bits.emit(SMOKE, p);
        }
        for _ in 0..10 {
            let p = Spawn::at(x0 + w * rnd(0.78, 0.95), floor_y + 6.0, rnd(0.35, 0.6), rnd(18.0, 28.0).round())
                .vel(rnd(60.0, 320.0), rnd(-260.0, -60.0))
                .gravity(800.0)
                .orient();
            self.bits.emit(SPARK, p);
        }
        self.s.star = Some((0.0, rnd(0.0, 360.0) as f32, random() as f32));
        self.bits.emit(GLINT, Spawn::at(x0 + 18.0, rect.y as f64 + 6.0, 0.45, 30.0).delay(0.12));
        let left = random() < 0.5;
        self.strike_border(rect, 0.04, if left { -0.08 } else { 0.55 }, if left { 0.45 } else { 1.08 });
        self.strike_border(rect, rnd(0.18, 0.26), if left { 0.55 } else { -0.08 }, if left { 1.08 } else { 0.45 });
    }

    fn strike_border(&mut self, rect: Rect, delay: f64, from: f64, to: f64) {
        let (rx, ry, rw) = (rect.x as f64, rect.y as f64, rect.w as f64);
        let (k, f) = ((self.s.radius as f64 * 0.29).min(rw * 0.5), rnd(from, to));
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
        let hit = [x as f32, y as f32, (-land) as f32, random() as f32];
        if self.s.hit_turn {
            self.s.hit_b = hit;
        } else {
            self.s.hit_a = hit;
        }
        self.s.hit_turn = !self.s.hit_turn;
        let out = angle * PI / 180.0;
        for _ in 0..4 {
            let (a, v) = (out - PI / 2.0 + rnd(-1.1, 1.1), rnd(120.0, 260.0));
            let p = Spawn::at(x, y, rnd(0.3, 0.5), rnd(16.0, 24.0).round()).vel(a.cos() * v, a.sin() * v).gravity(700.0).orient().delay(land);
            self.bits.emit(SPARK, p);
        }
    }

    fn launched(&mut self, rect: Rect) {
        (self.s.fire_age, self.s.stretch_vel, self.s.skid_age) = (0.0, self.s.stretch_vel - 3.0, self.s.skid_age.max(0.8));
        let (rear, floor_y) = (self.rear(rect), rect.y as f64 + rect.h as f64);
        for i in 0..6 {
            let p = Spawn::at(rear + rnd(-30.0, 10.0), floor_y + rnd(0.0, 12.0), rnd(0.5, 0.7), rnd(56.0, 90.0).round())
                .vel(rnd(-140.0, -40.0), rnd(-60.0, -10.0))
                .drag(1.8)
                .delay(i as f64 * 0.02);
            self.bits.emit(SMOKE, p);
        }
        for _ in 0..8 {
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
        if !self.s.primed {
            (self.s.primed, self.s.drive_x) = (true, x);
        }
        let v = (x - self.s.drive_x) / dt;
        let accel = (v - self.s.speed) / dt;
        (self.s.drive_x, self.s.speed) = (x, v);

        let want = (-accel * 0.0009).clamp(-14.0, 14.0) * (1.0 - LauncherStage::span(stage.enter, 0.85, 1.0) * f64::from(stage.leave <= 0.0));
        self.s.lean += (want - self.s.lean) * (dt * 18.0).min(1.0);
        if stage.enter >= 1.0 && stage.leave == 0.0 {
            self.s.lean = 0.0;
        }
        let stretch_to = (v.abs() / 9000.0).min(0.2);
        let steps = (dt / 0.016).ceil().max(1.0) as u32;
        let h = dt / steps as f64;
        for _ in 0..steps {
            self.s.stretch_vel += (380.0 * (stretch_to - self.s.stretch) - 13.0 * self.s.stretch_vel) * h;
            self.s.stretch = (self.s.stretch + self.s.stretch_vel * h).clamp(-0.2, 0.25);
        }
        self.s.travel += dt * (650.0 + v.abs() * 0.5);
        if self.s.skid_age >= 0.0 {
            self.s.skid_age += dt;
        }
        if self.s.fire_age >= 0.0 {
            self.s.fire_age += dt;
        }
        for hit in [&mut self.s.hit_a, &mut self.s.hit_b] {
            if hit[2] < 1.0 {
                hit[2] = (hit[2] as f64 + dt) as f32;
            }
        }
        if stage.leave == 0.0 && stage.enter < ARRIVE_END && x > -320.0 {
            let (rear, floor_y) = (self.rear(rect), rect.y as f64 + rect.h as f64);
            for _ in 0..self.s.spark_owed.drain(v.abs() * dt, 260.0, 26.0) {
                let p = Spawn::at(rear, floor_y + rnd(4.0, 14.0), rnd(0.3, 0.5), rnd(16.0, 24.0).round())
                    .vel(rnd(-260.0, -60.0), rnd(-200.0, -40.0))
                    .gravity(700.0)
                    .orient();
                self.bits.emit(SPARK, p);
            }
        }
        if stage.active && stage.enter >= 1.0 && stage.leave == 0.0 {
            self.s.next_strike -= dt;
            if self.s.next_strike <= 0.0 {
                self.s.next_strike = rnd(2.2, 4.2);
                self.strike_border(rect, 0.0, -0.08, 1.08);
            }
        }
        if !self.s.was_stopped && stage.enter >= ARRIVE_END * 0.94 && stage.leave == 0.0 {
            self.stopped(rect);
        }
        if !self.s.was_leaving && stage.leave > 0.0 && !stage.active {
            self.launched(rect);
        }
        (self.s.was_stopped, self.s.was_leaving) = (stage.enter >= ARRIVE_END * 0.94, stage.leave > 0.0);
        self.s.star = self.s.star.and_then(|(age, angle, seed)| (age + dt < STAR_LIFE).then_some((age + dt, angle, seed)));
        self.bits.advance(real_dt);
    }

    fn render(&mut self, frame: &mut Frame, stage: &LauncherStage, panel: Option<&Texture>, rect: Rect, radius: f32) {
        self.s.stage_width = Some(frame.size.0 as f64);
        let ((enter, leave, sim_time), span) = ((stage.enter, stage.leave, stage.clock.sim_time), LauncherStage::span);
        let (rear, floor_y) = (self.rear(rect), rect.y as f64 + rect.h as f64);

        let lines = span(enter, 0.0, 0.12) * (1.0 - span(leave, 0.5, 1.0));
        let calm = if leave > 0.0 { 1.0 - span(leave, 0.0, 0.3) } else { span(enter, ARRIVE_END, 1.0) };
        let from_x = (rect.x as f64 - 700.0).max(0.0);
        let (tx, ty, tw, th) = if leave == 0.0 && calm >= 1.0 {
            (from_x as f32, rect.y - 50.0, (rect.x as f64 + rect.w as f64 + 50.0 - from_x) as f32, rect.h + 100.0)
        } else {
            (0.0, 0.0, frame.size.0, frame.size.1)
        };
        let spread = 1.0 + (self.s.speed.abs() / 900.0).min(2.5);
        let arcs = span(enter, ARRIVE_END, 1.0) * (1.0 - span(leave, 0.0, 0.15));
        let skid = if self.s.skid_age < 0.0 { f64::from(self.s.drive_x > -300.0 && leave == 0.0) } else { (1.0 - self.s.skid_age / 1.4).max(0.0) };
        let fire = if self.s.fire_age < 0.0 { 0.0 } else { (1.0 - (self.s.fire_age - 0.18) / 0.42).clamp(0.0, 1.0) };
        self.track.visible = lines > 0.0 || skid > 0.0 || fire > 0.0 || self.s.hit_a[2] < 0.75 || self.s.hit_b[2] < 0.75;
        fx_set!(self.track.set_rect(tx, ty, tw, th),
            "offset" => (tx, ty), "resolution" => (tw, th), "screenWidth" => frame.size.0, "time" => sim_time as f32,
            "rect" => Rect::new((rect.x as f64 + self.s.drive_x) as f32, rect.y, rect.w, rect.h), "radius" => radius,
            "lines" => lines as f32, "calm" => calm as f32, "spread" => spread as f32, "travel" => (self.s.travel % 1e6) as f32,
            "arcs" => arcs as f32, "skid" => skid as f32, "skidSpan" => ((rect.x as f64 - 260.0) as f32, rear as f32),
            "fire" => fire as f32, "fireSpan" => ((rect.x as f64 + rect.w as f64 * 0.2) as f32, rear as f32),
            "trackY" => floor_y as f32, "hitA" => self.s.hit_a, "hitB" => self.s.hit_b);
        frame.draw(&mut [&mut self.track]);

        let capturing = stage.capturing();
        if capturing && let Some((age, angle, seed)) = self.s.star {
            let size = 200.0f32.min(rect.h * 0.55).round();
            self.star_item.rotation = angle;
            fx_set!(self.star_item.set_rect(rect.x + rect.w + 6.0 - size / 2.0, rect.y + rect.h * 0.65 - size / 2.0, size, size),
                "age" => (age / STAR_LIFE).clamp(0.0, 1.0) as f32, "seed" => seed, "size" => size);
            frame.draw(&mut [&mut self.star_item]);
        }

        let (py, ph, pw) = ((rect.y as f64 - 24.0 - rect.h as f64 * 0.25) as f32, (rect.h as f64 * 1.25 + 48.0) as f32, frame.size.0);
        let stretch = self.s.stretch * if leave > 0.0 { 1.0 } else { 1.0 - span(enter, 0.85, 1.0) };
        self.panel_item.visible = capturing && panel.is_some();
        fx_set!(self.panel_item.set_source(panel).set_rect(0.0, py, pw, ph),
            "origin" => (0.0f32, py), "resolution" => (pw, ph), "rect" => rect, "offset" => self.s.drive_x as f32,
            "smear" => (self.s.speed.abs() * 0.05).min(420.0) as f32, "dir" => if self.s.speed >= 0.0 { 1.0f32 } else { -1.0f32 },
            "lean" => self.s.lean as f32, "stretch" => stretch as f32, "heat" => (self.s.speed.abs() / 1600.0).min(1.0) as f32);
        frame.draw(&mut [&mut self.panel_item]);
        self.bits.render(frame);
    }
}

pub fn launcher_transition(p: &Palette, rect: Rect, radius: f32, clock: EffectClock) -> impl LauncherEffect + use<> {
    let c_core = core(p);
    let body = RelampagoLauncher {
        s: RaceState {
            radius,
            drive_x: -RelampagoLauncher::far_left(rect),
            skid_age: -1.0,
            fire_age: -1.0,
            next_strike: 1.6,
            hit_a: [0.0, 0.0, 9.0, 0.0],
            hit_b: [0.0, 0.0, 9.0, 0.0],
            ..RaceState::default()
        },
        track: fx_with!(ShaderItem::new("relampago/LauncherTransition.track.frag"),
            "cLine" => p.text, "cCore" => c_core, "cGlow" => p.yellow, "cEdge" => p.peach, "cPaint" => p.accent, "cRubber" => p.crust),
        star_item: fx_with!(ShaderItem::new("relampago/Bits.frag"),
            "kind" => STAR as f32, "cCore" => c_core, "cGlow" => p.yellow, "cPaint" => p.accent, "cRubber" => p.crust),
        panel_item: fx_with!(ShaderItem::new("relampago/LauncherTransition.frag"),
            "cPaint" => p.accent, "cGlow" => p.yellow, "cEdge" => p.peach, "cCore" => c_core, "cRubber" => p.crust),
        bits: bits(p, clock),
    };
    Launcher::new(LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock), rect, radius, body)
}

// ── Wallpaper transition ──

const SPLIT_TIME: f64 = 1.15;

struct RelampagoWallpaper {
    outgoing: Texture,
    tear_size: (f32, f32),
    tear_tex: Option<Texture>,
    tear_pass: ShaderItem,
    embers_tex: Option<Texture>,
    embers_pass: ShaderItem,
    item: ShaderItem,
}

impl WallpaperBody for RelampagoWallpaper {
    fn render(&mut self, frame: &mut Frame, stage: &WallpaperStage) {
        let progress = (stage.clock.clock / SPLIT_TIME).min(1.0);
        if progress >= 1.0 {
            return;
        }
        let (w, h) = frame.size;
        let (columns, bands) = ((h.ceil() as u32 + 2).max(2 * 4 + 2 * 32), (h / 16.0).ceil().max(1.0) as u32);
        let (cols, band_f) = (columns as f32, bands as f32);
        if self.tear_tex.is_none() || self.tear_size != (w, h) {
            let tex = frame.gpu.layer_f32(columns, 2);
            fx_set!(self.tear_pass.set_rect(0.0, 0.0, cols, 2.0), "resolution" => (w, h), "columns" => cols);
            frame.draw_into(&tex, (cols, 2.0), &mut [&mut self.tear_pass]);
            (self.tear_tex, self.tear_size) = (Some(tex), (w, h));
        }
        let split = ((progress - 0.16) / 0.84).clamp(0.0, 1.0);
        if split > 0.0 && split < 0.32 {
            if self.embers_tex.as_ref().is_none_or(|t| t.width != bands) {
                self.embers_tex = Some(frame.gpu.layer_f32(bands, 16));
            }
            if let (Some(embers), Some(tear)) = (&self.embers_tex, &self.tear_tex) {
                fx_set!(self.embers_pass.set_texture("tear", tear, false).set_rect(0.0, 0.0, band_f, 16.0),
                    "s" => split as f32, "gap" => (w as f64 * 0.72 * split.powf(2.1)) as f32, "columns" => cols, "bands" => band_f);
                frame.draw_into(embers, (band_f, 16.0), &mut [&mut self.embers_pass]);
            }
        }
        if let Some(tear) = &self.tear_tex {
            self.item.set_texture("tear", tear, false);
        }
        if let Some(embers) = &self.embers_tex {
            self.item.set_texture("embers", embers, false);
        }
        fx_set!(self.item.set_texture("source", &self.outgoing, true).set_rect(0.0, 0.0, w, h),
            "resolution" => (w, h), "progress" => progress as f32, "columns" => cols, "bands" => band_f);
        frame.draw(&mut [&mut self.item]);
    }
}

pub fn wallpaper_transition(p: &Palette, _width: f32, _height: f32, outgoing: Texture, _incoming: &Rc<Texture>, clock: EffectClock) -> impl Effect + use<> {
    let seed = random() as f32;
    let body = RelampagoWallpaper {
        outgoing,
        tear_size: (0.0, 0.0),
        tear_tex: None,
        tear_pass: ShaderItem::new("relampago/WallpaperTransition.tear.frag").blending(false).with("seed", seed),
        embers_tex: None,
        embers_pass: ShaderItem::new("relampago/WallpaperTransition.embers.frag").blending(false),
        item: fx_with!(ShaderItem::new("relampago/WallpaperTransition.frag"),
            "seed" => seed, "cCore" => core(p), "cGlow" => p.yellow, "cEdge" => p.peach, "cPaint" => p.accent, "cRubber" => p.crust),
    };
    Wallpaper::new(SPLIT_TIME, clock, body)
}
