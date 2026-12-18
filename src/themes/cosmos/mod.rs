//! Cosmos theme effects: orrery clock face, ringed planet knob, stardust/constellation
//! interactions, solar-system launcher transition, and supernova wallpaper wipe.
use std::{f32::consts::PI, f64::consts::TAU, rc::Rc};

use crate::{
    fx_set, fx_with,
    themes::fx::{
        clock::EffectClock,
        gpu::Texture,
        item::{Rect, ShaderItem},
        knob::{Hand, KnobEffect, KnobTrail, SimpleKnob, centered},
        palette::{Color, Palette, alpha, mix},
        particles::{Particles, Spawn},
        random, rnd,
        stage::{Face, Launcher, LauncherBody, LauncherStage, Owed, ParticlesOnly, Wallpaper, WallpaperBody, WallpaperStage, switch_thumb},
        target::{Effect, Frame, InteractionEffect, LauncherEffect},
    },
};

fn hot(p: &Palette) -> Color {
    mix(p.text, p.yellow, 0.15).lighter(1.2)
}

// ── Clock face & Knob ──

pub fn clock_face(p: &Palette, x: f32, y: f32, size: f32) -> Face {
    Face::new(
        "cosmos/Clock.frag",
        [
            ("cSpace", p.mantle),
            ("cDeep", p.crust),
            ("cRim", p.surface2),
            ("cText", p.text),
            ("cDim", p.subtext),
            ("cSun", p.yellow),
            ("cSunEdge", p.accent),
            ("cHour", p.error),
            ("cHourBand", p.peach),
            ("cMinute", p.sky),
            ("cMinuteBand", p.teal),
            ("cNebula", p.pink),
        ],
        x,
        y,
        size,
    )
}

pub fn knob(p: &Palette, hand: &Hand) -> impl KnobEffect + use<> {
    SimpleKnob::new(
        "cosmos/Knob.frag",
        [("cBody", p.accent), ("cBand", mix(p.peach, p.crust, 0.3)), ("cLight", p.text), ("cShade", p.crust), ("cRing", p.subtext_bright)],
        hand,
        false,
        None,
        KnobTrail::None,
        0.5,
        |h| (centered(h.size, 2.4), None, None),
    )
}

// ── Control interactions ──

struct CosmosInteractions {
    dust_owed: Owed,
    glint_owed: Owed,
    glint_every: f64,
}

impl Default for CosmosInteractions {
    fn default() -> Self {
        Self { dust_owed: Owed::default(), glint_owed: Owed::default(), glint_every: 60.0 }
    }
}

impl ParticlesOnly<CosmosInteractions> {
    fn mote(&mut self, x: f64, y: f64, vx: f64, vy: f64) {
        self.bits.emit(0.0, Spawn::at(x, y, rnd(0.5, 0.9), rnd(4.0, 7.0).round()).vel(vx, vy).drag(2.0).z(1.0));
    }

    fn glint(&mut self, x: f64, y: f64, size: f64) {
        self.bits.emit(1.0, Spawn::at(x, y, 0.4, size).z(2.0));
    }

    fn constellation(&mut self, x: f64, y: f64, size: f64, life: f64, room: f64, area: Option<Rect>) {
        let keep_off = area.map_or([0.0; 4], |a| [a.x - x as f32, a.y - y as f32, a.w, a.h]);
        self.bits.emit(2.0, Spawn::at(x, y, life, size).z(1.0).prop("room", room as f32).prop("keepOff", keep_off));
    }
}

impl InteractionEffect for ParticlesOnly<CosmosInteractions> {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        let ((x, y, dx), back) = ((at.0 as f64, at.1 as f64, dx as f64), if dx > 0.0 { -1.0 } else { 1.0 });
        for _ in 0..self.state.dust_owed.drain(dx.abs(), 30.0, 5.0) {
            self.mote(x + back * rnd(2.0, 8.0), y + rnd(-7.0, 7.0), back * rnd(5.0, 35.0), rnd(-20.0, 20.0));
        }
        if self.state.glint_owed.trigger(dx.abs(), self.state.glint_every) {
            self.state.glint_every = rnd(40.0, 90.0);
            self.glint(x + back * rnd(6.0, 14.0), y + rnd(-8.0, 8.0), rnd(14.0, 20.0).round());
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        self.glint(x, y, 28.0);
        for i in 0..4 {
            let (a, v) = ((i as f64 + random() * 0.8) / 4.0 * TAU, rnd(0.5, 1.0) * 70.0);
            self.mote(x, y, a.cos() * v, a.sin() * v);
        }
    }

