//! Air theme effects: dusky sky clock face, spinning wind-ball knob, gust/leaf interactions,
//! vortex launcher transition, and whirlwind wallpaper wipe.
use std::{f64::consts::PI, rc::Rc};

use crate::{
    fx_set, fx_with,
    themes::fx::{
        clock::EffectClock,
        gpu::Texture,
        item::{Rect, ShaderItem},
        knob::{Hand, KnobEffect, KnobTrail, SimpleKnob, centered},
        palette::{Palette, mix},
        particles::{Particles, Spawn},
        random, rnd,
        stage::{Face, Launcher, LauncherBody, LauncherStage, Wallpaper, WallpaperBody, WallpaperStage, switch_thumb},
        target::{Effect, Frame, InteractionEffect, LauncherEffect},
    },
};

// ── Clock face & Knob ──

pub fn clock_face(p: &Palette, x: f32, y: f32, size: f32) -> Face {
    Face::new(
        "air/Clock.frag",
        [
            ("cSky", p.mantle),
            ("cDeep", p.crust),
            ("cCloud", p.card),
            ("cCloudLight", p.surface2),
            ("cRim", p.overlay),
            ("cWind", p.text),
            ("cDim", p.subtext),
            ("cAccent", p.accent),
            ("cLeaf", p.peach),
        ],
        x,
        y,
        size,
    )
}

pub fn knob(p: &Palette, hand: &Hand) -> impl KnobEffect + use<> {
    SimpleKnob::new(
        "air/Knob.frag",
        [("cBody", p.bg), ("cWind", p.text), ("cAccent", p.accent), ("cOutline", p.crust)],
        hand,
        true,
        None,
        KnobTrail::None,
        0.25,
        |h| (centered(h.size, 2.0), None, None),
    )
}

// ── Control interactions ──

const WISP: f64 = 0.0;
const LEAF: f64 = 1.0;
const CURL: f64 = 2.0;
const SPECK: f64 = 3.0;

struct Gust {
    dir: f32,
    at: (f32, f32),
    push: f64,
    speed: f64,
    build: f64,
    phase: f64,
    lead: f32,
    seed: f32,
    item: ShaderItem,
}

impl Gust {
    fn new(dir: f32, p: &Palette) -> Self {
        let item = fx_with!(ShaderItem::new("air/Interactions.gust.frag"), "area" => (260.0f32, 64.0f32), "dir" => dir, "knob" => 10.0f32, "cWind" => p.text);
        Self { dir, at: (-1000.0, -1000.0), push: 0.0, speed: 0.0, build: 0.0, phase: 0.0, lead: 0.0, seed: 0.0, item }
    }

    fn blowing(&self) -> bool {
        self.speed > 4.0 || self.push > 0.0
    }

    fn strength(&self) -> f64 {
        1.0 - (-self.speed / 380.0).exp()
    }

    fn step(&mut self, dt: f64, rival: bool) {
        let target = (self.push / dt.max(0.004)).min(1500.0);
        self.push = 0.0;
        let rate = if target > self.speed {
            14.0
        } else if rival {
            12.0
        } else {
            4.5
        };
        self.speed += (target - self.speed) * (1.0 - (-dt * rate).exp());
        if self.speed < 4.0 {
            self.speed = 0.0;
        }
        self.build = (self.build + dt * if target > 40.0 { 1.6 } else { -1.2 }).clamp(0.0, 1.0);
        self.phase += dt * (70.0 + 170.0 * self.strength());
    }

    fn render<'a>(&'a mut self, items: &mut Vec<&'a mut ShaderItem>) {
        if self.speed <= 0.0 {
            return;
        }
        let strength = self.strength() as f32;
        fx_set!(self.item.set_rect(self.at.0 - 130.0, self.at.1 - 32.0, 260.0, 64.0),
            "strength" => strength, "build" => self.build as f32, "phase" => self.phase as f32, "lead" => self.lead, "seed" => self.seed);
        items.push(&mut self.item);
    }
}

