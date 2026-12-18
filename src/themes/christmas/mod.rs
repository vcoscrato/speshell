//! Christmas theme: wreath clock face, bauble and fairy-light knob, snowflake and
//! glint interactions, frost-and-present launcher transition, and frost-and-thaw
//! wallpaper transition.
use std::{f64::consts::PI, rc::Rc};

use crate::{
    fx_set, fx_with,
    themes::fx::{
        clock::EffectClock,
        gpu::Texture,
        item::{Rect, ShaderItem},
        knob::{Hand, KnobEffect},
        palette::{Color, Palette, mix},
        particles::{Particles, Spawn},
        random, rnd,
        stage::{Animated, Face, Launcher, LauncherBody, LauncherStage, Owed, ParticlesOnly, Wallpaper, WallpaperBody, WallpaperStage},
        target::{Effect, Frame, InteractionEffect, LauncherEffect},
    },
};

macro_rules! color_fns {
    ($t:ident; $($name:ident => $expr:expr),+ $(,)?) => { $(fn $name($t: &Palette) -> Color { $expr })+ };
}
color_fns! { t;
    snow => mix(t.text, t.sky, 0.12), snow_shade => mix(mix(t.text, t.blue, 0.4), t.bg, 0.35),
    ice => mix(t.sky, t.text, 0.35), pine => mix(t.success, t.crust, 0.5), pine_deep => mix(t.success, t.crust, 0.75),
    gold => mix(t.yellow, t.peach, 0.2), gold_deep => mix(gold(t), t.crust, 0.4), glow => t.yellow.lighter(1.25),
}
fn bulbs(t: &Palette) -> [Color; 5] {
    [t.error, t.yellow, t.success, t.sky, t.peach]
}

// ── Clock face ──

pub fn clock_face(p: &Palette, x: f32, y: f32, size: f32) -> Face {
    Face::new(
        "christmas/Clock.frag",
        [
            ("cNight", mix(p.crust, p.blue, 0.06)),
            ("cShadow", p.crust),
            ("cPineDeep", pine_deep(p)),
            ("cPine", pine(p)),
            ("cPineLight", mix(p.success, p.teal, 0.25)),
            ("cHolly", mix(p.success, p.crust, 0.4)),
            ("cHollyLight", mix(p.success, p.text, 0.25)),
            ("cBerry", p.error),
            ("cBerryDeep", mix(p.error, p.crust, 0.45)),
            ("cBerryLight", mix(p.error, p.text, 0.35)),
            ("cGold", gold(p)),
            ("cGoldDeep", gold_deep(p)),
            ("cGlint", p.text),
            ("cGlow", glow(p)),
            ("cSnow", snow(p)),
        ],
        x,
        y,
        size,
    )
}

// ── Knob ──

struct ChristmasKnob {
    hand: Hand,
    palette: Palette,
    unit: f32,
    warm: Animated,
    fill: Animated,
    near: Animated,
    kindle: Animated,
    swaying: Option<EffectClock>,
    frame_rate: u32,
    item: ShaderItem,
}

pub fn knob(p: &Palette, hand: &Hand) -> impl KnobEffect + use<> {
    let b = bulbs(p);
    let item = fx_with!(ShaderItem::new("christmas/Knob.frag"),
        "cCap" => gold_deep(p), "cCapLight" => mix(gold(p), p.text, 0.25), "cSheen" => p.text, "cGlow" => glow(p),
        "cNight" => mix(p.crust, pine_deep(p), 0.3), "cRim" => mix(p.crust, p.overlay, 0.4), "cWire" => pine(p),
        "cBulb0" => b[0], "cBulb1" => b[1], "cBulb2" => b[2], "cBulb3" => b[3], "cBulb4" => b[4]);
    let mut knob = ChristmasKnob {
        hand: *hand,
        palette: *p,
        unit: 0.0,
        warm: Animated::new(f32::from(hand.pressed), 0.22),
        fill: Animated::new(f32::from(hand.checked), 0.2),
        near: Animated::new(f32::from(hand.hovered), 0.3),
        kindle: Animated::new(1.0, 0.42),
        swaying: None,
        frame_rate: 0,
        item,
    };
    knob.follow_size();
    knob.follow_near();
    knob
}

