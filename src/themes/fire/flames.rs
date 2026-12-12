//! fire/Flames.qml: cel-shaded flames (`Flames.frag`) from a quarter-resolution ping-pong
//! fluid simulation (`Flames.sim.frag` in an RGBA16F recursive ShaderEffectSource).
use crate::themes::fx::gpu::Texture;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::{Color, Palette, mix};
use crate::themes::fx::target::Frame;

pub struct FlamesParams {
    pub rect: Rect,
    pub time: f64,
    pub emit: f64,
    pub front_fuel: f64,
    pub panel_rect: Rect,
    pub radius: f32,
    pub origin: (f64, f64),
    pub burn_r: f64,
    pub field_scale: f32,
    pub clear_behind: bool,
    pub trail: f32,
    pub layered: bool,
    pub sparse: f32,
    pub kindle: bool,
    pub douse: f64,
}

pub struct Flames {
    c_core: Color,
    c_mid: Color,
    c_outer: Color,
    c_edge: Color,
    c_back: Color,
    c_back_hot: Color,
    stepped_time: f64,
    stepped_burn_r: f64,
    stepping: bool,
    sim_dt: f64,
    sim_burn_step: f64,
    // Ping-pong RGBA16F textures implementing ShaderEffectSource { recursive: true }.
    states: Option<[Texture; 2]>,
    current: usize,
    sim_pass: ShaderItem,
    pub item: ShaderItem,
}

impl Flames {
    pub fn new(t: &Palette) -> Flames {
        let core = super::core(t);
        let mid = super::mid(t);
        let outer = super::outer(t);
        let edge = super::edge(t);
        let mut sim_pass = ShaderItem::new("fire/Flames.sim.frag");
        sim_pass.blending = false;
        Flames {
            c_core: core,
            c_mid: mid,
            c_outer: outer,
            c_edge: edge,
            c_back: mix(edge, outer, 0.3),
            c_back_hot: mix(outer, mid, 0.3),
            stepped_time: 0.0,
            stepped_burn_r: -1.0,
            stepping: false,
            sim_dt: 0.0,
            sim_burn_step: 0.0,
            states: None,
            current: 0,
            sim_pass,
            item: ShaderItem::new("fire/Flames.frag"),
        }
    }

    fn ensure_states(&mut self, frame: &mut Frame, rect: Rect) -> (f32, f32) {
        let sw = (rect.w as f64 / 4.0).round().max(1.0) as u32;
        let sh = (rect.h as f64 / 4.0).round().max(1.0) as u32;
        let (fw, fh) = (sw as f32, sh as f32);
        if self.states.as_ref().is_none_or(|s| (s[0].width, s[0].height) != (sw, sh)) {
            let a = frame.gpu.layer(sw, sh, true);
            let b = frame.gpu.layer(sw, sh, true);
            frame.draw_into(&a, (fw, fh), &mut []);
            frame.draw_into(&b, (fw, fh), &mut []);
            self.states = Some([a, b]);
            self.current = 0;
        }
        (fw, fh)
    }

    fn run_sim(&mut self, frame: &mut Frame, p: &FlamesParams, dt: f64, burn_step: f64, fw: f32, fh: f32) {
        let read_idx = self.current;
        let write_idx = 1 - self.current;
        if let Some(states) = &self.states {
            self.sim_pass
                .set_rect(0.0, 0.0, fw, fh)
                .set_texture("state", &states[read_idx], true)
                .set("time", p.time as f32)
                .set("dt", dt as f32)
                .set("emit", p.emit as f32)
                .set("frontFuel", p.front_fuel as f32)
                .set("offset", (p.rect.x, p.rect.y))
                .set("resolution", (p.rect.w, p.rect.h))
                .set("panel", p.panel_rect)
                .set("radius", p.radius)
                .set("origin", (p.origin.0 as f32, p.origin.1 as f32))
                .set("burnR", p.burn_r as f32)
                .set("burnStep", burn_step as f32)
                .set("fieldScale", p.field_scale)
                .set("clearBehind", if p.clear_behind { 1.0f32 } else { 0.0f32 })
                .set("trail", p.trail)
                .set("layered", if p.layered { 1.0f32 } else { 0.0f32 })
                .set("sparse", p.sparse)
                .set("kindle", if p.kindle { 1.0f32 } else { 0.0f32 })
                .set("douse", p.douse as f32);
            frame.draw_into(&states[write_idx], (fw, fh), &mut [&mut self.sim_pass]);
        }
        self.current = write_idx;
    }

    /// Runs `ShaderEffectSource { live: false }`'s initial capture (before the first `step()`,
    /// with `dt = 0`, `burnStep = 0`), allocating the ping-pong textures if needed.
    pub fn seed_initial(&mut self, frame: &mut Frame, p: &FlamesParams) {
        if self.states.is_some() || p.rect.w <= 0.0 || p.rect.h <= 0.0 {
            return;
        }
        let (fw, fh) = self.ensure_states(frame, p.rect);
        self.run_sim(frame, p, 0.0, 0.0, fw, fh);
    }

    /// Mirrors Flames.qml's `step()` (called from `onTimeChanged` and
    /// `simState.onScheduledUpdateCompleted`).
    pub fn step(&mut self, time: f64, burn_r: f64) {
        let dt = (time - self.stepped_time).min(0.1);
        if self.stepping || dt <= 0.0 {
            return;
        }
        self.sim_dt = dt;
        self.sim_burn_step = (burn_r - self.stepped_burn_r).clamp(0.0, 150.0);
        self.stepped_burn_r = burn_r;
        self.stepped_time = time;
        self.stepping = true;
    }

    /// Runs a scheduled simulation step if one is pending, then updates `item` for drawing.
    /// If `complete` is true (live rendering), fires `onScheduledUpdateCompleted` immediately;
    /// `fx-check` passes false on odd frames to match Qt's queued delivery into the even frame.
    pub fn prepare(&mut self, frame: &mut Frame, p: &FlamesParams, complete: bool) {
        self.item.set_rect(p.rect.x, p.rect.y, p.rect.w, p.rect.h);
        if p.rect.w <= 0.0 || p.rect.h <= 0.0 {
            self.item.visible = false;
            return;
        }
        self.item.visible = true;

        let (fw, fh) = self.ensure_states(frame, p.rect);
        if self.stepping {
            self.run_sim(frame, p, self.sim_dt, self.sim_burn_step, fw, fh);
            if complete {
                self.complete_step(p.time, p.burn_r);
            }
        }

        if let Some(states) = &self.states {
            self.item.set_texture("state", &states[self.current], true);
        }
        self.item
            .set("time", p.time as f32)
            .set("offset", (p.rect.x, p.rect.y))
            .set("resolution", (p.rect.w, p.rect.h))
            .set("cCore", self.c_core)
            .set("cMid", self.c_mid)
            .set("cOuter", self.c_outer)
            .set("cEdge", self.c_edge)
            .set("cBack", self.c_back)
            .set("cBackHot", self.c_back_hot);
    }

    /// Mirrors `simState.onScheduledUpdateCompleted: { root.stepping = false; root.step(); }`.
    pub fn complete_step(&mut self, time: f64, burn_r: f64) {
        self.stepping = false;
        self.step(time, burn_r);
    }
}
