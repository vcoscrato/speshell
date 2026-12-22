//! Air theme effects: dusky sky clock face, spinning wind-ball knob, gust/leaf interactions,
//! vortex launcher transition, and whirlwind wallpaper wipe.
use std::{f64::consts::PI, rc::Rc};

use crate::themes::fx::{
    Look, Rect, Shader,
    clock::EffectClock,
    gpu::{Sampler, Texture},
    knob::{Hand, KnobEffect, SimpleKnob, Thumb, centered},
    particles::{Particle, Particles, Spawn},
    random, rnd,
    shader::{lighter, mix, shaders},
    stage::{Hands, LauncherBody, LauncherStage, WallpaperBody, WallpaperStage, switch_thumb},
    target::{Effect, Frame, InteractionEffect},
};

shaders! {
    // The two tones of a wind streak.
    colors(theme) {
        wind_body = lighter(mix(theme.rosewater, theme.text, 0.15), 1.05);
        wind_rim = mix(theme.blue, theme.accent, 0.15);
    }

    Clock: Hands = "Clock.frag" {}
    Knob: Thumb = "Knob.frag" {}
    /// Wisps, leaves, eddies and dust specks.
    Bit[many]: Particle = "Interactions.frag" {}
    /// Trailing gust behind a sliding knob.
    Gust = "Gust.frag" { dir: f32, strength: f32, build: f32, phase: f32, lead: f32, seed: f32 }
    /// Smooth turbulence field sampled by `Wind`.
    Drift = "Drift.frag" { field: Rect, center: (f32, f32), axes: (f32, f32), turbulence: f32 }
    /// 2D potential-flow wind streaks and mist (whirlpool or breeze).
    Wind = "Wind.frag" {
        drift: Sampler,
        center: (f32, f32),
        axes: (f32, f32),
        breeze: bool,
        wind_angle: f32,
        source: f32,
        travel: f32,
        line_width: f32,
        inner: f32,
        outer: f32,
        mist: f32,
    }
    /// Orbiting dust specks and tumbling leaves.
    Debris = "Debris.frag" {
        center: (f32, f32),
        leaves: f32,
        dust: f32,
        r0: f32,
        spin: f32,
        head: f32,
        leaf_size: f32,
        turbulence: f32,
        mask: Rect,
        mask_radius: f32,
    }
    /// Tapered gusts revealing the launcher panel.
    Vortex = "Vortex.frag" { source: Sampler, opening: f32, spin: f32 }
    /// Expanding whirlwind eye clearing the outgoing wallpaper.
    Whirlwind = "Whirlwind.frag" { source: Sampler, eye: f32, twist: f32 }
}

pub fn knob(hand: &Hand) -> impl KnobEffect + use<> {
    SimpleKnob::new::<Knob>(hand, |h| centered(h.size, 2.0)).animated()
}

// ── Control interactions ──

const WISP: f64 = 0.0;
const LEAF: f64 = 1.0;
const CURL: f64 = 2.0;
const SPECK: f64 = 3.0;

struct Draft {
    dir: f32,
    at: (f32, f32),
    push: f64,
    speed: f64,
    build: f64,
    phase: f64,
    lead: f32,
    seed: f32,
}

impl Draft {
    fn new(dir: f32) -> Self {
        Self { dir, at: (-1000.0, -1000.0), push: 0.0, speed: 0.0, build: 0.0, phase: 0.0, lead: 0.0, seed: 0.0 }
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

    fn draw(&self, frame: &Frame) {
        if self.speed <= 0.0 {
            return;
        }
        let gust =
            Gust { dir: self.dir, strength: self.strength() as f32, build: self.build as f32, phase: self.phase as f32, lead: self.lead, seed: self.seed };
        frame.draw(gust.at(Rect::new(self.at.0 - 130.0, self.at.1 - 32.0, 260.0, 64.0)));
    }
}

struct AirInteractions {
    look: Look,
    bits: Particles<Bit>,
    right: Draft,
    left: Draft,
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

