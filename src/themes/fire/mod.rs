//! Fire theme effects: charcoal-and-flame clock face, glowing ember knob, fire/spark/smoke
//! interactions, quarter-resolution fluid flame simulation, burn-front launcher transition,
//! and burning-spread wallpaper transition.
use std::{f64::consts::TAU, rc::Rc};

use crate::{
    fx_set, fx_with,
    themes::fx::{
        clock::EffectClock,
        gpu::Texture,
        item::{Rect, ShaderItem, Value},
        knob::{Hand, KnobEffect, KnobTrail, SimpleKnob},
        palette::{Color, Palette, mix},
        particles::{Particles, Spawn},
        random, rnd,
        stage::{Face, Launcher, LauncherBody, LauncherStage, Owed, ParticlesOnly, Wallpaper, WallpaperBody, WallpaperStage, switch_thumb},
        target::{Effect, Frame, InteractionEffect, LauncherEffect},
    },
};

macro_rules! color_fns {
    ($t:ident; $($name:ident => $expr:expr),+ $(,)?) => { $(fn $name($t: &Palette) -> Color { $expr })+ };
}
color_fns! { t;
    core => mix(t.accent, t.text, 0.2).lighter(1.5), mid => mix(t.accent, t.peach, 0.35).lighter(1.05),
    outer => mix(t.error, t.peach, 0.2), edge => mix(t.error, t.crust, 0.35), scorch => mix(t.crust, t.peach, 0.3),
}
fn charred(t: &Palette, deep: bool) -> Color {
    mix(t.crust, t.error, if deep { 0.1 } else { 0.2 })
}

fn particle_props(p: &Palette) -> Vec<(&'static str, Value)> {
    vec![
        ("alpha", 1.0f32.into()),
        ("cCore", core(p).into()),
        ("cMid", mid(p).into()),
        ("cOuter", outer(p).into()),
        ("cEdge", edge(p).into()),
        ("cSmoke", p.overlay.into()),
        ("cGlint", p.text.into()),
    ]
}

// ── Clock face & Knob ──

pub fn clock_face(p: &Palette, x: f32, y: f32, size: f32) -> Face {
    Face::new(
        "fire/Clock.frag",
        [
            ("cCoal", p.crust),
            ("cAsh", p.mantle),
            ("cIron", p.card_hover),
            ("cRim", p.surface2),
            ("cCore", core(p)),
            ("cMid", mid(p)),
            ("cOuter", outer(p)),
            ("cEdge", edge(p)),
        ],
        x,
        y,
        size,
    )
}

pub fn knob(p: &Palette, hand: &Hand) -> impl KnobEffect + use<> {
    SimpleKnob::new(
        "fire/Knob.frag",
        [("cCore", core(p)), ("cMid", mid(p)), ("cOuter", outer(p)), ("cEdge", edge(p)), ("cCoal", p.crust), ("cAsh", p.subtext)],
        hand,
        true,
        None,
        KnobTrail::linear(hand.travel, 0.14, "lean", -12.0),
        0.5,
        |h| (Rect::new(-h.size / 2.0, h.size / 2.0 - h.size * 2.4, h.size * 2.0, h.size * 3.4), Some((0.0, h.size * 0.7)), None),
    )
}

// ── Interactions ──

const TONGUE: f64 = 0.0;
const SPARK: f64 = 1.0;
const SMOKE: f64 = 2.0;
const STREAK: f64 = 3.0;
const EMBER: f64 = 4.0;
const FLASH: f64 = 5.0;

#[derive(Default)]
struct FireOwed {
    streak: Owed,
    flame: Owed,
}

impl ParticlesOnly<FireOwed> {
    fn spark(&mut self, x: f64, y: f64, vx: f64, vy: f64) {
        self.bits.emit(SPARK, Spawn::at(x, y, rnd(0.35, 0.6), 12.0).vel(vx, vy).gravity(380.0).orient().z(2.0));
    }