struct AirInteractions {
    bits: Particles,
    right: Gust,
    left: Gust,
    clock: Option<EffectClock>,
    template: EffectClock,
    speck_owed: f64,
    leaf_owed: f64,
    leaf_every: f64,
    since_speck: f64,
    since_leaf: f64,
}

impl AirInteractions {
    fn leaf(&mut self, x: f64, y: f64, vx: f64, vy: f64) {
        let p = Spawn::at(x, y, rnd(0.8, 1.0), rnd(12.0, 16.0).round()).vel(vx, vy).gravity(160.0).drag(1.5).spin(rnd(0.0, 360.0), rnd(-420.0, 420.0)).z(2.0);
        self.bits.emit(LEAF, p);
    }
    fn speck(&mut self, x: f64, y: f64) {
        self.bits.emit(SPECK, Spawn::at(x, y, rnd(0.5, 0.8), 4.0).vel(rnd(-25.0, 25.0), rnd(10.0, 40.0)).drag(1.0).z(1.0));
    }
}

impl InteractionEffect for AirInteractions {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        let g = if dx > 0.0 { &mut self.right } else { &mut self.left };
        if g.speed == 0.0 || (g.at.1 - at.1).abs() > 4.0 || (g.at.0 - at.0).abs() > 80.0 {
            (g.speed, g.build, g.seed) = (0.0, 0.0, random() as f32);
        }
        (g.at, g.lead) = (at, dx.abs().min(40.0));
        g.push += dx.abs() as f64;
        let ((dir, s), (x, y, dx)) = ((g.dir as f64, g.strength()), (at.0 as f64, at.1 as f64, dx.abs() as f64));
        self.speck_owed += dx;
        if self.speck_owed >= 40.0 && self.since_speck > 0.08 {
            (self.speck_owed, self.since_speck) = (0.0, 0.0);
            let p = Spawn::at(x - dir * rnd(14.0, 26.0 + 30.0 * s), y + rnd(-6.0, 6.0), rnd(0.35, 0.5), 6.0)
                .vel(dir * rnd(160.0, 220.0 + 160.0 * s), rnd(-25.0, 25.0))
                .drag(2.0)
                .z(1.0);
            self.bits.emit(SPECK, p);
        }
        self.leaf_owed += dx;
        if self.leaf_owed >= self.leaf_every && self.since_leaf > 0.35 {
            (self.leaf_owed, self.since_leaf, self.leaf_every) = (0.0, 0.0, rnd(110.0, 170.0));
            self.leaf(x - dir * rnd(18.0, 30.0), y - rnd(2.0, 8.0), dir * rnd(200.0, 280.0), -rnd(70.0, 120.0));
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        self.bits.emit(CURL, Spawn::at(x, y, 0.55, 46.0).z(1.0));
        self.speck(x - 4.0, y - 6.0);
        self.speck(x + 5.0, y - 3.0);
    }

    fn pick(&mut self, area: Rect, at: (f32, f32)) {
        let (cx, cy) = (at.0 as f64, at.1 as f64);
        let size = (area.w.max(area.h) as f64 * 2.0).clamp(44.0, 96.0);
        self.bits.emit(CURL, Spawn::at(cx, cy, 0.55, size).z(1.0));
        self.leaf(cx + size * 0.3, cy - size * 0.2, rnd(40.0, 100.0), -rnd(80.0, 140.0));
        self.bits.emit(WISP, Spawn::at(cx - size * 0.4, cy + size * 0.15, rnd(0.4, 0.6), 34.0).vel(30.0, -60.0).drag(2.5).orient());
        self.bits.emit(WISP, Spawn::at(cx + size * 0.4, cy - size * 0.15, rnd(0.4, 0.6), 34.0).vel(-30.0, 60.0).drag(2.5).orient());
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        let (x, cy) = switch_thumb(area, on);
        if on {
            self.bits.emit(CURL, Spawn::at(x, cy, 0.55, 36.0).z(1.0));
            self.leaf(x, cy - 6.0, rnd(40.0, 110.0), -rnd(90.0, 150.0));
        } else {
            for _ in 0..3 {
                self.speck(x + rnd(-6.0, 6.0), cy - rnd(0.0, 8.0));
            }
        }
    }
}

