//! fire/WallpaperTransition.qml on common/WallpaperStage.qml: the old wallpaper catches
//! near the middle of the screen and burns away outward to the new one in tongues of
//! flame (`Flames`), leaving char that clears in steps behind the front (`Burn.frag`)
//! and embers drifting up off it (`Particles` over `Interactions.frag`).
use std::f64::consts::PI;

use crate::themes::fire::flames::{Flames, FlamesParams};
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::gpu::Texture;
use crate::themes::fx::item::{Rect, ShaderItem, Value};
use crate::themes::fx::palette::{Color, Palette};
use crate::themes::fx::particles::{Particles, Spawn};
use crate::themes::fx::stage::WallpaperStage;
use crate::themes::fx::target::{Effect, Frame};
use crate::themes::fx::{js_round, random};

const SPREAD_TIME: f64 = 1.6;
// Flames go on burning 0.45 s after the front passes.
const DURATION: f64 = SPREAD_TIME + 0.45;
const FIELD_SCALE: f64 = 4.0;
const EMBER: f64 = 4.0;

pub struct WallpaperTransition {
    pub stage: WallpaperStage,
    width: f32,
    height: f32,
    embers_owed: f64,
    c_core: Color,
    c_glow: Color,
    c_char: Color,
    c_scorch: Color,
    outgoing: Texture,
    burn_item: ShaderItem,
    flames: Flames,
    embers: Particles,
}

impl WallpaperTransition {
    /// From the old wallpaper (`outgoing`, `width` × `height` logical px) to the new one
    /// drawn beneath this transition; `clock` carries the user's speed and frame rate.
    pub fn new(t: &Palette, width: f32, height: f32, outgoing: Texture, clock: EffectClock) -> WallpaperTransition {
        let props: Vec<(&'static str, Value)> = vec![
            ("alpha", 1.0f32.into()),
            ("cCore", super::core(t).into()),
            ("cMid", super::mid(t).into()),
            ("cOuter", super::outer(t).into()),
            ("cEdge", super::edge(t).into()),
            ("cSmoke", t.overlay.into()),
            ("cGlint", t.text.into()),
        ];
        let mut embers = Particles::new("fire/Interactions.frag", props, clock);
        embers.capacity = 96;
        WallpaperTransition {
            stage: WallpaperStage::new(DURATION, clock),
            width,
            height,
            embers_owed: 0.0,
            c_core: super::core(t),
            c_glow: super::glow(t),
            c_char: super::charred(t, true),
            c_scorch: super::scorch(t),
            outgoing,
            burn_item: ShaderItem::new("fire/Burn.frag"),
            flames: Flames::new(t),
            embers,
        }
    }

    /// Steps the offscreen flame simulation without drawing the composite frame, for
    /// `fx-check` to mirror Qt's `simState.scheduleUpdate()` cadence across all virtual frames.
    pub fn step_flames(&mut self, frame: &mut Frame, complete: bool) {
        self.seed_flames(frame);
        let params = self.flames_params();
        self.flames.prepare(frame, &params, complete);
    }

    fn seed_flames(&mut self, frame: &mut Frame) {
        let full = Rect::new(0.0, 0.0, self.width, self.height);
        self.flames.seed_initial(
            frame,
            &FlamesParams {
                rect: full,
                time: 0.0,
                emit: 0.0,
                front_fuel: 1.0,
                panel_rect: full,
                radius: 4.0,
                origin: self.origin(),
                burn_r: -20.0,
                field_scale: FIELD_SCALE as f32,
                clear_behind: false,
                trail: 50.0,
                layered: false,
                sparse: 0.0,
                kindle: false,
                douse: 0.0,
            },
        );
    }

    /// Delivers `simState.onScheduledUpdateCompleted` after an odd preview frame's render.
    pub fn complete_flames_step(&mut self) {
        self.flames.complete_step(self.stage.clock.sim_time, self.burn_r());
    }

    fn sweep(&self) -> f64 {
        (self.stage.clock.clock / SPREAD_TIME).min(1.0)
    }

    fn origin(&self) -> (f64, f64) {
        (self.width as f64 * 0.5, self.height as f64 * 0.55)
    }

    fn max_radius(&self) -> f64 {
        let (w, h) = (self.width as f64, self.height as f64);
        ((w * 0.5 * 0.85).powi(2) + (h * 0.55 * 1.15).powi(2)).sqrt() + 55.0 * FIELD_SCALE + 20.0
    }

    fn spread(&self) -> f64 {
        let s = self.sweep();
        s * s * (2.2 - 1.2 * s)
    }