    fn smoke(&mut self, x: f64, y: f64, vx: f64, alpha: f32) {
        self.bits.emit(SMOKE, Spawn::at(x, y, rnd(0.6, 0.8), 20.0).vel(vx, -rnd(30.0, 50.0)).drag(2.0).prop("alpha", alpha));
    }

    fn flash(&mut self, x: f64, y: f64, size: f64, life: f64, alpha: f32) {
        self.bits.emit(FLASH, Spawn::at(x, y, life, size).z(2.0).prop("alpha", alpha));
    }
}

impl InteractionEffect for ParticlesOnly<FireOwed> {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        let (x, y, dx) = (at.0 as f64, at.1 as f64, dx as f64);
        let back = if dx > 0.0 { -1.0 } else { 1.0 };
        let streaks = self.state.streak.drain(dx.abs(), 48.0, 8.0);
        for i in 0..streaks {
            let rem = self.state.streak.0 + (streaks - 1 - i) as f64 * 8.0;
            self.bits.emit(STREAK, Spawn::at(x + back * (rem + 4.0), y, rnd(0.55, 0.7), 18.0));
        }
        let flames = self.state.flame.drain(dx.abs(), 48.0, 9.0);
        for i in 0..flames {
            let rem = self.state.flame.0 + (flames - 1 - i) as f64 * 9.0;
            let (fx, size) = (x + back * (rem + rnd(4.0, 9.0)), rnd(13.0, 24.0).round());
            self.bits.emit(TONGUE, Spawn::at(fx, y - size * 0.28, rnd(0.4, 0.7), size).z(1.0));
            if random() < 0.2 {
                self.spark(x + back * 6.0, y - 4.0, back * rnd(30.0, 110.0) + rnd(-30.0, 30.0), -rnd(140.0, 280.0));
            }
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        for _ in 0..5 {
            self.spark(x, y - 3.0, rnd(-110.0, 110.0), -rnd(170.0, 320.0));
        }
        self.bits.emit(TONGUE, Spawn::at(x, y - 3.0, rnd(0.3, 0.6), 22.0).vel(0.0, -rnd(10.0, 70.0)).gravity(-rnd(90.0, 220.0)).drag(2.0).z(1.0));
    }

    fn pick(&mut self, _area: Rect, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        self.flash(x, y, 16.0, 0.14, 0.45);
        let size = rnd(17.0, 21.0).round();
        let p = Spawn::at(x + rnd(-1.5, 1.5), y - size * 0.28, rnd(0.3, 0.4), size).vel(0.0, -rnd(5.0, 15.0)).delay(0.02).z(1.0).prop("alpha", 0.5f32);
        self.bits.emit(TONGUE, p);
        for j in 0..5 {
            let p = Spawn::at(x + rnd(-5.0, 5.0), y - rnd(2.0, 6.0), rnd(0.6, 0.9), rnd(8.0, 11.0).round())
                .vel(rnd(-55.0, 55.0), -rnd(110.0, 170.0))
                .gravity(-rnd(20.0, 60.0))
                .drag(1.4)
                .delay(0.04 + j as f64 * 0.05)
                .z(2.0);
            self.bits.emit(EMBER, p);
        }
        self.smoke(x, y - 22.0, rnd(-8.0, 8.0), 0.7);
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        let (x, cy) = switch_thumb(area, on);
        if !on {
            self.smoke(x - 4.0, cy - 6.0, -15.0, 1.0);
            return self.smoke(x + 4.0, cy - 10.0, 15.0, 1.0);
        }
        let scale = 0.7f64;
        self.flash(x, cy, (26.0 * scale).round(), 0.2, 1.0);
        for (i, (size, offset)) in [(28.0, 0.0), (21.0, -7.0), (18.0, 7.0)].into_iter().enumerate() {
            let (size, fx) = ((size * scale).round(), x + (offset + rnd(-2.0, 2.0)) * scale);
            self.bits.emit(TONGUE, Spawn::at(fx, cy - size * 0.28, rnd(0.45, 0.65), size).vel(0.0, -rnd(5.0, 15.0)).delay(0.03 + i as f64 * 0.04).z(1.0));
        }
        for j in 0..3 {
            let p = Spawn::at(x + rnd(-8.0, 8.0) * scale, cy - rnd(2.0, 10.0) * scale, rnd(0.6, 1.0), rnd(9.0, 13.0).round())
                .vel(rnd(-25.0, 25.0), -rnd(40.0, 90.0))
                .gravity(-rnd(40.0, 90.0))
                .drag(1.2)
                .delay(0.08 + j as f64 * 0.06)
                .z(2.0);
            self.bits.emit(EMBER, p);
        }
    }
}