impl ChristmasKnob {
    fn follow_size(&mut self) {
        let s = self.hand.size;
        if s > 4.0 && (self.unit == 0.0 || s < self.unit) {
            self.unit = s;
        }
    }

    fn follow_near(&mut self) {
        let active = self.near.value > 0.0;
        if active != self.swaying.is_some() {
            self.swaying = active.then(|| EffectClock::new(self.frame_rate, 1.0));
        }
    }

    fn sway(&self) -> f32 {
        let t = self.swaying.map_or(0.0, |c| c.clock as f32);
        self.near.value * (0.17 * (-2.6 * t).exp() * (9.0 * t).sin() + 0.045 * (2.4 * t).sin())
    }
}

impl KnobEffect for ChristmasKnob {
    fn set(&mut self, hand: &Hand) {
        let was = self.hand;
        self.hand = *hand;
        self.follow_size();
        if hand.checked != was.checked {
            self.kindle = Animated::new(0.0, 0.42);
            if hand.checked {
                self.kindle.set(1.0);
            }
        }
        self.warm.set(f32::from(hand.pressed));
        self.fill.set(f32::from(hand.checked));
        self.near.set(f32::from(hand.hovered));
        self.follow_near();
    }

    fn advance(&mut self, dt: f64) {
        for a in [&mut self.warm, &mut self.fill, &mut self.near, &mut self.kindle] {
            a.advance(dt);
        }
        self.follow_near();
        if let Some(c) = &mut self.swaying {
            c.advance(dt);
        }
    }

    fn animating(&self) -> bool {
        self.swaying.is_some() || [&self.warm, &self.fill, &self.near, &self.kindle].iter().any(|a| a.running())
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.frame_rate = fps;
        if let Some(c) = &mut self.swaying {
            c.frame_rate = fps;
        }
    }

    fn bounds(&self) -> Rect {
        let (h, s) = (self.hand, self.hand.size);
        match h.switch_area {
            Some(a) => {
                let m = s * 0.35;
                Rect::new(a.x - m, a.y - m, a.w + 2.0 * m, a.h + 2.0 * m)
            }
            None => {
                let (reach, m) = (h.travel + s / 2.0, s * 0.6);
                Rect::new(s / 2.0 - reach - m, s / 2.0 - s * 1.1, reach + m + s * 1.1, s * 2.2)
            }
        }
    }

    fn render(&mut self, frame: &mut Frame, at: (f32, f32)) {
        let (h, p, b) = (self.hand, self.palette, self.bounds());
        let (s, switch, area) = (h.size, h.switch_area.is_some(), h.switch_area.unwrap_or_default());
        let (reach, body) = match h.switch_area {
            Some(a) => (0.0, [a.x - b.x, a.y - b.y, a.w, a.h]),
            None => (h.travel + s / 2.0, [0.0; 4]),
        };
        let gilt = if switch { self.fill.value } else { 0.0 };
        let ball = if switch { mix(mix(p.error, p.crust, 0.3), gold(&p), gilt) } else { p.error };
        let band = if switch { mix(gold_deep(&p), p.error, gilt) } else { gold(&p) };
        let turn = (h.travel - if switch { (area.w - s) / 2.0 } else { 0.0 }) / (self.unit * 0.41).max(1.0) + self.sway();
        fx_set!(self.item.set_rect(at.0 + b.x, at.1 + b.y, b.w, b.h),
            "area" => (b.w, b.h), "center" => (s / 2.0 - b.x, s / 2.0 - b.y), "body" => body, "size" => s,
            "unit" => self.unit.max(1.0), "back" => reach, "turn" => turn, "warm" => self.warm.value,
            "lit" => if switch { self.fill.value } else { 1.0 }, "kindle" => if switch { self.kindle.value } else { 1.0 },
            "cBall" => ball, "cBallLight" => mix(ball, p.text, 0.3), "cBallShade" => mix(ball, p.crust, 0.3),
            "cBallDeep" => mix(ball, p.crust, 0.58), "cBand" => band, "cBandShade" => mix(band, p.crust, 0.35));
        frame.draw(&mut [&mut self.item]);
    }
}