impl Effect for AirInteractions {
    fn advance(&mut self, dt: f64) {
        if self.right.blowing() || self.left.blowing() {
            let dt = self.clock.get_or_insert(self.template).advance(dt);
            if dt > 0.0 {
                self.since_speck = (self.since_speck + dt).min(10.0);
                self.since_leaf = (self.since_leaf + dt).min(10.0);
                let (r, l) = (self.right.push > 0.0, self.left.push > 0.0);
                self.right.step(dt, l);
                self.left.step(dt, r);
            }
        }
        if !self.right.blowing() && !self.left.blowing() {
            (self.clock, self.since_speck, self.since_leaf) = (None, 1.0, 1.0);
        }
        self.bits.advance(dt);
    }

    fn render(&mut self, frame: &mut Frame) {
        let mut gusts = Vec::new();
        self.right.render(&mut gusts);
        self.left.render(&mut gusts);
        if !gusts.is_empty() {
            frame.draw(&mut gusts);
        }
        self.bits.render(frame);
    }

    fn animating(&self) -> bool {
        self.bits.live() > 0 || self.right.blowing() || self.left.blowing()
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.template.frame_rate = fps;
        if let Some(c) = &mut self.clock {
            c.frame_rate = fps;
        }
        self.bits.set_frame_rate(fps);
    }
}

pub fn interactions(p: &Palette, clock: EffectClock) -> impl InteractionEffect + use<> {
    let props = vec![("cWind", p.text.into()), ("cLeaf", p.accent.into()), ("cLeafBack", p.peach.into()), ("cOutline", p.crust.into())];
    AirInteractions {
        bits: Particles::new("air/Interactions.frag", props, clock),
        right: Gust::new(1.0, p),
        left: Gust::new(-1.0, p),
        clock: None,
        template: EffectClock::new(clock.frame_rate, clock.time_scale),
        speck_owed: 0.0,
        leaf_owed: 0.0,
        leaf_every: 120.0,
        since_speck: 1.0,
        since_leaf: 1.0,
    }
}

// ── Shared wind & debris layers ──

const DEBRIS_ROWS: u32 = 3 * (24 + 16);
const SPIN: f64 = 1.0;

struct DebrisParams {
    opacity: f32,
    time: f32,
    center: (f64, f64),
    leaves: f32,
    dust: f32,
    r0: f64,
    head: f32,
    leaf_size: f64,
    turbulence: f64,
    mask: Rect,
}

struct Debris(ShaderItem);

impl Debris {
    fn new(t: &Palette) -> Self {
        Self(fx_with!(ShaderItem::new("air/Debris.frag").grid_size(1, DEBRIS_ROWS - 1),
            "cLeaf" => t.accent, "cLeafBack" => mix(t.accent, t.crust, 0.25), "cOutline" => mix(t.crust, t.accent, 0.3),
            "cDust" => t.rosewater, "cGlint" => t.text, "spin" => SPIN as f32, "maskRadius" => 10.0f32))
    }

    fn draw(&mut self, frame: &mut Frame, p: &DebrisParams) {
        if p.opacity <= 0.0 {
            return;
        }
        let extent = p.r0 * 1.46 + 1.5 * p.turbulence + 1.6 * p.leaf_size + 22.0;
        let (x, y, size) = ((p.center.0 - extent) as f32, (p.center.1 - extent) as f32, (2.0 * extent) as f32);
        (self.0.visible, self.0.opacity) = (true, p.opacity);
        fx_set!(self.0.set_rect(x, y, size, size),
            "time" => p.time, "origin" => (x, y), "center" => (p.center.0 as f32, p.center.1 as f32), "leaves" => p.leaves,
            "dust" => p.dust, "r0" => p.r0 as f32, "head" => p.head, "leafSize" => p.leaf_size as f32,
            "turbulence" => p.turbulence as f32, "mask" => p.mask);
        frame.draw(&mut [&mut self.0]);
    }
}