pub fn interactions(p: &Palette, clock: EffectClock) -> impl InteractionEffect + use<> {
    ParticlesOnly::<FireOwed>::new(Particles::new("fire/Interactions.frag", particle_props(p), clock).with_capacity(128))
}

// ── Quarter-resolution ping-pong flame simulation ──

#[derive(Default)]
struct FlamesParams {
    rect: Rect,
    time: f64,
    emit: f64,
    front_fuel: f64,
    panel_rect: Rect,
    radius: f32,
    origin: (f64, f64),
    burn_r: f64,
    field_scale: f32,
    clear_behind: bool,
    trail: f32,
    layered: bool,
    sparse: f32,
    kindle: bool,
    douse: f64,
}

struct Flames {
    stepped_time: f64,
    stepped_burn_r: f64,
    pending: Option<(f64, f64)>,
    states: Option<[Texture; 2]>,
    current: usize,
    sim_pass: ShaderItem,
    item: ShaderItem,
}

impl Flames {
    fn new(t: &Palette) -> Flames {
        let (c_core, c_mid, c_outer, c_edge) = (core(t), mid(t), outer(t), edge(t));
        Flames {
            stepped_time: 0.0,
            stepped_burn_r: -1.0,
            pending: None,
            states: None,
            current: 0,
            sim_pass: ShaderItem::new("fire/Flames.sim.frag").blending(false),
            item: fx_with!(ShaderItem::new("fire/Flames.frag"),
                "cCore" => c_core, "cMid" => c_mid, "cOuter" => c_outer, "cEdge" => c_edge,
                "cBack" => mix(c_edge, c_outer, 0.3), "cBackHot" => mix(c_outer, c_mid, 0.3)),
        }
    }

    fn step(&mut self, time: f64, burn_r: f64) {
        let dt = (time - self.stepped_time).min(0.1);
        if dt <= 0.0 {
            return;
        }
        let burn_step = (burn_r - self.stepped_burn_r).clamp(0.0, 150.0);
        (self.stepped_time, self.stepped_burn_r) = (time, burn_r);
        let (acc_dt, acc_burn) = self.pending.unwrap_or((0.0, 0.0));
        self.pending = Some(((acc_dt + dt).min(0.1), (acc_burn + burn_step).clamp(0.0, 150.0)));
    }