// ── Interactions ──

const GLINT: f64 = 0.0;
const FLAKE: f64 = 1.0;
const MOTE: f64 = 2.0;
const BLOOM: f64 = 3.0;

struct ChristmasState {
    moved: Owed,
    due: f64,
    snow_next: bool,
}

impl Default for ChristmasState {
    fn default() -> Self {
        Self { moved: Owed::default(), due: 70.0, snow_next: false }
    }
}

pub fn interactions(p: &Palette, clock: EffectClock) -> impl InteractionEffect + use<> {
    let props = vec![
        ("turn", 0.0_f32.into()),
        ("cSnow", snow(p).into()),
        ("cIce", ice(p).into()),
        ("cShade", pine_deep(p).into()),
        ("cSheen", p.text.into()),
        ("cGlow", glow(p).into()),
        ("cGold", gold(p).into()),
    ];
    ParticlesOnly::<ChristmasState>::new(Particles::new("christmas/Bits.frag", props, clock))
}

impl ParticlesOnly<ChristmasState> {
    fn mote(&mut self, x: f64, y: f64, vx: f64, vy: f64, delay: f64, life: f64) {
        let p = Spawn::at(x, y, life, rnd(6.0, 9.0).round()).vel(vx, vy).gravity(70.0).drag(2.2).delay(delay).spin(rnd(0.0, 60.0), rnd(-120.0, 120.0));
        self.bits.emit(MOTE, p);
    }
}

impl InteractionEffect for ParticlesOnly<ChristmasState> {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        if !self.state.moved.trigger(dx.abs() as f64, self.state.due) {
            return;
        }
        self.state.due = rnd(55.0, 100.0);
        let ((x, y), away) = ((at.0 as f64, at.1 as f64), if dx > 0.0 { -1.0 } else { 1.0 });
        if self.state.snow_next {
            for i in 0..2 {
                self.mote(x + away * rnd(3.0, 7.0), y - rnd(4.0, 8.0), away * rnd(15.0, 45.0), -rnd(25.0, 50.0), i as f64 * 0.06, 0.55);
            }
        } else {
            self.bits.emit(GLINT, Spawn::at(x - rnd(2.0, 4.0), y - rnd(3.0, 5.0), 0.35, rnd(8.0, 11.0).round()));
        }
        self.state.snow_next = !self.state.snow_next;
    }

    fn release(&mut self, at: (f32, f32)) {
        self.bits.emit(GLINT, Spawn::at(at.0 as f64 - 3.0, at.1 as f64 - 4.0, 0.4, 11.0));
    }

    fn pick(&mut self, _area: Rect, at: (f32, f32)) {
        let ((x, y), turn) = ((at.0 as f64, at.1 as f64), rnd(0.0, PI / 3.0));
        self.bits.emit(FLAKE, Spawn::at(x, y, 0.8, 56.0).prop("turn", turn as f32));
        let (first, n) = (rnd(0.0, 6.0).floor(), 3 + rnd(0.0, 2.0).floor() as u32);
        for i in 0..n {
            let (a, r) = (turn + (first + i as f64 * if n == 3 { 2.0 } else { 1.5 }) * PI / 3.0, rnd(8.0, 14.0));
            self.mote(x + a.cos() * r, y + a.sin() * r, a.cos() * rnd(8.0, 20.0), a.sin() * 8.0 + rnd(0.0, 10.0), 0.4 + rnd(0.0, 0.06), rnd(0.42, 0.55));
        }
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        let (ax, ay, aw, ah) = (area.x as f64, area.y as f64, area.w as f64, area.h as f64);
        if on {
            self.bits.emit(BLOOM, Spawn::at(ax + aw * 0.36, ay + ah * 0.5, 0.5, (aw * 0.95).round()).delay(0.08));
        } else {
            for i in 0..3 {
                self.mote(ax + aw * rnd(0.5, 0.85), ay + ah * rnd(0.2, 0.4), rnd(-15.0, 15.0), -rnd(30.0, 50.0), i as f64 * 0.05, 0.6);
            }
        }
    }
}