    fn pick(&mut self, area: Rect, at: (f32, f32)) {
        self.constellation(at.0 as f64, at.1 as f64, 130.0, 1.0, at.1 as f64, Some(area));
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        let (x, cy) = switch_thumb(area, on);
        if on {
            self.glint(x, cy, 26.0);
            self.constellation(x, cy, 76.0, 0.8, cy, None);
        } else {
            self.mote(x - 2.0, cy - 4.0, -15.0, -25.0);
            self.mote(x + 2.0, cy - 2.0, 15.0, -20.0);
        }
    }
}

pub fn interactions(p: &Palette, clock: EffectClock) -> impl InteractionEffect + use<> {
    let props = vec![
        ("cStar", p.text.into()),
        ("cHot", hot(p).into()),
        ("cGlow", p.accent.into()),
        ("cHaze", p.pink.into()),
        ("room", 10000.0f32.into()),
        ("keepOff", [0.0f32; 4].into()),
    ];
    ParticlesOnly::<CosmosInteractions>::new(Particles::new("cosmos/Interactions.frag", props, clock))
}

// ── Launcher transition ──

const FLARE_TIME: f32 = 0.07;
const OPEN_TIME: f32 = 0.40;
const CLOSE_TIME: f32 = 0.42;
const TAIL_TIME: f32 = 0.24;
const PERIODS: [f32; 5] = [8.0, 10.5, 13.5, 16.5, 26.0];
const RATIO: f32 = 0.46;
const TILT: f32 = -0.08;
const INNER_ORBIT: f32 = 1.2;
const OUTER_ORBIT: f32 = 2.27;
const COMET_CYCLE: f32 = 40.0;
const COMET_PACE: f32 = 4.0;
const COMET_LEAD: f32 = COMET_CYCLE / 2.0 - 1.3 * COMET_PACE;

#[derive(Default)]
struct OrreryState {
    open: f32,
    flare: f32,
    flaring: bool,
    tail: f32,
    angles: [f32; 5],
    moon_angle: f32,
    cx: f32,
    cy: f32,
    half_width: f32,
    half_height: f32,
    comet: (f32, f32),
    comet_depth: f32,
    comet_show: f32,
    comet_tail: [f32; 16],
    comet_reach: f32,
}

struct CosmosLauncher {
    s: OrreryState,
    orrery: ShaderItem,
    comet_item: ShaderItem,
    portal: ShaderItem,
    glint: ShaderItem,
}

impl CosmosLauncher {
    fn new(t: &Palette) -> Self {
        let (gold, warm, hot_c) = (t.yellow, t.accent, hot(t));
        Self {
            s: OrreryState { flaring: true, angles: [0.3, 2.5, 4.4, 1.4, 3.3], ..OrreryState::default() },
            orrery: fx_with!(ShaderItem::new("cosmos/LauncherTransition.frag"),
                "c0" => mix(t.overlay, t.text, 0.35), "c1" => mix(gold, t.text, 0.25), "c2" => t.blue, "c3" => mix(t.error, t.peach, 0.25),
                "c4" => warm, "cLand" => mix(t.teal, t.success, 0.5), "cBand" => mix(gold, t.text, 0.15), "cRing" => alpha(mix(gold, t.text, 0.35), 0.9),
                "cMoon" => mix(t.text, t.overlay, 0.3), "cShade" => t.mantle, "cOrbit" => alpha(t.text, 0.26), "cGlow" => alpha(warm, 0.3),
                "cGlint" => t.text, "cDust" => mix(t.text, gold, 0.3)),
            comet_item: fx_with!(ShaderItem::new("cosmos/LauncherTransition.comet.frag"), "cHead" => hot_c, "cDust" => mix(t.text, gold, 0.25), "cIon" => t.sky),
            portal: fx_with!(ShaderItem::new("cosmos/Portal.frag"), "outside" => 0.0f32, "ringWidth" => 1.0f32, "debris" => 0.0f32, "cHot" => hot_c, "cGlow" => warm, "cHaze" => t.pink),
            glint: fx_with!(ShaderItem::new("cosmos/Glint.frag"), "cHot" => hot_c, "cGlow" => gold),
        }
    }