    fn prepare(&mut self, frame: &mut Frame, p: &FlamesParams) {
        self.item.set_box(p.rect);
        self.item.visible = p.rect.w > 0.0 && p.rect.h > 0.0;
        if !self.item.visible {
            return;
        }
        let (sw, sh) = ((p.rect.w as f64 / 4.0).round().max(1.0) as u32, (p.rect.h as f64 / 4.0).round().max(1.0) as u32);
        let size = (sw as f32, sh as f32);
        if self.states.as_ref().is_none_or(|s| (s[0].width, s[0].height) != (sw, sh)) {
            let (a, b) = (frame.gpu.layer(sw, sh, true), frame.gpu.layer(sw, sh, true));
            frame.draw_into(&a, size, &mut []);
            frame.draw_into(&b, size, &mut []);
            (self.states, self.current) = (Some([a, b]), 0);
        }
        if let Some((dt, burn_step)) = self.pending.take() {
            let write = 1 - self.current;
            if let Some(states) = &self.states {
                fx_set!(self.sim_pass.set_rect(0.0, 0.0, size.0, size.1).set_texture("state", &states[self.current], true),
                    "time" => p.time as f32, "dt" => dt as f32, "emit" => p.emit as f32, "frontFuel" => p.front_fuel as f32,
                    "offset" => (p.rect.x, p.rect.y), "resolution" => (p.rect.w, p.rect.h), "panel" => p.panel_rect, "radius" => p.radius,
                    "origin" => (p.origin.0 as f32, p.origin.1 as f32), "burnR" => p.burn_r as f32, "burnStep" => burn_step as f32,
                    "fieldScale" => p.field_scale, "clearBehind" => p.clear_behind, "trail" => p.trail, "layered" => p.layered,
                    "sparse" => p.sparse, "kindle" => p.kindle, "douse" => p.douse as f32);
                frame.draw_into(&states[write], size, &mut [&mut self.sim_pass]);
            }
            self.current = write;
        }
        if let Some(states) = &self.states {
            self.item.set_texture("state", &states[self.current], true);
        }
        fx_set!(self.item, "time" => p.time as f32, "offset" => (p.rect.x, p.rect.y), "resolution" => (p.rect.w, p.rect.h));
    }
}

// ── Launcher transition ──

const IGNITE_TIME: f64 = 0.065;
const SWEEP_TIME: f64 = 0.50;
const BURN_TIME: f64 = 0.40;
const TAIL_TIME: f64 = 0.35;
const EMBER_RATE: f64 = 14.0;
const EMBER_SIZE: f32 = 390.0;

fn reveal_origin(pr: Rect) -> (f64, f64) {
    (pr.x as f64 + pr.w as f64 * 0.18, pr.y as f64 + pr.h as f64 * 0.012)
}
fn burn_origin(pr: Rect) -> (f64, f64) {
    (pr.x as f64 + pr.w as f64 * 0.5, pr.y as f64 + pr.h as f64 * 0.55)
}
fn burn_dist(w: f64, h: f64, fx: f64, fy: f64, pad: f64) -> f64 {
    ((w * fx * 0.85).powi(2) + (h * fy * 1.15).powi(2)).sqrt() + pad
}

#[derive(Default)]
struct FireLauncherState {
    phase_start: f64,
    spark_pending: bool,
    closed_once: bool,
    embers_owed: Owed,
    next_smoke: f64,
    glow: f64,
    fuel: f64,
    sweep: f64,
    burn: f64,
    refill: bool,
}

struct FireLauncher {
    s: FireLauncherState,
    glow_item: ShaderItem,
    flames: Flames,
    bits: Particles,
    burn_item: ShaderItem,
    ember_item: ShaderItem,
}

impl FireLauncher {
    fn reveal_r(&self, pr: Rect) -> f64 {
        -30.0 + (1.0 - (1.0 - self.s.sweep).powf(2.3)) * (burn_dist(pr.w as f64, pr.h as f64, 0.82, 0.99, 90.0) + 30.0)
    }
    fn burn_r(&self, pr: Rect) -> f64 {
        -20.0 + self.s.burn.powf(1.3) * (burn_dist(pr.w as f64, pr.h as f64, 0.5, 0.55, 90.0) + 20.0)
    }
    fn simmering(&self, active: bool) -> f64 {
        if active && !self.s.refill { ((self.s.sweep - 0.5) / 0.5).clamp(0.0, 1.0) } else { 0.0 }
    }
    fn exiting(&self) -> bool {
        self.s.burn > 0.0 && !self.s.refill
    }
    fn flames_burn_r(&self, pr: Rect) -> f64 {
        if self.exiting() { self.burn_r(pr) } else { self.reveal_r(pr) }
    }