// ── Launcher transition ──

const ENTER_TIME: f64 = 0.25;
const EXIT_TIME: f64 = 0.6;
const TAIL_TIME: f64 = 0.05;
const HANG_START: f32 = 0.45;
const HANG_TIME: f32 = 3.0;
const ROWS: u32 = 3 * (64 + 40) + 560 + 3 * (128 + 1 + 128 + 28 + 22);

struct ChristmasLauncher {
    open: f64,
    top_runs: i32,
    swags: i32,
    bulbs: i32,
    last_size: (f32, f32),
    tilt: f32,
    decor: ShaderItem,
    present: ShaderItem,
}

pub fn launcher_transition(p: &Palette, rect: Rect, radius: f32, clock: EffectClock) -> impl LauncherEffect + use<> {
    let (b, paper_back) = (bulbs(p), mix(p.text, p.rosewater, 0.4));
    let decor = fx_with!(ShaderItem::new("christmas/LauncherTransition.decor.frag").grid_size(1, ROWS - 1),
        "exitTime" => EXIT_TIME as f32, "hangStart" => HANG_START, "cWire" => mix(pine_deep(p), p.crust, 0.3),
        "cWireLit" => pine(p), "cSocket" => pine_deep(p), "cSocketLit" => mix(p.success, p.teal, 0.25),
        "cBulb0" => b[0], "cBulb1" => b[1], "cBulb2" => b[2], "cBulb3" => b[3], "cBulb4" => b[4],
        "cGlint" => p.text, "cDark" => p.crust, "cSnow" => snow(p), "cSnowShade" => snow_shade(p), "cSnowLit" => p.text);
    let present = fx_with!(ShaderItem::new("christmas/LauncherTransition.frag"),
        "cFrost" => mix(ice(p), p.bg, 0.3), "cIce" => ice(p), "cFrostLit" => p.text, "cPaper" => p.error,
        "cPaperDeep" => mix(p.error, p.crust, 0.45), "cPaperLit" => mix(p.error, p.rosewater, 0.22),
        "cPaperBack" => paper_back, "cPaperBackShade" => mix(paper_back, p.overlay, 0.45),
        "cGold" => gold(p), "cGoldDeep" => gold_deep(p), "cGoldLit" => mix(gold(p), p.text, 0.5), "cShadow" => p.crust);
    let mut body = ChristmasLauncher { open: 0.0, top_runs: 0, swags: 0, bulbs: 0, last_size: (rect.w, rect.h), tilt: 1.0, decor, present };
    body.relayout(rect, radius);
    Launcher::new(LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock), rect, radius, body)
}

impl ChristmasLauncher {
    fn held(n: i32, length: f64, target: f64, least: i32) -> i32 {
        let each = length / n.max(1) as f64;
        if n >= least && each > target * 0.7 && each < target * 1.45 { n } else { least.max((length / target).round() as i32) }
    }

    fn relayout(&mut self, rect: Rect, radius: f32) {
        let (w, h) = (rect.w as f64, rect.h as f64);
        let r = (radius as f64).min(w / 2.0).min(h / 2.0).max(0.0);
        let (top, rest) = (w - 2.0 * r + PI * r, w + 2.0 * h - 6.0 * r + PI * r);
        self.top_runs = Self::held(self.top_runs, top, 170.0, 1);
        self.swags = Self::held(self.swags, rest, 115.0, 2);
        self.bulbs = Self::held(self.bulbs, top + rest, 27.0, 8).min(128);
    }
}

impl LauncherBody for ChristmasLauncher {
    fn on_active(&mut self, active: bool, stage: &LauncherStage, _rect: Rect) {
        if !active && stage.leave == 0.0 {
            self.tilt = if random() < 0.5 { -1.0 } else { 1.0 };
        }
    }

    fn advance(&mut self, real_dt: f64, stage: &mut LauncherStage, _rect: Rect) {
        // An interrupted exit should unwrap immediately, even halfway through the bow.
        if stage.active && stage.leave > 0.0 {
            stage.leave = 0.0;
            stage.enter = 1.0;
        }
        if let Some(dt) = stage.advance(real_dt)
            && stage.active
            && stage.leave == 0.0
        {
            self.open += dt;
        }
    }