#[derive(Default)]
struct WindParams {
    rect: Rect,
    opacity: f32,
    time: f32,
    center: (f32, f32),
    axes: (f32, f32),
    wind: f32,
    wind_angle: f32,
    obstacle: f32,
    vortex: f32,
    source: f32,
    spacing: f32,
    dash: f32,
    travel: f32,
    duty: f32,
    density: f32,
    line_width: f32,
    sheet: f32,
    inner: f32,
    outer: f32,
    mist: f32,
    turbulence: f32,
    mask: Rect,
}

impl WindParams {
    #[allow(clippy::too_many_arguments)]
    fn whirlpool(
        rect: Rect,
        opacity: f32,
        time: f32,
        center: (f32, f32),
        axes: (f32, f32),
        source: f32,
        travel: f32,
        inner: f32,
        outer: f32,
        mist: f32,
    ) -> Self {
        Self {
            rect,
            opacity,
            time,
            center,
            axes,
            source,
            vortex: (-3.0 * SPIN) as f32,
            spacing: 0.1,
            dash: 2.0,
            travel,
            duty: 0.5,
            density: 0.45,
            line_width: 3.0,
            sheet: 0.2,
            inner,
            outer,
            mist,
            turbulence: 30.0,
            ..Self::default()
        }
    }
}

struct Wind {
    drift_tex: Option<Texture>,
    drift_pass: ShaderItem,
    item: ShaderItem,
}

impl Wind {
    fn new(t: &Palette) -> Self {
        Self {
            drift_tex: None,
            drift_pass: ShaderItem::new("air/Wind.drift.frag").blending(false),
            item: fx_with!(ShaderItem::new("air/Wind.frag"),
                "cBody" => mix(t.rosewater, t.text, 0.15).lighter(1.05), "cRim" => mix(t.blue, t.accent, 0.15), "maskRadius" => 10.0f32),
        }
    }

    fn draw(&mut self, frame: &mut Frame, p: &WindParams) {
        if p.opacity <= 0.0 || p.rect.w <= 0.0 || p.rect.h <= 0.0 {
            return;
        }
        if p.turbulence > 0.0 {
            let (dw, dh) = ((p.rect.w as f64 / 8.0).ceil().max(1.0) as u32, (p.rect.h as f64 / 8.0).ceil().max(1.0) as u32);
            if self.drift_tex.as_ref().is_none_or(|t| t.width < dw || t.height < dh) {
                let (w, h) = self.drift_tex.as_ref().map_or((dw, dh), |t| (t.width.max(dw), t.height.max(dh)));
                self.drift_tex = Some(frame.gpu.layer(w, h, true));
            }
            if let Some(tex) = &self.drift_tex {
                let (fw, fh) = (tex.width as f32, tex.height as f32);
                fx_set!(self.drift_pass.set_rect(0.0, 0.0, fw, fh),
                    "time" => p.time, "area" => (p.rect.w, p.rect.h), "origin" => (p.rect.x, p.rect.y),
                    "center" => p.center, "axes" => p.axes, "turbulence" => p.turbulence);
                frame.draw_into(tex, (fw, fh), &mut [&mut self.drift_pass]);
                self.item.set_texture("drift", tex, true);
            }
        }
        (self.item.visible, self.item.opacity) = (true, p.opacity);
        fx_set!(self.item.set_box(p.rect),
            "resolution" => (p.rect.w, p.rect.h), "origin" => (p.rect.x, p.rect.y), "center" => p.center, "axes" => p.axes,
            "wind" => p.wind, "windAngle" => p.wind_angle, "obstacle" => p.obstacle, "vortex" => p.vortex, "source" => p.source,
            "spacing" => p.spacing, "dash" => p.dash, "travel" => p.travel, "duty" => p.duty, "density" => p.density,
            "lineWidth" => p.line_width, "sheet" => p.sheet, "inner" => p.inner, "outer" => p.outer,
            "mist" => p.mist, "turbulence" => p.turbulence, "mask" => p.mask);
        frame.draw(&mut [&mut self.item]);
    }
}

// ── Launcher transition ──

const ENTER_TIME: f64 = 1.0;
const EXIT_TIME: f64 = 0.58;
const TAIL_TIME: f64 = 0.12;