    // The opening throws a single fan of sparks ahead of the slower, rising embers.
    // Stagger the sources along the rim as the burn reaches them.
    fn ignite(&mut self, pr: Rect) {
        let count = (pr.w / 14.0).clamp(18.0, 56.0) as usize;
        for i in 0..count {
            let x = (i as f64 + random()) / count as f64;
            let spread = x - 0.18;
            let spark = Spawn::at(pr.x as f64 + x * pr.w as f64, pr.y as f64 - 4.0, rnd(0.38, 0.70), rnd(12.0, 22.0))
                .vel(spread * 310.0 + rnd(-135.0, 100.0), -rnd(235.0, 545.0))
                .gravity(490.0)
                .drag(0.65)
                .delay(spread.abs() * 0.29 + rnd(0.0, 0.11))
                .orient()
                .z(2.0);
            self.bits.emit(SPARK, spark);
        }
    }

    fn simmer_bits(&mut self, dt: f64, pr: Rect, active: bool) {
        let simmering = self.simmering(active);
        if simmering <= 0.0 {
            return;
        }
        let (rx, ry, rw) = (pr.x as f64, pr.y as f64, pr.w as f64);
        for _ in 0..self.s.embers_owed.drain(dt * EMBER_RATE * simmering, f64::INFINITY, 1.0) {
            let big = random() < 0.25;
            let (life, size) = (rnd(if big { 1.6 } else { 0.9 }, if big { 2.4 } else { 1.6 }), if big { rnd(15.0, 19.0) } else { rnd(10.0, 13.0) }.round());
            let p = Spawn::at(rx + rw * rnd(0.04, 0.96), ry - rnd(6.0, 18.0), life, size)
                .vel(rnd(-18.0, 18.0), -rnd(30.0, if big { 60.0 } else { 110.0 }))
                .gravity(-rnd(10.0, 50.0))
                .drag(0.6)
                .z(1.0);
            self.bits.emit(EMBER, p);
        }
        self.s.next_smoke -= dt;
        if self.s.next_smoke <= 0.0 {
            self.s.next_smoke = rnd(2.5, 5.0);
            let (x, drift) = (rx + rw * rnd(0.15, 0.85), rnd(-14.0, 14.0));
            for i in 0..3 {
                let fi = i as f64;
                let p = Spawn::at(x + drift * fi * 0.4, ry - 20.0 - fi * 6.0, rnd(1.4, 1.9), (30.0 + 10.0 * fi).round())
                    .vel(drift + rnd(-6.0, 6.0), -rnd(24.0, 36.0))
                    .drag(0.4)
                    .delay(fi * 0.22);
                self.bits.emit(SMOKE, p);
            }
        }
    }
}

impl LauncherBody for FireLauncher {
    fn set_frame_rate(&mut self, fps: u32) {
        self.bits.set_frame_rate(fps);
    }

    fn on_active(&mut self, active: bool, stage: &LauncherStage, _rect: Rect) {
        self.s.phase_start = stage.clock.clock;
        if !active {
            self.s.closed_once = true;
        }
        if active && self.s.burn > 0.0 && !self.s.refill {
            (self.s.refill, self.s.sweep, self.s.spark_pending) = (true, 0.0, false);
        }
    }