    fn lift(&self) -> f32 {
        (self.s.half_height + 12.0 + self.s.half_width * TILT.sin().abs() - RATIO * self.s.half_width * (INNER_ORBIT * INNER_ORBIT - 1.0).sqrt()).max(0.0)
    }
    fn spread(&self) -> f32 {
        1.0 - (1.0 - ((self.s.open - 0.12) / 0.88).max(0.0)).powi(3)
    }
    fn scale(&self) -> f32 {
        self.s.half_width * (0.12 + 0.88 * self.spread())
    }
    fn center(&self) -> (f32, f32) {
        (self.s.cx, self.s.cy + self.lift() * self.spread())
    }

    fn comet_in_plane(&self, t: f32) -> (f32, f32) {
        let s = t + COMET_LEAD;
        let w = 1.5 * ((s % COMET_CYCLE) - COMET_CYCLE / 2.0) / COMET_PACE;
        let y = (w + (w * w + 1.0).sqrt()).cbrt();
        let d = y - 1.0 / y;
        let (r, a) = (1.5 * self.scale() * (1.0 + d * d), PI / 2.0 + 0.5 + 2.0 * d.atan());
        let side = if (s / COMET_CYCLE).floor() % 2.0 == 0.0 { 1.0 } else { -1.0 };
        (side * r * a.cos(), r * a.sin())
    }

    fn on_screen(&self, v: (f32, f32)) -> (f32, f32) {
        let ((c, s), y, ctr) = ((TILT.cos(), TILT.sin()), v.1 * RATIO, self.center());
        (ctr.0 + c * v.0 - s * y, ctr.1 + s * v.0 + c * y)
    }

    fn move_comet(&mut self, time: f32) {
        if self.scale() <= 0.0 {
            self.s.comet_show = 0.0;
            return;
        }
        let v = self.comet_in_plane(time);
        let head = self.on_screen(v);
        let r = v.0.hypot(v.1).max(1e-3);
        (self.s.comet, self.s.comet_depth) = (head, v.1 / r);
        let length = 70.0 + 90.0 * (1.5 * self.scale() / r).min(1.0);
        let mut reach = 0.0f32;
        for i in 1..=8 {
            let f = i as f32 / 8.0;
            let was = self.on_screen(self.comet_in_plane(time - 0.9 * f));
            let (ax, ay) = (was.0 - self.s.cx, was.1 - self.s.cy);
            let al = ax.hypot(ay).max(1e-3);
            let (x, y) = (0.4 * (was.0 - head.0) + length * f * ax / al, 0.4 * (was.1 - head.1) + length * f * ay / al);
            (self.s.comet_tail[(i - 1) * 2], self.s.comet_tail[(i - 1) * 2 + 1]) = (x, y);
            reach = reach.max(x.hypot(y));
        }
        self.s.comet_reach = reach;
        let m = (((time + COMET_LEAD) % COMET_CYCLE) - COMET_CYCLE / 2.0).abs() / COMET_PACE;
        self.s.comet_show = (self.s.open * 2.0).min(1.0) * (time / 2.5).min(1.0) * (4.2 - m).clamp(0.0, 1.0);
    }

    fn glint_k(&self, active: bool) -> f32 {
        if active {
            if self.s.flaring { self.s.flare } else { (1.0 - self.s.open * 2.5).max(0.0) }
        } else if self.s.open > 0.0 {
            ((0.35 - self.s.open) / 0.35).max(0.0)
        } else {
            (if self.s.flaring { self.s.flare } else { 1.0 }) * (1.0 - self.s.tail / TAIL_TIME)
        }
    }
}

impl LauncherBody for CosmosLauncher {
    fn on_active(&mut self, active: bool, _stage: &LauncherStage, _rect: Rect) {
        if active {
            self.s.flare = if self.s.open == 0.0 { (if self.s.flaring { self.s.flare } else { 1.0 }) * (1.0 - self.s.tail / TAIL_TIME) } else { 0.0 };
            (self.s.flaring, self.s.tail) = (self.s.open == 0.0, 0.0);
        }
    }