struct AirLauncher {
    wind: Wind,
    debris: Debris,
    wound: ShaderItem,
}

impl LauncherBody for AirLauncher {
    fn render(&mut self, frame: &mut Frame, stage: &LauncherStage, panel: Option<&Texture>, rect: Rect, _radius: f32) {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            frame.draw(&mut []);
            return;
        }
        let (enter, leave, sim_time) = (stage.enter, stage.leave, stage.clock.sim_time);
        let (span, ease, t) = (LauncherStage::span, LauncherStage::ease, sim_time as f32);
        let (cx, cy) = (rect.x as f64 + rect.w as f64 / 2.0, rect.y as f64 + rect.h as f64 / 2.0);
        let reach = (rect.w as f64).hypot(rect.h as f64) / 2.0;
        let opening = span(enter, 0.0, 0.73) * (1.0 - span(leave, 0.04, 0.82));
        let spin = 3.6 * (1.0 - (1.0 - enter).powi(2)) + 2.8 * leave + 0.6 * sim_time;
        let center = (cx as f32, cy as f32);
        let r_axes = (rect.w * 0.59, rect.h * 0.64);
        let full = Rect::new(0.0, 0.0, frame.size.0, frame.size.1);
        let arr_op = span(enter, 0.0, 0.20) * (1.0 - span(enter, 0.50, 1.0)) * (1.0 - span(leave, 0.0, 0.35));
        self.wind.draw(frame, &WindParams::whirlpool(full, (arr_op * 0.6) as f32, t, center, r_axes, -12.0, (0.48 * spin) as f32, 0.76, 2.65, 0.64));

        let (ax, ay, breeze_outer) = (rect.w as f64 * 0.725, rect.h as f64 * 0.725, 1.8);
        let (ext_w, ext_h) = (ax * breeze_outer + 20.0, ay * breeze_outer + 20.0);
        let breeze_op = span(enter, 0.54, 1.0) * (1.0 - span(leave, 0.0, 0.3));
        self.wind.draw(
            frame,
            &WindParams {
                rect: Rect::new((cx - ext_w) as f32, (cy - ext_h) as f32, (2.0 * ext_w) as f32, (2.0 * ext_h) as f32),
                opacity: breeze_op as f32,
                time: t,
                center,
                axes: (ax as f32, ay as f32),
                wind: 1.0,
                wind_angle: (0.6 + 0.05 * sim_time + 0.4 * (0.25 * sim_time).sin()) as f32,
                obstacle: 1.0,
                vortex: -SPIN as f32,
                spacing: 0.08,
                dash: 2.6,
                travel: (sim_time * 0.22 + 0.1 * (sim_time * 0.8).sin()) as f32,
                duty: 0.4,
                density: 0.3,
                line_width: 2.8,
                sheet: 0.16,
                inner: 1.0,
                outer: breeze_outer as f32,
                mist: 0.7,
                turbulence: 35.0,
                mask: rect,
                ..WindParams::default()
            },
        );

        let debris_op = span(enter, 0.0, 0.15) * (1.0 - span(leave, 0.5, 1.0));
        self.debris.draw(
            frame,
            &DebrisParams {
                opacity: debris_op as f32,
                time: t,
                center: (cx, cy),
                leaves: 10.0,
                dust: 16.0,
                r0: reach * 1.1 * (1.0 + 0.65 * (1.0 - ease(enter)) + 1.5 * leave.powi(2)),
                head: (spin + 0.3 * sim_time) as f32,
                leaf_size: 18.0,
                turbulence: 14.0,
                mask: rect,
            },
        );

        let dep_op = span(leave, 0.0, 0.15) * (1.0 - span(leave, 0.6, 1.0));
        self.wind.draw(
            frame,
            &WindParams::whirlpool(
                full,
                (dep_op * 0.65) as f32,
                t,
                center,
                r_axes,
                12.0,
                (0.48 * spin) as f32,
                (0.5 + 1.2 * leave) as f32,
                3.2,
                (0.6 * (PI * leave).sin()) as f32,
            ),
        );

