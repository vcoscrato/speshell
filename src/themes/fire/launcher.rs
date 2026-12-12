//! fire/LauncherTransition.qml: an ember flares and throws sparks, a burning edge sweeps
//! the panel into view, and a low bed of flame simmers along its top while open, tongues
//! licking up out of it in front of a deeper row, embers drifting up off them, now and
//! then a curl of smoke, and their warm light on the air over the panel. Closing, the
//! simmer burns down into the edge while a hole burns through the middle of the panel and
//! spreads outward in tongues of flame until it is gone.
use crate::themes::fire::flames::{Flames, FlamesParams};
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::{Rect, ShaderItem, Value};
use crate::themes::fx::palette::{Color, Palette};
use crate::themes::fx::particles::{Particles, Spawn};
use crate::themes::fx::stage::PanelCapture;
use crate::themes::fx::target::{Effect, Frame, LauncherEffect};
use crate::themes::fx::{js_round, random};

// Choreography (seconds) and crown ember rate (per second).
const IGNITE_TIME: f64 = 0.22;
const SWEEP_TIME: f64 = 0.8;
const BURN_TIME: f64 = 0.55;
const TAIL_TIME: f64 = 0.35;
const EMBER_RATE: f64 = 9.0;
// What the crown throws off, as Interactions.frag's kinds; the smoke goes under the embers
// (z 0 and 1).
const SMOKE: f64 = 2.0;
const EMBER: f64 = 4.0;

pub struct LauncherTransition {
    pub panel_rect: Rect,
    pub panel_radius: f32,
    active: bool,
    clock: EffectClock,
    phase_start: f64,
    spark_pending: bool,
    exit_done: bool,
    closed_once: bool,
    embers_owed: f64,
    next_smoke: f64,
    glow: f64,
    fuel: f64,
    sweep: f64,
    burn: f64,
    refill: bool,
    c_core: Color,
    c_mid: Color,
    c_outer: Color,
    c_edge: Color,
    c_glow: Color,
    c_char: Color,
    c_scorch: Color,
    panel: PanelCapture,
    glow_item: ShaderItem,
    flames: Flames,
    bits: Particles,
    burn_item: ShaderItem,
    ember_item: ShaderItem,
}

impl LauncherTransition {
    /// Created when the launcher opens; call `set_active(true)` to play the entrance.
    /// `clock` carries the user's launcherTransitionSpeed and the power mode's frame rate.
    pub fn new(t: &Palette, panel_rect: Rect, panel_radius: f32, clock: EffectClock) -> LauncherTransition {
        // The embers' and smoke's Particle: Interactions.frag in the flames' colors.
        let props: Vec<(&'static str, Value)> = vec![
            ("alpha", 1.0f32.into()),
            ("cCore", super::core(t).into()),
            ("cMid", super::mid(t).into()),
            ("cOuter", super::outer(t).into()),
            ("cEdge", super::edge(t).into()),
            ("cSmoke", t.overlay.into()),
            ("cGlint", t.text.into()),
        ];
        LauncherTransition {
            panel_rect,
            panel_radius,
            active: false,
            clock,
            phase_start: 0.0,
            spark_pending: true,
            exit_done: false,
            closed_once: false,
            embers_owed: 0.0,
            next_smoke: 1.2,
            glow: 0.0,
            fuel: 0.0,
            sweep: 0.0,
            burn: 0.0,
            refill: false,
            c_core: super::core(t),
            c_mid: super::mid(t),
            c_outer: super::outer(t),
            c_edge: super::edge(t),
            c_glow: super::glow(t),
            c_char: super::charred(t, false),
            c_scorch: super::scorch(t),
            panel: PanelCapture::default(),
            glow_item: ShaderItem::new("fire/LauncherTransition.glow.frag"),
            flames: Flames::new(t),
            bits: Particles::new("fire/Interactions.frag", props, clock),
            burn_item: ShaderItem::new("fire/Burn.frag"),
            ember_item: ShaderItem::new("fire/LauncherTransition.ember.frag"),
        }
    }