    fn advance(&mut self, real_dt: f64, stage: &mut LauncherStage, rect: Rect) {
        if stage.exit_done {
            return;
        }
        let dt = stage.clock.advance(real_dt) as f32;
        if dt <= 0.0 {
            return;
        }
        if rect.w > 0.0 && rect.h > 0.0 {
            let ((mx, my), k) = (rect.center(), if self.s.half_width == 0.0 { 1.0 } else { 1.0 - (-dt * 10.0).exp() });
            self.s.cx += (mx - self.s.cx) * k;
            self.s.cy += (my - self.s.cy) * k;
            self.s.half_width += (rect.w / 2.0 - self.s.half_width) * k;
            self.s.half_height += (rect.h / 2.0 - self.s.half_height) * k;
        }
        let w = 2.0 * PI * dt * (0.12 + 0.88 * self.spread()).powf(-1.5).min(10.0);
        for (a, p) in self.s.angles.iter_mut().zip(PERIODS) {
            *a += w / p;
        }
        self.s.moon_angle += 2.0 * PI * dt / 3.2;
        self.move_comet(stage.clock.clock as f32);
        if stage.active {
            if self.s.flaring {
                self.s.flare = (self.s.flare + dt / FLARE_TIME).min(1.0);
                self.s.flaring = self.s.flare < 1.0;
            } else {
                self.s.open = (self.s.open + dt / OPEN_TIME).min(1.0);
            }
        } else if self.s.open > 0.0 {
            self.s.open = (self.s.open - dt / CLOSE_TIME).max(0.0);
        } else {
            self.s.tail = (self.s.tail + dt).min(TAIL_TIME);
            if self.s.tail >= TAIL_TIME {
                stage.exit_done = true;
            }
        }
        (stage.enter, stage.leave) = (self.s.open as f64, f64::from(!stage.active));
    }

    fn render(&mut self, frame: &mut Frame, stage: &LauncherStage, panel: Option<&Texture>, rect: Rect, radius: f32) {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            frame.draw(&mut []);
            return;
        }
        let (time, origin, eased) = (stage.clock.clock as f32, rect.center(), 1.0 - (1.0 - self.s.open).powi(3));
        // Open the portal ahead of the orbit expansion so the input is readable early.
        let aperture = 1.0 - (1.0 - self.s.open).powi(6);
        let circle = aperture * (rect.w.hypot(rect.h) / 2.0 + 6.0);

        let (reach, lift) = (OUTER_ORBIT * self.s.half_width + 70.0, self.lift());
        let depth = RATIO * reach;
        let (x, y) = (self.s.cx - reach, self.s.cy - (self.s.half_height + 40.0).max(depth - lift));
        let o_rect = Rect::new(x, y, 2.0 * reach, self.s.cy + lift + depth - y);
        let (center, scale, fade, glint_k) = (self.center(), self.scale(), (self.s.open * 2.0).min(1.0), self.glint_k(stage.active));
        self.orrery.visible = self.s.half_width > 0.0 && self.s.open > 0.0;
        fx_set!(self.orrery.set_box(o_rect),
            "rect" => o_rect, "panel" => rect, "radius" => radius, "origin" => origin, "circle" => circle,
            "sun" => (self.s.cx, self.s.cy), "center" => center, "scale" => scale, "fade" => fade, "glow" => eased, "time" => time,
            "angles" => [self.s.angles[0], self.s.angles[1], self.s.angles[2], self.s.angles[3]], "angle4" => self.s.angles[4], "moonAngle" => self.s.moon_angle);

        let (c_reach, (dx, dy)) = (self.s.comet_reach * 1.3 + 16.0, (self.s.comet.0 - self.s.cx, self.s.comet.1 - self.s.cy));
        let (l, c_rect, t) =
            (dx.hypot(dy).max(1e-3), Rect::new(self.s.comet.0 - c_reach, self.s.comet.1 - c_reach, 2.0 * c_reach, 2.0 * c_reach), &self.s.comet_tail);
        self.comet_item.visible = self.s.half_width > 0.0 && self.s.comet_show > 0.0;
        fx_set!(self.comet_item.set_box(c_rect),
            "rect" => c_rect, "panel" => rect, "radius" => radius, "away" => (dx / l, dy / l),
            "tail01" => [t[0], t[1], t[2], t[3]], "tail23" => [t[4], t[5], t[6], t[7]],
            "tail45" => [t[8], t[9], t[10], t[11]], "tail67" => [t[12], t[13], t[14], t[15]],
            "size" => 1.7 * (1.0 + 0.3 * self.s.comet_depth), "k" => self.s.comet_show, "time" => time);

