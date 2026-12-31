//! Fire theme effects: charcoal-and-flame clock face, glowing ember knob, fire/spark/smoke
//! interactions, quarter-resolution fluid flame simulation, burn-front launcher transition,
//! and burning-spread wallpaper transition.
use std::{f64::consts::TAU, rc::Rc};

use crate::themes::fx::{
    Copy, Look, Rect, Shader,
    clock::EffectClock,
    gpu::{Sampler, Texture},
    knob::{Hand, KnobEffect, SimpleKnob, Thumb, Trail},
    particles::{Particle, Particles, Spawn},
    random, rnd,
    shader::{lighter, mix, params, shaders},
    stage::{Animated, Hands, LauncherBody, LauncherStage, Owed, ParticlesOnly, WallpaperBody, WallpaperStage, switch_thumb},
    target::{Frame, InteractionEffect},
};

shaders! {
    // A flame's colors, from its white-hot heart out.
    colors(theme) {
        core = lighter(mix(theme.yellow, theme.text, 0.35), 1.25);
        mid = lighter(mix(theme.yellow, theme.peach, 0.42), 1.05);
        outer = mix(theme.red, theme.peach, 0.2);
        edge = mix(theme.red, theme.crust, 0.35);
    }

    Clock: Hands = "Clock.frag" {}
    Knob: Thumb = "Knob.frag" {}
    /// Tongues of flame, sparks, smoke, embers and flashes.
    Bit[many]: Particle = "Bits.frag" { alpha: f32 }
    Simulate: Burning = "Simulate.frag" {
        /// The flames as the last step left them.
        state: Sampler,
        /// The step's own time, and how long it is.
        now: f32,
        dt: f32,
        /// How far the burn came since the last step.
        burn_step: f32,
        /// The field's left edge on the frame.
        left: f32,
    }
    Flames = "Flames.frag" {
        state: Sampler,
        /// Keeps them outside the panel.
        clip: bool,
    }
    Glow = "Glow.frag" { reach: f32, strength: f32 }
    Ignite = "Ignite.frag" { age: f32, ignite: f32 }
    Burn = "Burn.frag" {
        source: Sampler,
        reveal_origin: (f32, f32),
        reveal_r: f32,
        burn_origin: (f32, f32),
        burn_r: f32,
        /// Whether what burned away is coming back.
        refill: bool,
        fade: f32,
        /// The wallpaper's: a larger burn, which leaves soot behind.
        soot: bool,
    }
}

/// The flames are worked out for every fourth pixel.
const FIELD_SCALE: f64 = 4.0;

params! {
    /// What feeds the flames.
    Burning {
        /// The fuel along the panel's top rim.
        emit: f32,
        /// The fuel where the burn has got to.
        front_fuel: f32,
        /// Where the burn started, and how far it has come.
        origin: (f32, f32),
        burn_r: f32,
        /// How far behind the burn the flames die out, or 0.
        trail: f32,
        /// The launcher's: flames before and behind, which leave the panel clear.
        layered: bool,
        sparse: f32,
        /// Whether the rim lights only as the burn comes to it.
        kindle: bool,
        douse: f32,
    }
}

pub fn knob(hand: &Hand) -> impl KnobEffect + use<> {
    let bounds = |h: &Hand| {
        if let Some(switch) = h.switch_area {
            return switch.grown(h.size * 0.9);
        }
        // The track burns behind it.
        let r = (h.travel + h.size / 2.0 + 2.0).max(h.size);
        Rect::new(h.size / 2.0 - r, h.size / 2.0 - h.size * 2.4, r + h.size, h.size * 3.4)
    };
    SimpleKnob::new::<Knob>(hand, bounds).animated().dims_over(0.2).trailed(Trail::Linear(Animated::new(hand.travel, 0.14)))
}

// ── Interactions ──