    fn burn_r(&self) -> f64 {
        -20.0 + self.spread() * (self.max_radius() + 20.0)
    }

    fn front_speed(&self) -> f64 {
        let s = self.sweep();
        s * (4.4 - 3.6 * s) * (self.max_radius() + 20.0) / SPREAD_TIME
    }

    fn flames_params(&self) -> FlamesParams {
        let sweep = self.sweep();
        let full = Rect::new(0.0, 0.0, self.width, self.height);
        FlamesParams {
            rect: full,
            time: self.stage.clock.sim_time,
            emit: 0.0,
            front_fuel: 1.0 - 0.75 * ((sweep - 0.7) / 0.3).clamp(0.0, 1.0),
            panel_rect: full,
            radius: 4.0,
            origin: self.origin(),
            burn_r: self.burn_r(),
            field_scale: FIELD_SCALE as f32,
            clear_behind: false,
            trail: (50.0 + 0.08 * self.front_speed()) as f32,
            layered: false,
            sparse: 0.0,
            kindle: false,
            douse: 0.0,
        }
    }

    fn shed_embers(&mut self, dt: f64) {
        let left = DURATION - self.stage.clock.clock - 0.05;
        let burn_r = self.burn_r();
        if burn_r < 60.0 || left < 0.3 {
            return;
        }
        let (ox, oy) = self.origin();
        let (w, h) = (self.width as f64, self.height as f64);
        let rnd = Particles::rnd;
        self.embers_owed += dt * (burn_r / 7.0).min(90.0);
        while self.embers_owed >= 1.0 {
            self.embers_owed -= 1.0;
            let a = random() * 2.0 * PI;
            let r = burn_r - rnd(70.0, 260.0);
            let (x, y) = (ox + a.cos() * r, oy + a.sin() * r);
            if r < 0.0 || x < 0.0 || x > w || y < 0.0 || y > h {
                continue;
            }
            let vx = rnd(-30.0, 30.0);
            let vy = -rnd(60.0, 140.0);
            let gravity = -rnd(30.0, 80.0);
            let life = left.min(rnd(0.8, 1.4));
            let size = js_round(rnd(30.0, 46.0));
            self.embers.emit(EMBER, Spawn { x, y, vx, vy, gravity: Some(gravity), drag: 0.8, life, size, z: 2.0, ..Spawn::default() });
        }
    }
}

impl Effect for WallpaperTransition {
    fn set_frame_rate(&mut self, fps: u32) {
        self.stage.clock.frame_rate = fps;
        self.embers.set_frame_rate(fps);
    }

    fn advance(&mut self, real_dt: f64) {
        let prev_sim = self.stage.clock.sim_time;
        let stepped = self.stage.advance(real_dt);
        if self.stage.done {
            return;
        }
        // EffectClock updates clock before simTime (so burnR is already this tick's) and
        // simTime before advanced(dt) (so Flames.onTimeChanged runs before shedEmbers).
        if self.stage.clock.sim_time != prev_sim {
            self.flames.step(self.stage.clock.sim_time, self.burn_r());
        }
        if let Some(dt) = stepped
            && self.sweep() < 1.0
        {
            self.shed_embers(dt);
        }
        // The particles' own clock ticks after this one.
        self.embers.advance(real_dt);
    }

    fn render(&mut self, frame: &mut Frame) {
        let sweep = self.sweep();
        let origin = self.origin();
        let burn_r = self.burn_r() as f32;
        let full = Rect::new(0.0, 0.0, self.width, self.height);

        self.burn_item.visible = sweep < 1.0;
        self.burn_item
            .set_texture("source", &self.outgoing, true)
            .set_rect(0.0, 0.0, self.width, self.height)
            .set("rect", full)
            .set("revealOrigin", (origin.0 as f32, origin.1 as f32))
            .set("revealR", 1e5f32)
            .set("burnOrigin", (origin.0 as f32, origin.1 as f32))
            .set("burnR", burn_r)
            .set("refill", 0.0f32)
            .set("fade", 0.0f32)
            .set("fieldScale", FIELD_SCALE as f32)
            .set("cGlow", self.c_glow)
            .set("cHot", self.c_core)
            .set("cChar", self.c_char)
            .set("cScorch", self.c_scorch)
            .set("soot", 1.0f32);

        self.seed_flames(frame);
        let params = self.flames_params();
        self.flames.prepare(frame, &params, true);

        frame.draw(&mut [&mut self.burn_item, &mut self.flames.item]);
        self.embers.render(frame);
    }

    fn animating(&self) -> bool {
        !self.stage.done
    }

    fn finished(&self) -> bool {
        self.stage.done
    }
}