        let p_rect = Rect::new(rect.x - 28.0, rect.y - 28.0, rect.w + 56.0, rect.h + 56.0);
        self.portal.visible = stage.capturing() && panel.is_some();
        fx_set!(self.portal.set_source(panel).set_box(p_rect),
            "rect" => p_rect, "panel" => rect, "radius" => radius, "origin" => origin, "circle" => circle,
            "lens" => 14.0 * (1.0 - aperture), "ring" => self.s.open > 0.0 && self.s.open < 1.0);

        self.glint.visible = glint_k > 0.001;
        fx_set!(self.glint.set_rect(origin.0 - 100.0, origin.1 - 100.0, 200.0, 200.0), "k" => glint_k, "spin" => 0.2 + self.s.open * 0.8);
        frame.draw(&mut [&mut self.orrery, &mut self.comet_item, &mut self.portal, &mut self.glint]);
    }
}

pub fn launcher_transition(p: &Palette, rect: Rect, radius: f32, clock: EffectClock) -> impl LauncherEffect + use<> {
    Launcher::new(LauncherStage::new(OPEN_TIME as f64, CLOSE_TIME as f64, TAIL_TIME as f64, clock), rect, radius, CosmosLauncher::new(p))
}

// ── Wallpaper transition ──

const WALL_FLARE_TIME: f64 = 0.3;
const WALL_SWEEP_TIME: f64 = 1.3;
const GLINT_SIZE: f32 = 520.0;

struct CosmosWallpaper {
    outgoing: Texture,
    portal: ShaderItem,
    glint: ShaderItem,
}

impl WallpaperBody for CosmosWallpaper {
    fn render(&mut self, frame: &mut Frame, stage: &WallpaperStage) {
        let ((wf, hf), clock) = (frame.size, stage.clock.clock);
        let (w, h) = (wf as f64, hf as f64);
        let (flare, sweep) = ((clock / WALL_FLARE_TIME).min(1.0), ((clock - WALL_FLARE_TIME) / WALL_SWEEP_TIME).clamp(0.0, 1.0));
        let ((ox, oy), max_r, eased) = ((w / 2.0, h / 2.0), w.hypot(h) / 2.0 + 40.0, 1.0 - (1.0 - sweep).powf(2.2));
        let full = Rect::new(0.0, 0.0, wf, hf);

        self.portal.visible = sweep < 1.0;
        fx_set!(self.portal.set_texture("source", &self.outgoing, true).set_box(full),
            "rect" => full, "panel" => full, "origin" => (ox as f32, oy as f32), "circle" => (eased * max_r) as f32,
            "lens" => (40.0 * (1.0 - sweep * 0.6)) as f32, "ring" => if sweep > 0.0 { (1.0 - sweep.powi(4)) as f32 } else { 0.0 });

        let k = if sweep == 0.0 { flare } else { (1.0 - sweep * 1.6).max(0.0) };
        self.glint.visible = k > 0.001;
        fx_set!(self.glint.set_rect(ox as f32 - GLINT_SIZE / 2.0, oy as f32 - GLINT_SIZE / 2.0, GLINT_SIZE, GLINT_SIZE),
            "k" => k as f32, "spin" => (0.2 + eased * 0.6) as f32);
        frame.draw(&mut [&mut self.portal, &mut self.glint]);
    }
}

pub fn wallpaper_transition(p: &Palette, _width: f32, _height: f32, outgoing: Texture, _incoming: &Rc<Texture>, clock: EffectClock) -> impl Effect + use<> {
    let hot_c = hot(p);
    Wallpaper::new(
        WALL_FLARE_TIME + WALL_SWEEP_TIME,
        clock,
        CosmosWallpaper {
            outgoing,
            portal: fx_with!(ShaderItem::new("cosmos/Portal.frag"),
                "radius" => 0.0f32, "outside" => 1.0f32, "ringWidth" => 3.0f32, "debris" => 1.0f32, "cHot" => hot_c, "cGlow" => p.accent, "cHaze" => p.pink),
            glint: fx_with!(ShaderItem::new("cosmos/Glint.frag"), "cHot" => hot_c, "cGlow" => p.yellow),
        },
    )
}