    /// Steps the offscreen flame simulation without drawing the composite frame, for
    /// `fx-check` to mirror Qt's `simState.scheduleUpdate()` cadence across all virtual frames.
    pub fn step_flames(&mut self, frame: &mut Frame, complete: bool) {
        let params = self.flames_params(frame.size.1);
        self.flames.prepare(frame, &params, complete);
    }

    /// Delivers `simState.onScheduledUpdateCompleted` after an odd preview frame's render.
    pub fn complete_flames_step(&mut self) {
        self.flames.complete_step(self.clock.sim_time, self.flames_burn_r());
    }

    fn fuel_target(&self) -> f64 {
        if self.active && !self.refill && self.sweep > 0.0 { 1.0 } else { 0.0 }
    }

    fn reveal_origin(&self) -> (f64, f64) {
        (self.panel_rect.x as f64 + self.panel_rect.w as f64 * 0.22, self.panel_rect.y as f64 + self.panel_rect.h as f64 * 0.82)
    }

    fn burn_origin(&self) -> (f64, f64) {
        (self.panel_rect.x as f64 + self.panel_rect.w as f64 * 0.5, self.panel_rect.y as f64 + self.panel_rect.h as f64 * 0.55)
    }

    fn reveal_max(&self) -> f64 {
        let (w, h) = (self.panel_rect.w as f64, self.panel_rect.h as f64);
        ((w * 0.78 * 0.85).powi(2) + (h * 0.82 * 1.15).powi(2)).sqrt() + 90.0
    }

    fn burn_max(&self) -> f64 {
        let (w, h) = (self.panel_rect.w as f64, self.panel_rect.h as f64);
        ((w * 0.5 * 0.85).powi(2) + (h * 0.55 * 1.15).powi(2)).sqrt() + 90.0
    }

    fn reveal_r(&self) -> f64 {
        -30.0 + (1.0 - (1.0 - self.sweep).powf(1.5)) * (self.reveal_max() + 30.0)
    }

    fn burn_r(&self) -> f64 {
        -20.0 + self.burn.powf(1.3) * (self.burn_max() + 20.0)
    }

    fn phase_age(&self) -> f64 {
        self.clock.clock - self.phase_start
    }

    fn simmering(&self) -> f64 {
        if self.active && !self.refill { ((self.sweep - 0.5) / 0.5).clamp(0.0, 1.0) } else { 0.0 }
    }

    fn exiting(&self) -> bool {
        self.burn > 0.0 && !self.refill
    }

    fn flames_burn_r(&self) -> f64 {
        if self.exiting() { self.burn_r() } else { self.reveal_r() }
    }

    fn flames_params(&self, parent_height: f32) -> FlamesParams {
        let pr = self.panel_rect;
        let fx = ((pr.x as f64 - 200.0) / 4.0).floor() * 4.0;
        let fw = ((pr.x as f64 + pr.w as f64 + 200.0) / 4.0).ceil() * 4.0 - fx;
        let exiting = self.exiting();
        FlamesParams {
            rect: Rect::new(fx as f32, 0.0, fw as f32, parent_height),
            time: self.clock.sim_time,
            emit: if exiting { if self.fuel > 0.0 { 1.0 } else { 0.0 } } else { self.fuel },
            front_fuel: if (self.sweep > 0.0 && self.sweep < 1.0) || (exiting && self.burn < 1.0) { 1.0 } else { 0.0 },
            panel_rect: pr,
            radius: self.panel_radius,
            origin: if exiting { self.burn_origin() } else { self.reveal_origin() },
            burn_r: self.flames_burn_r(),
            field_scale: 1.0,
            clear_behind: true,
            trail: if exiting { 64.0 } else { 0.0 },
            layered: true,
            sparse: if exiting { 1.0 } else { 0.0 },
            kindle: !exiting,
            douse: if exiting { 1.0 - self.fuel } else { 0.0 },
        }
    }