    fn advance(&mut self, real_dt: f64, stage: &mut LauncherStage, pr: Rect) {
        let prev_sim = stage.clock.sim_time;
        let dt = stage.clock.advance(real_dt);
        if dt <= 0.0 || stage.exit_done {
            return;
        }
        if stage.clock.sim_time != prev_sim {
            self.flames.step(stage.clock.sim_time, self.flames_burn_r(pr));
        }
        self.s.glow += (self.simmering(stage.active) - self.s.glow) * (dt * 5.0).min(1.0);
        let fuel_target = if stage.active && !self.s.refill && self.s.sweep > 0.0 { 1.0 } else { 0.0 };
        self.s.fuel = if fuel_target > self.s.fuel { (self.s.fuel + dt / 0.16).min(1.0) } else { (self.s.fuel - dt / 0.3).max(0.0) };
        if stage.active {
            if !(self.s.spark_pending && stage.clock.clock - self.s.phase_start < IGNITE_TIME) {
                if self.s.spark_pending {
                    self.ignite(pr);
                    self.s.spark_pending = false;
                }
                self.s.sweep = (self.s.sweep + dt / SWEEP_TIME).min(1.0);
                self.simmer_bits(dt, pr, stage.active);
                if self.s.refill && self.s.sweep >= 1.0 {
                    (self.s.refill, self.s.burn) = (false, 0.0);
                }
            }
        } else if self.s.refill {
            self.s.sweep = (self.s.sweep - 1.6 * dt / SWEEP_TIME).max(0.0);
            self.s.phase_start = stage.clock.clock;
            if self.s.sweep <= 0.0 {
                (self.s.refill, self.s.sweep) = (false, 1.0);
            }
        } else if self.s.burn < 1.0 {
            self.s.burn = (self.s.burn + dt / BURN_TIME).min(1.0);
            self.s.phase_start = stage.clock.clock;
        } else if stage.clock.clock - self.s.phase_start >= TAIL_TIME {
            stage.exit_done = true;
            (stage.enter, stage.leave) = (self.s.sweep, self.s.burn);
            return;
        }
        (stage.enter, stage.leave) = (self.s.sweep, self.s.burn);
        self.bits.advance(real_dt);
    }

    fn render(&mut self, frame: &mut Frame, stage: &LauncherStage, panel: Option<&Texture>, pr: Rect, radius: f32) {
        let (inset, reach) = (72.0f32, 148.0f32);
        let (gw, gh) = (pr.w + 2.0 * inset, reach + radius);
        self.glow_item.visible = self.s.glow > 0.005;
        fx_set!(self.glow_item.set_rect(pr.x - inset, pr.y - reach, gw, gh),
            "resolution" => (gw, gh), "panel" => Rect::new(inset, reach, pr.w, pr.h), "radius" => radius,
            "reach" => reach, "time" => stage.clock.sim_time as f32, "strength" => self.s.glow as f32);

        let fx = ((pr.x as f64 - 200.0) / 4.0).floor() * 4.0;
        let fw = ((pr.x as f64 + pr.w as f64 + 200.0) / 4.0).ceil() * 4.0 - fx;
        let exiting = self.exiting();
        let params = FlamesParams {
            rect: Rect::new(fx as f32, 0.0, fw as f32, frame.size.1),
            time: stage.clock.sim_time,
            emit: if exiting { f64::from(self.s.fuel > 0.0) } else { self.s.fuel },
            front_fuel: f64::from((self.s.sweep > 0.0 && self.s.sweep < 1.0) || (exiting && self.s.burn < 1.0)),
            panel_rect: pr,
            radius,
            origin: if exiting { burn_origin(pr) } else { reveal_origin(pr) },
            burn_r: self.flames_burn_r(pr),
            field_scale: 1.0,
            clear_behind: true,
            trail: if exiting { 64.0 } else { 0.0 },
            layered: true,
            sparse: if exiting { 1.0 } else { 0.0 },
            kindle: !exiting,
            douse: if exiting { 1.0 - self.s.fuel } else { 0.0 },
        };
        self.flames.prepare(frame, &params);
        frame.draw(&mut [&mut self.glow_item, &mut self.flames.item]);

        self.bits.opacity = if stage.active { 1.0 } else { (1.0 - self.s.burn * 2.5).max(0.0) } as f32;
        self.bits.render(frame);

        let (rev_origin, brn_origin) = (reveal_origin(pr), burn_origin(pr));
        let (reveal_r, burn_r) = (self.reveal_r(pr) as f32, if self.s.burn > 0.0 { self.burn_r(pr) as f32 } else { -1e5f32 });
        self.burn_item.visible = stage.capturing() && panel.is_some();
        fx_set!(self.burn_item.set_source(panel).set_box(pr),
            "rect" => pr, "revealOrigin" => (rev_origin.0 as f32, rev_origin.1 as f32), "revealR" => reveal_r,
            "burnOrigin" => (brn_origin.0 as f32, brn_origin.1 as f32), "burnR" => burn_r,
            "refill" => self.s.refill, "fade" => if self.s.refill { (self.s.sweep * 3.0).min(1.0) as f32 } else { 0.0 });

        let phase_age = stage.clock.clock - self.s.phase_start;
        self.ember_item.visible = stage.active && !self.s.closed_once && phase_age < IGNITE_TIME + 0.3;
        self.ember_item
            .set_rect(rev_origin.0 as f32 - EMBER_SIZE / 2.0, rev_origin.1 as f32 - EMBER_SIZE / 2.0, EMBER_SIZE, EMBER_SIZE)
            .set("age", phase_age as f32);
        frame.draw(&mut [&mut self.burn_item, &mut self.ember_item]);
    }
}