        let area = Rect::new(rect.x - rect.w * 0.65, rect.y - rect.h * 0.65, rect.w * 2.3, rect.h * 2.3);
        self.wound.visible = stage.capturing() && panel.is_some();
        fx_set!(self.wound.set_source(panel).set_box(area), "area" => area, "rect" => rect, "center" => center, "opening" => opening as f32, "spin" => (spin * SPIN) as f32);
        frame.draw(&mut [&mut self.wound]);
    }
}

pub fn launcher_transition(p: &Palette, rect: Rect, radius: f32, clock: EffectClock) -> impl LauncherEffect + use<> {
    Launcher::new(
        LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock),
        rect,
        radius,
        AirLauncher {
            wind: Wind::new(p),
            debris: Debris::new(p),
            wound: fx_with!(ShaderItem::new("air/LauncherTransition.frag"), "cRing" => p.text, "cShade" => p.blue, "cSun" => p.peach),
        },
    )
}

// ── Wallpaper transition ──

const SPREAD_TIME: f64 = 1.3;

struct AirWallpaper {
    outgoing: Texture,
    item: ShaderItem,
    wind: Wind,
    debris: Debris,
}

impl WallpaperBody for AirWallpaper {
    fn render(&mut self, frame: &mut Frame, stage: &WallpaperStage) {
        let (wf, hf) = frame.size;
        let ((w, h), sweep, sim_time) = ((wf as f64, hf as f64), (stage.clock.clock / SPREAD_TIME).min(1.0), stage.clock.sim_time);
        let (cx, cy) = (w * 0.5, h * 0.55);
        let reach = (w * 0.5).hypot(h * 0.55) * 1.1 + 40.0;
        let (eye, twist) = (sweep.powf(1.6) * reach, 1.25 * (PI * (sweep * 1.15).min(1.0)).sin());
        let (full, center, t) = (Rect::new(0.0, 0.0, wf, hf), (cx as f32, cy as f32), sim_time as f32);

        self.item.visible = sweep < 1.0;
        fx_set!(self.item.set_texture("source", &self.outgoing, true).set_box(full),
            "resolution" => (wf, hf), "center" => center, "eye" => eye as f32, "twist" => twist as f32, "time" => t);
        frame.draw(&mut [&mut self.item]);

        let wind_op = (sweep / 0.08).min(1.0 - ((sweep - 0.75) / 0.25).max(0.0));
        let inner = (eye / 300.0 * 0.95).max(0.2);
        let mut wp = WindParams::whirlpool(
            full,
            wind_op as f32,
            t,
            center,
            (300.0, 300.0),
            24.0,
            (4.0 * sweep + 0.3 * sim_time) as f32,
            inner as f32,
            (inner + 2.6) as f32,
            (0.8 * (PI * sweep).sin()) as f32,
        );
        (wp.line_width, wp.turbulence) = (4.0, 40.0);
        self.wind.draw(frame, &wp);

        let debris_op = (sweep / 0.1).min(1.0 - ((sweep - 0.7) / 0.3).max(0.0));
        self.debris.draw(
            frame,
            &DebrisParams {
                opacity: debris_op as f32,
                time: t,
                center: (cx, cy),
                leaves: 12.0,
                dust: 22.0,
                r0: 80.0 + eye * 1.05,
                head: (sweep * 7.0 + sim_time * 0.5) as f32,
                leaf_size: 18.0,
                turbulence: 20.0,
                mask: Rect::default(),
            },
        );
    }
}

pub fn wallpaper_transition(p: &Palette, _width: f32, _height: f32, outgoing: Texture, _incoming: &Rc<Texture>, clock: EffectClock) -> impl Effect + use<> {
    Wallpaper::new(
        SPREAD_TIME,
        clock,
        AirWallpaper {
            outgoing,
            item: fx_with!(ShaderItem::new("air/WallpaperTransition.frag"),
                "spin" => SPIN as f32, "cRim" => mix(p.rosewater, p.sky, 0.25), "cHaze" => p.rosewater, "cGlint" => p.text),
            wind: Wind::new(p),
            debris: Debris::new(p),
        },
    )
}