const TONGUE: f64 = 0.0;
const SPARK: f64 = 1.0;
const SMOKE: f64 = 2.0;
const EMBER: f64 = 3.0;
const FLASH: f64 = 4.0;

impl ParticlesOnly<Bit, Owed> {
    fn spark(&mut self, x: f64, y: f64, vx: f64, vy: f64) {
        self.bits.emit(SPARK, Spawn::at(x, y, rnd(0.35, 0.6), 12.0).vel(vx, vy).gravity(380.0).orient().z(2.0));
    }

    fn smoke(&mut self, x: f64, y: f64, vx: f64, alpha: f32) {
        self.bits.emit_as(SMOKE, Spawn::at(x, y, rnd(0.6, 0.8), 20.0).vel(vx, -rnd(30.0, 50.0)).drag(2.0), Bit { alpha });
    }

    fn flash(&mut self, x: f64, y: f64, size: f64, life: f64, alpha: f32) {
        self.bits.emit_as(FLASH, Spawn::at(x, y, life, size).z(2.0), Bit { alpha });
    }
}

impl InteractionEffect for ParticlesOnly<Bit, Owed> {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        let (x, y, dx) = (at.0 as f64, at.1 as f64, dx as f64);
        let back = if dx > 0.0 { -1.0 } else { 1.0 };
        let flames = self.state.drain(dx.abs(), 48.0, 9.0);
        for i in 0..flames {
            let rem = self.state.0 + (flames - 1 - i) as f64 * 9.0;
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
        let p = Spawn::at(x + rnd(-1.5, 1.5), y - size * 0.28, rnd(0.3, 0.4), size).vel(0.0, -rnd(5.0, 15.0)).delay(0.02).z(1.0);
        self.bits.emit_as(TONGUE, p, Bit { alpha: 0.5 });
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

pub fn interactions(look: Look, clock: EffectClock) -> impl InteractionEffect {
    ParticlesOnly::<Bit, Owed>::new(look, Particles::new(Bit { alpha: 1.0 }, clock).with_capacity(128))
}

// ── The flames, simulated at a quarter of the frame's resolution ──

#[derive(Default)]
struct Fire {
    stepped_time: f64,
    stepped_burn_r: f64,
    pending: Option<(f64, f64)>,
    /// The part of the frame they fill, the flames, and a layer for the next step's.
    field: Option<(Rect, [Texture; 2])>,
}

impl Fire {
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

    /// Runs the steps taken since the last frame.
    fn simulate(&mut self, frame: &Frame, now: f64, area: Rect, burning: Burning) {
        let texels = |length: f32| (length as f64 / FIELD_SCALE).round().max(1.0) as u32;
        let (w, h) = (texels(area.w), texels(area.h));
        let mut states = match self.field.take() {
            Some((_, states)) if (states[0].width, states[0].height) == (w, h) => states,
            old => {
                let states = [(); 2].map(|()| frame.gpu.layer(w, h, true));
                let blank = frame.layer(&states[0], (w as f32, h as f32));
                // Both launcher widths use the same grid. Keep the
                // overlapping plume at its screen position when the picker opens.
                if let Some((was, [old, _])) = old.filter(|_| burning.layered) {
                    blank.replace(Copy { source: old.nearest() }.at(Rect::new(
                        (was.x - area.x) / FIELD_SCALE as f32,
                        0.0,
                        old.width as f32,
                        old.height as f32,
                    )));
                }
                states
            }
        };
        if let Some((dt, burn_step)) = self.pending.take() {
            // A long frame can carry the plume farther than the fuel bed is
            // thick, leaving a gap. Substep the steady rim, up to three passes.
            let steps = if burning.layered && burning.front_fuel == 0.0 { (dt * 30.0).ceil() as u32 } else { 1 };
            let dt = dt / f64::from(steps);
            for i in (0..steps).rev() {
                let now = (now - f64::from(i) * dt) as f32;
                let step = Simulate { state: states[0].smooth(), now, dt: dt as f32, burn_step: burn_step as f32, left: area.x };
                frame.layer(&states[1], (area.w, area.h)).replace(step.with(burning, Rect::new(0.0, 0.0, area.w, area.h)));
                states.swap(0, 1);
            }
        }
        self.field = Some((area, states));
    }

    fn draw(&self, frame: &Frame, clip: bool) {
        if let Some((area, [state, _])) = &self.field {
            frame.draw(Flames { state: state.smooth(), clip }.at(*area));
        }
    }
}

// ── Launcher transition ──

const IGNITE_TIME: f64 = 0.065;
const SWEEP_TIME: f64 = 0.50;
const BURN_TIME: f64 = 0.40;
const TAIL_TIME: f64 = 0.35;
const EMBER_RATE: f64 = 14.0;
const EMBER_SIZE: f32 = 390.0;

fn reveal_origin(pr: Rect) -> (f32, f32) {
    (pr.x + pr.w * 0.18, pr.y + pr.h * 0.012)
}
fn burn_origin(pr: Rect) -> (f32, f32) {
    (pr.x + pr.w * 0.5, pr.y + pr.h * 0.55)
}
fn burn_dist(w: f64, h: f64, fx: f64, fy: f64, pad: f64) -> f64 {
    ((w * fx * 0.85).powi(2) + (h * fy * 1.15).powi(2)).sqrt() + pad
}

struct FireLauncher {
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
    radius: f32,
    fire: Fire,
    bits: Particles<Bit>,
}

impl FireLauncher {
    fn reveal_r(&self, pr: Rect) -> f64 {
        -30.0 + (1.0 - (1.0 - self.sweep).powf(2.3)) * (burn_dist(pr.w as f64, pr.h as f64, 0.82, 0.99, 90.0) + 30.0)
    }
    fn burn_r(&self, pr: Rect) -> f64 {
        -20.0 + self.burn.powf(1.3) * (burn_dist(pr.w as f64, pr.h as f64, 0.5, 0.55, 90.0) + 20.0)
    }
    fn simmering(&self, active: bool) -> f64 {
        if active && !self.refill { ((self.sweep - 0.5) / 0.5).clamp(0.0, 1.0) } else { 0.0 }
    }
    fn exiting(&self) -> bool {
        self.burn > 0.0 && !self.refill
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
        for _ in 0..self.embers_owed.drain(dt * EMBER_RATE * simmering, f64::INFINITY, 1.0) {
            let big = random() < 0.25;
            let (life, size) = (rnd(if big { 1.6 } else { 0.9 }, if big { 2.4 } else { 1.6 }), if big { rnd(15.0, 19.0) } else { rnd(10.0, 13.0) }.round());
            let p = Spawn::at(rx + rw * rnd(0.04, 0.96), ry - rnd(6.0, 18.0), life, size)
                .vel(rnd(-18.0, 18.0), -rnd(30.0, if big { 60.0 } else { 110.0 }))
                .gravity(-rnd(10.0, 50.0))
                .drag(0.6)
                .z(1.0);
            self.bits.emit(EMBER, p);
        }
        self.next_smoke -= dt;
        if self.next_smoke <= 0.0 {
            self.next_smoke = rnd(2.5, 5.0);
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
        self.phase_start = stage.clock.clock;
        if !active {
            self.closed_once = true;
        }
        if active && self.burn > 0.0 && !self.refill {
            (self.refill, self.sweep, self.spark_pending) = (true, 0.0, false);
        }
    }

    fn advance(&mut self, real_dt: f64, stage: &mut LauncherStage, pr: Rect) {
        let prev_sim = stage.clock.sim_time;
        let dt = stage.clock.advance(real_dt);
        if dt <= 0.0 || stage.exit_done {
            return;
        }
        if stage.clock.sim_time != prev_sim {
            self.fire.step(stage.clock.sim_time, self.flames_burn_r(pr));
        }
        self.glow += (self.simmering(stage.active) - self.glow) * (dt * 5.0).min(1.0);
        let fuel_target = if stage.active && !self.refill && self.sweep > 0.0 { 1.0 } else { 0.0 };
        self.fuel = if fuel_target > self.fuel { (self.fuel + dt / 0.16).min(1.0) } else { (self.fuel - dt / 0.3).max(0.0) };
        if stage.active {
            if !(self.spark_pending && stage.clock.clock - self.phase_start < IGNITE_TIME) {
                if self.spark_pending {
                    self.ignite(pr);
                    self.spark_pending = false;
                }
                self.sweep = (self.sweep + dt / SWEEP_TIME).min(1.0);
                self.simmer_bits(dt, pr, stage.active);
                if self.refill && self.sweep >= 1.0 {
                    (self.refill, self.burn) = (false, 0.0);
                }
            }
        } else if self.refill {
            self.sweep = (self.sweep - 1.6 * dt / SWEEP_TIME).max(0.0);
            self.phase_start = stage.clock.clock;
            if self.sweep <= 0.0 {
                (self.refill, self.sweep) = (false, 1.0);
            }
        } else if self.burn < 1.0 {
            self.burn = (self.burn + dt / BURN_TIME).min(1.0);
            self.phase_start = stage.clock.clock;
        } else if stage.clock.clock - self.phase_start >= TAIL_TIME {
            stage.exit_done = true;
            (stage.enter, stage.leave) = (self.sweep, self.burn);
            return;
        }
        (stage.enter, stage.leave) = (self.sweep, self.burn);
        self.bits.advance(real_dt);
    }

    fn render(&mut self, frame: &Frame, stage: &LauncherStage, panel: Option<&Texture>, pr: Rect) {
        let left = ((pr.x as f64 - 200.0) / FIELD_SCALE).floor() * FIELD_SCALE;
        let width = ((pr.x as f64 + pr.w as f64 + 200.0) / FIELD_SCALE).ceil() * FIELD_SCALE - left;
        let exiting = self.exiting();
        let sweeping = (self.sweep > 0.0 && self.sweep < 1.0) || (exiting && self.burn < 1.0);
        let fuel = self.fuel as f32;
        let burning = Burning {
            emit: if exiting { f32::from(fuel > 0.0) } else { fuel },
            front_fuel: f32::from(sweeping),
            origin: if exiting { burn_origin(pr) } else { reveal_origin(pr) },
            burn_r: self.flames_burn_r(pr) as f32,
            trail: if exiting { 64.0 } else { 0.0 },
            layered: true,
            sparse: f32::from(exiting),
            kindle: !exiting,
            douse: if exiting { 1.0 - fuel } else { 0.0 },
        };
        self.fire.simulate(frame, stage.clock.sim_time, Rect::new(left as f32, 0.0, width as f32, frame.size.1), burning);

        if self.glow > 0.005 {
            let (inset, reach) = (72.0, 148.0);
            let rim = Rect::new(pr.x - inset, pr.y - reach, pr.w + 2.0 * inset, reach + self.radius);
            frame.draw(Glow { reach, strength: self.glow as f32 }.at(rim));
        }
        self.fire.draw(frame, !sweeping);

        self.bits.opacity = if stage.active { 1.0 } else { (1.0 - self.burn * 2.5).max(0.0) } as f32;
        self.bits.render(frame);

        if let Some(panel) = panel.filter(|_| stage.capturing()) {
            let burn = Burn {
                source: panel.smooth(),
                reveal_origin: reveal_origin(pr),
                reveal_r: self.reveal_r(pr) as f32,
                burn_origin: burn_origin(pr),
                burn_r: if self.burn > 0.0 { self.burn_r(pr) as f32 } else { -1e5 },
                refill: self.refill,
                fade: if self.refill { (self.sweep * 3.0).min(1.0) as f32 } else { 0.0 },
                soot: false,
            };
            frame.draw(burn.at(pr));
        }
        let age = stage.clock.clock - self.phase_start;
        if stage.active && !self.closed_once && age < IGNITE_TIME + 0.3 {
            frame.draw(Ignite { age: age as f32, ignite: IGNITE_TIME as f32 }.at(Rect::about(reveal_origin(pr), EMBER_SIZE)));
        }
    }
}

pub fn launcher_transition(_: Rect, radius: f32, clock: EffectClock) -> (LauncherStage, impl LauncherBody) {
    let body = FireLauncher {
        phase_start: 0.0,
        spark_pending: true,
        closed_once: false,
        embers_owed: Owed::default(),
        next_smoke: 1.2,
        glow: 0.0,
        fuel: 0.0,
        sweep: 0.0,
        burn: 0.0,
        refill: false,
        radius,
        fire: Fire { stepped_burn_r: -1.0, ..Fire::default() },
        bits: Particles::new(Bit { alpha: 1.0 }, clock),
    };
    (LauncherStage::new(SWEEP_TIME, BURN_TIME, TAIL_TIME, clock), body)
}

// ── Wallpaper transition ──

const SPREAD_TIME: f64 = 1.6;
const WALLPAPER_DURATION: f64 = SPREAD_TIME + 0.45;

struct FireWallpaper {
    size: (f32, f32),
    embers_owed: Owed,
    outgoing: Texture,
    fire: Fire,
    embers: Particles<Bit>,
}

impl FireWallpaper {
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
        let (w, h) = (self.size.0 as f64, self.size.1 as f64);
        let (ox, oy) = (w * 0.5, h * 0.55);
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
    fn time(&self, clock: &EffectClock) -> f64 {
        clock.sim_time
    }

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
            self.fire.step(stage.clock.sim_time, self.burn_r(s));
        }
        if let Some(dt) = stepped
            && s < 1.0
        {
            self.shed_embers(dt, stage.clock.clock, s);
        }
        self.embers.advance(real_dt);
    }

    fn render(&mut self, frame: &Frame, stage: &WallpaperStage) {
        self.size = frame.size;
        let full = Rect::new(0.0, 0.0, self.size.0, self.size.1);
        let s = (stage.clock.clock / SPREAD_TIME).min(1.0);
        let (origin, burn_r) = (burn_origin(full), self.burn_r(s) as f32);
        let front_speed = s * (4.4 - 3.6 * s) * (self.max_radius() + 20.0) / SPREAD_TIME;
        let burning = Burning {
            emit: 0.0,
            front_fuel: (1.0 - 0.75 * ((s - 0.7) / 0.3).clamp(0.0, 1.0)) as f32,
            origin,
            burn_r,
            trail: (50.0 + 0.08 * front_speed) as f32,
            layered: false,
            sparse: 0.0,
            kindle: false,
            douse: 0.0,
        };
        self.fire.simulate(frame, stage.clock.sim_time, full, burning);
        if s < 1.0 {
            let source = self.outgoing.smooth();
            let burn = Burn { source, reveal_origin: origin, reveal_r: 1e5, burn_origin: origin, burn_r, refill: false, fade: 0.0, soot: true };
            frame.draw(burn.at(full));
        }
        self.fire.draw(frame, false);
        self.embers.render(frame);
    }
}

pub fn wallpaper_transition(size: (f32, f32), outgoing: Texture, _: &Rc<Texture>, clock: EffectClock) -> (WallpaperStage, impl WallpaperBody + use<>) {
    let body = FireWallpaper {
        size,
        embers_owed: Owed::default(),
        outgoing,
        fire: Fire { stepped_burn_r: -1.0, ..Fire::default() },
        embers: Particles::new(Bit { alpha: 1.0 }, clock).with_capacity(96),
    };
    (WallpaperStage::new(WALLPAPER_DURATION, clock), body)
}