pub fn launcher_transition(t: &Palette, rect: Rect, radius: f32, clock: EffectClock) -> impl LauncherEffect + use<> {
    Launcher::new(
        LauncherStage::new(SWEEP_TIME, BURN_TIME, TAIL_TIME, clock),
        rect,
        radius,
        FireLauncher {
            s: FireLauncherState { spark_pending: true, next_smoke: 1.2, ..FireLauncherState::default() },
            glow_item: ShaderItem::new("fire/LauncherTransition.glow.frag").with("cGlow", t.peach),
            flames: Flames::new(t),
            bits: Particles::new("fire/Interactions.frag", particle_props(t), clock),
            burn_item: fx_with!(ShaderItem::new("fire/Burn.frag"),
                "fieldScale" => 1.0f32, "soot" => 0.0f32, "cGlow" => t.peach, "cHot" => core(t), "cChar" => charred(t, false), "cScorch" => scorch(t)),
            ember_item: fx_with!(ShaderItem::new("fire/LauncherTransition.ember.frag"),
                "resolution" => (EMBER_SIZE, EMBER_SIZE), "ignite" => IGNITE_TIME as f32,
                "cCore" => core(t), "cMid" => mid(t), "cOuter" => outer(t), "cEdge" => edge(t), "cGlow" => t.peach),
        },
    )
}

// ── Wallpaper transition ──

const SPREAD_TIME: f64 = 1.6;
const WALLPAPER_DURATION: f64 = SPREAD_TIME + 0.45;
const FIELD_SCALE: f64 = 4.0;

struct FireWallpaper {
    size: (f32, f32),
    embers_owed: Owed,
    outgoing: Texture,
    burn_item: ShaderItem,
    flames: Flames,
    embers: Particles,
}

impl FireWallpaper {
    fn origin(&self) -> (f64, f64) {
        (self.size.0 as f64 * 0.5, self.size.1 as f64 * 0.55)
    }
    fn max_radius(&self) -> f64 {
        burn_dist(self.size.0 as f64, self.size.1 as f64, 0.5, 0.55, 55.0 * FIELD_SCALE + 20.0)
    }
    fn burn_r(&self, s: f64) -> f64 {
        -20.0 + s * s * (2.2 - 1.2 * s) * (self.max_radius() + 20.0)
    }
    fn shed_embers(&mut self, dt: f64, clock: f64, s: f64) {
        let (left, burn_r) = (WALLPAPER_DURATION - clock - 0.05, self.burn_r(s));
        if burn_r < 60.0 || left < 0.3 {
            return;
        }
        let ((ox, oy), (w, h)) = (self.origin(), (self.size.0 as f64, self.size.1 as f64));
        for _ in 0..self.embers_owed.drain(dt * (burn_r / 7.0).min(90.0), f64::INFINITY, 1.0) {
            let (a, r) = (random() * TAU, burn_r - rnd(70.0, 260.0));
            let (x, y) = (ox + a.cos() * r, oy + a.sin() * r);
            if r < 0.0 || x < 0.0 || x > w || y < 0.0 || y > h {
                continue;
            }
            let p = Spawn::at(x, y, left.min(rnd(0.8, 1.4)), rnd(30.0, 46.0).round())
                .vel(rnd(-30.0, 30.0), -rnd(60.0, 140.0))
                .gravity(-rnd(30.0, 80.0))
                .drag(0.8)
                .z(2.0);
            self.embers.emit(EMBER, p);
        }
    }
}