    fn render(&mut self, frame: &Frame) {
        frame.scene(&self.look, 0.0, Rect::default(), 0.0);
        self.right.draw(frame);
        self.left.draw(frame);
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

pub fn interactions(look: Look, clock: EffectClock) -> impl InteractionEffect {
    AirInteractions {
        look,
        bits: Particles::new(Bit {}, clock),
        right: Draft::new(1.0),
        left: Draft::new(-1.0),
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

struct DriftField(Option<Texture>);

impl DriftField {
    fn sample(&mut self, frame: &Frame, field: Rect, center: (f32, f32), axes: (f32, f32), turbulence: f32) -> Sampler {
        let (dw, dh) = ((field.w / 8.0).ceil() as u32, (field.h / 8.0).ceil() as u32);
        if self.0.as_ref().is_none_or(|t| t.width < dw || t.height < dh) {
            let (w, h) = self.0.as_ref().map_or((dw, dh), |t| (t.width.max(dw), t.height.max(dh)));
            self.0 = Some(frame.gpu.layer(w, h, true));
        }
        let tex = self.0.as_ref().unwrap();
        frame.fill(tex, Drift { field, center, axes, turbulence });
        tex.smooth()
    }
}

impl Debris {
    fn draw(self, frame: &Frame, opacity: f32) {
        let extent = self.r0 * 1.46 + 1.5 * self.turbulence + 1.6 * self.leaf_size + 22.0;
        frame.draw_mesh(self.at(Rect::about(self.center, 2.0 * extent)).opacity(opacity), 4, 40);
    }
}

// ── Launcher transition ──

const ENTER_TIME: f64 = 1.0;
const EXIT_TIME: f64 = 0.58;
const TAIL_TIME: f64 = 0.12;

struct AirLauncher {
    drift: DriftField,
}

impl LauncherBody for AirLauncher {
    fn render(&mut self, frame: &Frame, stage: &LauncherStage, panel: Option<&Texture>, rect: Rect) {
        let (enter, leave, sim_time) = (stage.enter, stage.leave, stage.clock.sim_time);
        let (span, ease) = (LauncherStage::span, LauncherStage::ease);
        let (cx, cy) = (rect.x as f64 + rect.w as f64 / 2.0, rect.y as f64 + rect.h as f64 / 2.0);
        let reach = (rect.w as f64).hypot(rect.h as f64) / 2.0;
        let opening = span(enter, 0.0, 0.73) * (1.0 - span(leave, 0.04, 0.82));
        let spin = 3.6 * (1.0 - (1.0 - enter).powi(2)) + 2.8 * leave + 0.6 * sim_time;
        let center = (cx as f32, cy as f32);
        let r_axes = (rect.w * 0.59, rect.h * 0.64);
        let full = Rect::new(0.0, 0.0, frame.size.0, frame.size.1);

        let arr_op = span(enter, 0.0, 0.20) * (1.0 - span(enter, 0.50, 1.0)) * (1.0 - span(leave, 0.0, 0.35));
        if arr_op > 0.0 {
            let drift = self.drift.sample(frame, full, center, r_axes, 30.0);
            let wind = Wind {
                drift,
                center,
                axes: r_axes,
                breeze: false,
                wind_angle: 0.0,
                source: -12.0,
                travel: (0.48 * spin) as f32,
                line_width: 3.0,
                inner: 0.76,
                outer: 2.65,
                mist: 0.64,
            };
            frame.draw(wind.at(full).opacity((arr_op * 0.6) as f32));
        }

        let breeze_op = span(enter, 0.54, 1.0) * (1.0 - span(leave, 0.0, 0.3));
        if breeze_op > 0.0 {
            let (ax, ay, outer) = (rect.w as f64 * 0.725, rect.h as f64 * 0.725, 1.8);
            let (ext_w, ext_h) = (ax * outer + 20.0, ay * outer + 20.0);
            let area = Rect::new((cx - ext_w) as f32, (cy - ext_h) as f32, (2.0 * ext_w) as f32, (2.0 * ext_h) as f32);
            let axes = (ax as f32, ay as f32);
            let drift = self.drift.sample(frame, area, center, axes, 35.0);
            let wind = Wind {
                drift,
                center,
                axes,
                breeze: true,
                wind_angle: (0.6 + 0.05 * sim_time + 0.4 * (0.25 * sim_time).sin()) as f32,
                source: 0.0,
                travel: (sim_time * 0.22 + 0.1 * (sim_time * 0.8).sin()) as f32,
                line_width: 2.8,
                inner: 1.0,
                outer: outer as f32,
                mist: 0.7,
            };
            frame.draw(wind.at(area).opacity(breeze_op as f32));
        }

        let debris_op = span(enter, 0.0, 0.15) * (1.0 - span(leave, 0.5, 1.0));
        Debris {
            center,
            leaves: 10.0,
            dust: 16.0,
            r0: (reach * 1.1 * (1.0 + 0.65 * (1.0 - ease(enter)) + 1.5 * leave.powi(2))) as f32,
            spin: 1.0,
            head: (spin + 0.3 * sim_time) as f32,
            leaf_size: 18.0,
            turbulence: 14.0,
            mask: rect,
            mask_radius: 10.0,
        }
        .draw(frame, debris_op as f32);

        let dep_op = span(leave, 0.0, 0.15) * (1.0 - span(leave, 0.6, 1.0));
        if dep_op > 0.0 {
            let drift = self.drift.sample(frame, full, center, r_axes, 30.0);
            let wind = Wind {
                drift,
                center,
                axes: r_axes,
                breeze: false,
                wind_angle: 0.0,
                source: 12.0,
                travel: (0.48 * spin) as f32,
                line_width: 3.0,
                inner: (0.5 + 1.2 * leave) as f32,
                outer: 3.2,
                mist: (0.6 * (PI * leave).sin()) as f32,
            };
            frame.draw(wind.at(full).opacity((dep_op * 0.65) as f32));
        }

        if let Some(panel) = panel.filter(|_| stage.capturing()) {
            let area = Rect::new(rect.x - rect.w * 0.65, rect.y - rect.h * 0.65, rect.w * 2.3, rect.h * 2.3);
            frame.draw(Vortex { source: panel.smooth(), opening: opening as f32, spin: spin as f32 }.at(area));
        }
    }
}

pub fn launcher_transition(_: Rect, _: f32, clock: EffectClock) -> (LauncherStage, impl LauncherBody) {
    (LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock), AirLauncher { drift: DriftField(None) })
}

// ── Wallpaper transition ──

const SPREAD_TIME: f64 = 1.3;

struct AirWallpaper {
    outgoing: Texture,
    drift: DriftField,
}

impl WallpaperBody for AirWallpaper {
    fn time(&self, clock: &EffectClock) -> f64 {
        clock.sim_time
    }

    fn render(&mut self, frame: &Frame, stage: &WallpaperStage) {
        let (wf, hf) = frame.size;
        let ((w, h), sweep, sim_time) = ((wf as f64, hf as f64), (stage.clock.clock / SPREAD_TIME).min(1.0), stage.clock.sim_time);
        let (cx, cy) = (w * 0.5, h * 0.55);
        let reach = (w * 0.5).hypot(h * 0.55) * 1.1 + 40.0;
        let (eye, twist) = (sweep.powf(1.6) * reach, 1.25 * (PI * (sweep * 1.15).min(1.0)).sin());
        let (full, center) = (Rect::new(0.0, 0.0, wf, hf), (cx as f32, cy as f32));

        if sweep < 1.0 {
            frame.draw(Whirlwind { source: self.outgoing.smooth(), eye: eye as f32, twist: twist as f32 }.at(full));
        }

        let wind_op = (sweep / 0.08).min(1.0 - ((sweep - 0.75) / 0.25).max(0.0));
        if wind_op > 0.0 {
            let axes = (300.0, 300.0);
            let inner = (eye / 300.0 * 0.95).max(0.2);
            let drift = self.drift.sample(frame, full, center, axes, 40.0);
            let wind = Wind {
                drift,
                center,
                axes,
                breeze: false,
                wind_angle: 0.0,
                source: 24.0,
                travel: (4.0 * sweep + 0.3 * sim_time) as f32,
                line_width: 4.0,
                inner: inner as f32,
                outer: (inner + 2.6) as f32,
                mist: (0.8 * (PI * sweep).sin()) as f32,
            };
            frame.draw(wind.at(full).opacity(wind_op as f32));
        }

        let debris_op = (sweep / 0.1).min(1.0 - ((sweep - 0.7) / 0.3).max(0.0));
        Debris {
            center,
            leaves: 12.0,
            dust: 22.0,
            r0: (80.0 + eye * 1.05) as f32,
            spin: 1.0,
            head: (sweep * 7.0 + sim_time * 0.5) as f32,
            leaf_size: 18.0,
            turbulence: 20.0,
            mask: Rect::default(),
            mask_radius: 10.0,
        }
        .draw(frame, debris_op as f32);
    }
}

pub fn wallpaper_transition(_: (f32, f32), outgoing: Texture, _: &Rc<Texture>, clock: EffectClock) -> (WallpaperStage, impl WallpaperBody + use<>) {
    (WallpaperStage::new(SPREAD_TIME, clock), AirWallpaper { outgoing, drift: DriftField(None) })
}