    fn render(&mut self, frame: &mut Frame, stage: &LauncherStage, panel: Option<&Texture>, pr: Rect, radius: f32) {
        if pr.w <= 0.0 || pr.h <= 0.0 {
            return;
        }
        if (pr.w, pr.h) != self.last_size {
            self.last_size = (pr.w, pr.h);
            self.relayout(pr, radius);
        }
        let (leave, span) = (stage.leave, LauncherStage::span);
        let up = span(leave, 0.5, 1.0);
        let lift_y = (-360.0 * up * up + 5.0 * (PI * span(leave, 0.42, 0.56)).sin()) as f32;

        let (dx, dy) = (pr.x - 180.0, pr.y - 200.0);
        self.decor.visible = self.open > 0.3 && leave < 1.0;
        fx_set!(self.decor.set_rect(dx, dy, pr.w + 360.0, pr.h + 380.0),
            "origin" => (dx, dy), "rect" => pr, "radius" => radius, "time" => stage.clock.sim_time as f32,
            "open" => self.open as f32, "leave" => leave as f32, "topRuns" => self.top_runs as f32,
            "swags" => self.swags as f32, "bulbs" => self.bulbs as f32, "hangGap" => HANG_TIME / (self.top_runs + self.swags).max(1) as f32);

        let wrapped = leave > 0.0;
        let (pad, pad_top) = if wrapped { (pr.w * 0.5 + 10.0, pr.h * 0.3 + 40.0 - lift_y) } else { (24.0, 24.0) };
        let (x, y, w, h) = (pr.x - pad, pr.y - pad_top, pr.w + 2.0 * pad, pr.h + pad_top + if wrapped { pr.h * 0.3 + 20.0 } else { 24.0 });
        let (rime, capturing) = ((span(self.open, 0.1, 0.6) * (1.0 - span(leave, 0.0, 0.22))) as f32, stage.capturing());
        self.present.visible = panel.is_some() && (capturing || rime > 0.0);
        fx_set!(self.present.set_source(panel).set_rect(x, y, w, h),
            "origin" => (x, y), "resolution" => (w, h), "rect" => pr, "radius" => radius,
            "capture" => capturing, "thaw" => stage.enter as f32, "rime" => rime, "leave" => leave as f32,
            "lift" => [0.0, lift_y, (1.0 - 0.25 * up.powf(1.5)) as f32, self.tilt * 0.13 * up.powf(1.3) as f32],
            "fade" => (1.0 - span(leave, 0.82, 1.0)) as f32);

        if wrapped {
            frame.draw(&mut [&mut self.decor, &mut self.present]);
        } else {
            frame.draw(&mut [&mut self.present, &mut self.decor]);
        }
    }
}

// ── Wallpaper transition ──

const GROW_END: f32 = 0.85;
const THAW_END: f32 = 1.82;
const WALLPAPER_DURATION: f64 = 1.94;

fn random_picks() -> (f32, Vec<[f64; 4]>) {
    let (seed, n) = (random() as f32, 5 + usize::from(random() < 0.5));
    let mut order: Vec<usize> = (0..n).collect();
    for i in (1..n).rev() {
        order.swap(i, (random() * (i + 1) as f64) as usize);
    }
    let spots = order
        .iter()
        .enumerate()
        .map(|(i, &slot)| {
            [(slot as f64 + 0.2 + 0.6 * random()) / n as f64, 0.2 + 0.6 * random(), 0.8 + 0.08 * i as f64 + 0.06 * random(), 0.55 + 0.6 * random()]
        })
        .collect();
    (seed, spots)
}

struct ChristmasWallpaper {
    size: (f32, f32),
    picks: Vec<[f64; 4]>,
    spots: [[f32; 4]; 6],
    thaw_scale: f32,
    outgoing: Texture,
    incoming: Rc<Texture>,
    field: Option<Texture>,
    frost_pass: ShaderItem,
    item: ShaderItem,
}

pub fn wallpaper_transition(p: &Palette, width: f32, height: f32, outgoing: Texture, incoming: &Rc<Texture>, clock: EffectClock) -> impl Effect + use<> {
    wallpaper_with_picks(p, (width, height), outgoing, incoming, clock, random_picks())
}