impl WallpaperBody for FireWallpaper {
    fn set_frame_rate(&mut self, fps: u32) {
        self.embers.set_frame_rate(fps);
    }

    fn advance(&mut self, real_dt: f64, stage: &mut WallpaperStage) {
        let prev_sim = stage.clock.sim_time;
        let stepped = stage.advance(real_dt);
        if stage.done {
            return;
        }
        let s = (stage.clock.clock / SPREAD_TIME).min(1.0);
        if stage.clock.sim_time != prev_sim {
            self.flames.step(stage.clock.sim_time, self.burn_r(s));
        }
        if let Some(dt) = stepped
            && s < 1.0
        {
            self.shed_embers(dt, stage.clock.clock, s);
        }
        self.embers.advance(real_dt);
    }

    fn render(&mut self, frame: &mut Frame, stage: &WallpaperStage) {
        self.size = frame.size;
        let (w, h) = self.size;
        let s = (stage.clock.clock / SPREAD_TIME).min(1.0);
        let (origin, burn_r, full) = (self.origin(), self.burn_r(s), Rect::new(0.0, 0.0, w, h));

        self.burn_item.visible = s < 1.0;
        let o = (origin.0 as f32, origin.1 as f32);
        fx_set!(self.burn_item.set_texture("source", &self.outgoing, true).set_box(full),
            "rect" => full, "revealOrigin" => o, "burnOrigin" => o, "burnR" => burn_r as f32);

        let front_speed = s * (4.4 - 3.6 * s) * (self.max_radius() + 20.0) / SPREAD_TIME;
        let params = FlamesParams {
            rect: full,
            time: stage.clock.sim_time,
            front_fuel: 1.0 - 0.75 * ((s - 0.7) / 0.3).clamp(0.0, 1.0),
            panel_rect: full,
            radius: 4.0,
            origin,
            burn_r,
            field_scale: FIELD_SCALE as f32,
            trail: (50.0 + 0.08 * front_speed) as f32,
            ..FlamesParams::default()
        };
        self.flames.prepare(frame, &params);
        frame.draw(&mut [&mut self.burn_item, &mut self.flames.item]);
        self.embers.render(frame);
    }
}

pub fn wallpaper_transition(t: &Palette, width: f32, height: f32, outgoing: Texture, _incoming: &Rc<Texture>, clock: EffectClock) -> impl Effect + use<> {
    let burn_item = fx_with!(ShaderItem::new("fire/Burn.frag"),
        "revealR" => 1e5f32, "refill" => 0.0f32, "fade" => 0.0f32, "fieldScale" => FIELD_SCALE as f32, "soot" => 1.0f32,
        "cGlow" => t.peach, "cHot" => core(t), "cChar" => charred(t, true), "cScorch" => scorch(t));
    Wallpaper::new(
        WALLPAPER_DURATION,
        clock,
        FireWallpaper {
            size: (width, height),
            embers_owed: Owed::default(),
            outgoing,
            burn_item,
            flames: Flames::new(t),
            embers: Particles::new("fire/Interactions.frag", particle_props(t), clock).with_capacity(96),
        },
    )
}