    fn simmer_bits(&mut self, dt: f64) {
        let simmering = self.simmering();
        if simmering <= 0.0 {
            return;
        }
        let (rx, ry, rw) = (self.panel_rect.x as f64, self.panel_rect.y as f64, self.panel_rect.w as f64);
        let rnd = Particles::rnd;
        self.embers_owed += dt * EMBER_RATE * simmering;
        while self.embers_owed >= 1.0 {
            self.embers_owed -= 1.0;
            // Some small and quick, a few larger and lazier, swaying as they rise.
            let big = random() < 0.25;
            let p = Spawn {
                x: rx + rw * rnd(0.04, 0.96),
                y: ry - rnd(6.0, 18.0),
                vx: rnd(-18.0, 18.0),
                vy: -rnd(30.0, if big { 60.0 } else { 110.0 }),
                gravity: Some(-rnd(10.0, 50.0)),
                drag: 0.6,
                life: rnd(if big { 1.6 } else { 0.9 }, if big { 2.4 } else { 1.6 }),
                size: js_round(if big { rnd(15.0, 19.0) } else { rnd(10.0, 13.0) }),
                z: 1.0,
                ..Spawn::default()
            };
            self.bits.emit(EMBER, p);
        }
        self.next_smoke -= dt;
        if self.next_smoke <= 0.0 {
            self.next_smoke = rnd(2.5, 5.0);
            let x = rx + rw * rnd(0.15, 0.85);
            let drift = rnd(-14.0, 14.0);
            for i in 0..3 {
                let fi = i as f64;
                let p = Spawn {
                    x: x + drift * fi * 0.4,
                    y: ry - 20.0 - fi * 6.0,
                    vx: drift + rnd(-6.0, 6.0),
                    vy: -rnd(24.0, 36.0),
                    drag: 0.4,
                    life: rnd(1.4, 1.9),
                    delay: fi * 0.22,
                    size: js_round(30.0 + 10.0 * fi),
                    z: 0.0,
                    ..Spawn::default()
                };
                self.bits.emit(SMOKE, p);
            }
        }
    }
}

impl LauncherEffect for LauncherTransition {
    fn set_panel_image(&mut self, pixels: &[u8], width: u32, height: u32) {
        self.panel.set(pixels, width, height);
    }

    fn set_panel_rect(&mut self, rect: Rect) {
        self.panel_rect = rect;
    }

    fn set_active(&mut self, active: bool) {
        if active != self.active {
            self.active = active;
            self.phase_start = self.clock.clock;
            self.exit_done = false;
            if !active {
                self.closed_once = true;
            }
            if active && self.burn > 0.0 && !self.refill {
                self.refill = true;
                self.sweep = 0.0;
                self.spark_pending = false;
            }
        }
    }

    fn capturing(&self) -> bool {
        self.sweep < 1.0 || self.burn > 0.0
    }

    fn closing_finished(&self) -> bool {
        self.exit_done
    }
}

impl Effect for LauncherTransition {
    fn set_frame_rate(&mut self, fps: u32) {
        self.clock.frame_rate = fps;
        self.bits.set_frame_rate(fps);
    }

    fn advance(&mut self, real_dt: f64) {
        let prev_sim_time = self.clock.sim_time;
        let dt = self.clock.advance(real_dt);
        if dt <= 0.0 || self.exit_done {
            return;
        }
        // EffectClock updates simTime before emitting advanced(dt), which triggers Flames.onTimeChanged.
        if self.clock.sim_time != prev_sim_time {
            self.flames.step(self.clock.sim_time, self.flames_burn_r());
        }
        self.glow += (self.simmering() - self.glow) * (dt * 5.0).min(1.0);
        self.fuel = if self.fuel_target() > self.fuel { (self.fuel + dt / 0.4).min(1.0) } else { (self.fuel - dt / 0.3).max(0.0) };
        if self.active {
            if !(self.spark_pending && self.phase_age() < IGNITE_TIME) {
                self.spark_pending = false;
                self.sweep = (self.sweep + dt / SWEEP_TIME).min(1.0);
                self.simmer_bits(dt);
                if self.refill && self.sweep >= 1.0 {
                    self.refill = false;
                    self.burn = 0.0;
                }
            }
        } else if self.refill {
            self.sweep = (self.sweep - 1.6 * dt / SWEEP_TIME).max(0.0);
            self.phase_start = self.clock.clock;
            if self.sweep <= 0.0 {
                self.refill = false;
                self.sweep = 1.0;
            }
        } else if self.burn < 1.0 {
            self.burn = (self.burn + dt / BURN_TIME).min(1.0);
            self.phase_start = self.clock.clock;
        } else if !self.exit_done && self.phase_age() >= TAIL_TIME {
            self.exit_done = true;
            return;
        }
        // The particles' own clock ticks after this one.
        self.bits.advance(real_dt);
    }