pub(super) fn wallpaper_with_picks(
    p: &Palette,
    (width, height): (f32, f32),
    outgoing: Texture,
    incoming: &Rc<Texture>,
    clock: EffectClock,
    (seed, picks): (f32, Vec<[f64; 4]>),
) -> impl Effect + use<> {
    let frost_pass =
        fx_with!(ShaderItem::new("christmas/WallpaperTransition.frost.frag").blending(false), "seed" => seed, "growEnd" => GROW_END, "thawEnd" => THAW_END);
    let item = fx_with!(ShaderItem::new("christmas/WallpaperTransition.frag"),
        "seed" => seed, "thawEnd" => THAW_END, "cIce" => ice(p), "cSnow" => snow(p), "cShade" => snow_shade(p), "cGlint" => p.text);
    let mut body = ChristmasWallpaper {
        size: (width, height),
        picks,
        spots: [[0.0; 4]; 6],
        thaw_scale: 1.0,
        outgoing,
        incoming: Rc::clone(incoming),
        field: None,
        frost_pass,
        item,
    };
    body.place(width, height);
    Wallpaper::new(WALLPAPER_DURATION, clock, body)
}

impl ChristmasWallpaper {
    fn place(&mut self, width: f32, height: f32) {
        (self.size, self.field) = ((width, height), None);
        let n = self.picks.len().min(6);
        if width <= 0.0 || height <= 0.0 || n == 0 {
            (self.spots, self.thaw_scale) = ([[0.0; 4]; 6], 1.0);
            return;
        }
        let (w, h) = (width as f64, height as f64);
        let mut spots = [[0.0_f32; 4]; 6];
        for (s, p) in spots.iter_mut().zip(&self.picks) {
            *s = [(p[0] * w) as f32, (p[1] * h) as f32, p[2] as f32, (p[3] * h) as f32];
        }
        let mut far: f64 = 0.1;
        for y in 0..=12 {
            for x in 0..=20 {
                let (px, py) = (x as f64 / 20.0 * w, y as f64 / 12.0 * h);
                let near = spots[..n]
                    .iter()
                    .filter(|s| s[3] > 0.0)
                    .map(|s| (px - s[0] as f64).hypot(1.6 * (py - s[1] as f64)) / s[3] as f64)
                    .fold(f64::INFINITY, f64::min);
                if near.is_finite() {
                    far = far.max(near);
                }
            }
        }
        (self.spots, self.thaw_scale) = (spots, far as f32);
    }
}

impl WallpaperBody for ChristmasWallpaper {
    fn render(&mut self, frame: &mut Frame, stage: &WallpaperStage) {
        let (w, h) = frame.size;
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        if (w, h) != self.size {
            self.place(w, h);
        }
        frame.gpu.generate_mipmaps(&self.outgoing);
        frame.gpu.generate_mipmaps(&self.incoming);
        if self.field.is_none() {
            let scale = (1080.0 / h.max(1.0)).min(1.0);
            let (fw, fh) = ((w * scale).ceil().max(1.0), (h * scale).ceil().max(1.0));
            let field = frame.gpu.layer(fw as u32, fh as u32, true);
            fx_set!(self.frost_pass.set_rect(0.0, 0.0, fw, fh), "resolution" => (w, h), "thawScale" => self.thaw_scale);
            for (name, s) in ["spot0", "spot1", "spot2", "spot3", "spot4", "spot5"].into_iter().zip(self.spots) {
                self.frost_pass.set(name, s);
            }
            frame.draw_into(&field, (fw, fh), &mut [&mut self.frost_pass]);
            self.field = Some(field);
        }
        if let Some(field) = &self.field {
            self.item.set_texture("field", field, true);
        }
        fx_set!(self.item.set_texture("outgoing", &self.outgoing, true).set_texture("incoming", &self.incoming, true).set_rect(0.0, 0.0, w, h),
            "resolution" => (w, h), "time" => stage.clock.clock as f32);
        frame.draw(&mut [&mut self.item]);
    }
}