    fn render(&mut self, frame: &mut Frame) {
        let pr = self.panel_rect;

        // 1. Warm glow on the air over the panel's top edge.
        let inset = 40.0f32;
        let reach = 70.0f32;
        let (gw, gh) = (pr.w + 2.0 * inset, reach + self.panel_radius);
        self.glow_item.visible = self.glow > 0.005;
        self.glow_item
            .set_rect(pr.x - inset, pr.y - reach, gw, gh)
            .set("resolution", (gw, gh))
            .set("panel", Rect::new(inset, reach, pr.w, pr.h))
            .set("radius", self.panel_radius)
            .set("reach", reach)
            .set("time", self.clock.sim_time as f32)
            .set("strength", self.glow as f32)
            .set("cGlow", self.c_glow);

        // 2. Quarter-resolution flame simulation + full-resolution cel shading.
        let params = self.flames_params(frame.size.1);
        self.flames.prepare(frame, &params, true);

        frame.draw(&mut [&mut self.glow_item, &mut self.flames.item]);

        // 3. Embers and smoke off the crown, over the flames; gone quickly once it closes.
        self.bits.opacity = if self.active { 1.0 } else { (1.0 - self.burn * 2.5).max(0.0) } as f32;
        self.bits.render(frame);

        // 4. The panel between the reveal and consume burn fronts.
        let capturing = self.capturing();
        let reveal_origin = self.reveal_origin();
        let burn_origin = self.burn_origin();
        let reveal_r = self.reveal_r() as f32;
        let burn_r = if self.burn > 0.0 { self.burn_r() as f32 } else { -1e5f32 };
        let source = self.panel.texture(frame.gpu);
        self.burn_item.visible = capturing && source.is_some();
        if let Some(tex) = source {
            self.burn_item.set_texture("source", tex, true);
        }
        self.burn_item
            .set_rect(pr.x, pr.y, pr.w, pr.h)
            .set("rect", pr)
            .set("revealOrigin", (reveal_origin.0 as f32, reveal_origin.1 as f32))
            .set("revealR", reveal_r)
            .set("burnOrigin", (burn_origin.0 as f32, burn_origin.1 as f32))
            .set("burnR", burn_r)
            .set("refill", if self.refill { 1.0f32 } else { 0.0f32 })
            .set("fade", if self.refill { (self.sweep * 3.0).min(1.0) as f32 } else { 0.0f32 })
            .set("fieldScale", 1.0f32)
            .set("cGlow", self.c_glow)
            .set("cHot", self.c_core)
            .set("cChar", self.c_char)
            .set("cScorch", self.c_scorch)
            .set("soot", 0.0f32);

        // 5. Ignition ember: flares, throws sparks, and collapses as the front sets out.
        let phase_age = self.phase_age();
        let ember_size = 240.0f32;
        self.ember_item.visible = self.active && !self.closed_once && phase_age < IGNITE_TIME + 0.3;
        self.ember_item
            .set_rect(reveal_origin.0 as f32 - ember_size / 2.0, reveal_origin.1 as f32 - ember_size / 2.0, ember_size, ember_size)
            .set("resolution", (ember_size, ember_size))
            .set("age", phase_age as f32)
            .set("ignite", IGNITE_TIME as f32)
            .set("cCore", self.c_core)
            .set("cMid", self.c_mid)
            .set("cOuter", self.c_outer)
            .set("cEdge", self.c_edge)
            .set("cGlow", self.c_glow);

        frame.draw(&mut [&mut self.burn_item, &mut self.ember_item]);
    }

    fn animating(&self) -> bool {
        !self.exit_done
    }

    fn finished(&self) -> bool {
        self.exit_done
    }
}
