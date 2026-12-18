//! Sugar theme effects: raspberry tart clock, piping bag & éclair knob, sugar sparkle/sift
//! interactions, frosted & bitten launcher, and pouring glaze wallpaper transition.
use std::{
    f64::consts::{FRAC_1_SQRT_2, PI},
    rc::Rc,
};

use crate::{
    fx_set, fx_with,
    themes::fx::{
        Effect, Frame, InteractionEffect, LauncherEffect, Rect, Texture,
        clock::EffectClock,
        item::ShaderItem,
        knob::{Hand, KnobEffect, Smoothed, Spring, out_back},
        palette::{Color, Palette, mix},
        particles::{Particles, Spawn},
        random, rnd,
        stage::{Animated, Face, Launcher, LauncherBody, LauncherStage, Owed, ParticlesOnly, Wallpaper, WallpaperBody, WallpaperStage},
    },
};

macro_rules! color_fns {
    ($t:ident; $($name:ident => $expr:expr),+ $(,)?) => { $(fn $name($t: &Palette) -> Color { $expr })+ };
}
color_fns! { t;
    frosting_light => mix(t.accent, t.text, 0.55), frosting_shade => mix(t.accent, t.crust, 0.3),
    cream => mix(t.text, t.yellow, 0.18), sponge => mix(mix(t.yellow, t.peach, 0.35), t.text, 0.25),
    chocolate => mix(t.bg, t.peach, 0.12), choux => mix(sponge(t), chocolate(t), 0.42),
    choux_deep => mix(sponge(t), chocolate(t), 0.72), sparkle => t.text.lighter(1.04),
    berry => mix(t.error, t.crust, 0.12), berry_deep => mix(t.error, t.crust, 0.6),
    berry_light => mix(t.error, t.text, 0.3), metal => mix(t.subtext, t.text, 0.35), metal_shade => mix(t.overlay, t.bg, 0.2),
}

// ── Particles & Clock ──

const SPARKLE: f64 = 0.0;
const SIFT: f64 = 1.0;
const PUFF: f64 = 2.0;
const CRUMB: f64 = 3.0;

fn bits(t: &Palette, clock: EffectClock) -> Particles {
    let props = vec![
        ("cInk", t.crust.into()),
        ("cFrost", t.accent.into()),
        ("cFrostLight", frosting_light(t).into()),
        ("cFrostShade", frosting_shade(t).into()),
        ("cSparkle", sparkle(t).into()),
        ("cCream", cream(t).into()),
        ("cSponge", sponge(t).into()),
    ];
    Particles::new("sugar/Bits.frag", props, clock)
}

pub fn clock_face(p: &Palette, x: f32, y: f32, size: f32) -> Face {
    Face::new(
        "sugar/Clock.frag",
        [
            ("cCrust", choux(p)),
            ("cCrustDeep", choux_deep(p)),
            ("cCrustLight", sponge(p)),
            ("cCream", cream(p)),
            ("cCreamShade", mix(cream(p), chocolate(p), 0.3)),
            ("cSheen", sparkle(p)),
            ("cChocolate", chocolate(p)),
            ("cChocolateDark", mix(chocolate(p), p.crust, 0.55)),
            ("cBerry", berry(p)),
            ("cBerryDeep", berry_deep(p)),
            ("cBerryLight", berry_light(p)),
        ],
        x,
        y,
        size,
    )
}

// ── Knob ──

struct SugarKnob {
    hand: Hand,
    pointer_x: f32,
    near: Smoothed,
    moving: bool,
    settle: f64,
    back: bool,
    scrape: Animated,
    squeeze: Animated,
    trail: Spring,
    turn: f32,
    lift: Animated,
    slider: ShaderItem,
    switch: ShaderItem,
}

fn lift_of(hand: &Hand) -> f32 {
    if hand.pressed {
        0.0
    } else if hand.hovered {
        1.0
    } else {
        0.5
    }
}

impl SugarKnob {
    fn near_target(&self) -> f32 {
        let h = self.hand;
        if h.pressed || h.hovered && self.moving {
            1.0
        } else if !h.hovered {
            0.0
        } else {
            let s = h.size.max(1.0);
            1.0 - (((self.pointer_x - h.travel).abs() - s) / (s * 5.0)).clamp(0.0, 1.0)
        }
    }

    fn follow_near(&mut self) {
        if self.near.value == 0.0 {
            self.back = false;
        }
        self.scrape.set(f32::from(self.back));
    }
}

impl KnobEffect for SugarKnob {
    fn set(&mut self, hand: &Hand) {
        let was = self.hand;
        self.hand = *hand;
        if hand.travel != was.travel {
            let (t, s) = (hand.travel, hand.size);
            if (self.back && t < self.turn) || (!self.back && t > self.turn) {
                self.turn = t;
            } else if (t - self.turn).abs() > (s * 0.7).max(12.0) {
                (self.back, self.turn) = (!self.back, t);
            }
            if hand.hovered {
                (self.moving, self.settle) = (true, 0.7);
            }
        }
        if hand.pointer != was.pointer {
            self.pointer_x = hand.pointer.0 - hand.size / 2.0 + hand.travel;
        }
        self.near.set(self.near_target());
        self.scrape.set(f32::from(self.back));
        self.squeeze.set(f32::from(hand.pressed));
        self.trail.set(hand.travel);
        self.lift.set(lift_of(hand));
    }

    fn advance(&mut self, dt: f64) {
        if self.moving {
            self.settle -= dt;
            if self.settle <= 0.0 {
                self.moving = false;
                self.near.set(self.near_target());
            }
        }
        self.near.advance(dt);
        self.follow_near();
        for a in [&mut self.scrape, &mut self.squeeze, &mut self.lift] {
            a.advance(dt);
        }
        self.trail.advance(dt);
    }

    fn animating(&self) -> bool {
        self.moving || self.near.running() || self.trail.running() || [&self.scrape, &self.squeeze, &self.lift].iter().any(|a| a.running())
    }

    fn set_frame_rate(&mut self, _fps: u32) {}

    fn bounds(&self) -> Rect {
        let (h, s) = (self.hand, self.hand.size);
        match h.switch_area {
            Some(a) => Rect::new(a.x - 3.0, a.y - 3.0, a.w + 6.0, a.h + 6.0),
            None => {
                let (reach, margin) = (h.travel + s / 2.0, s * 0.3);
                Rect::new(s / 2.0 - reach - margin, s / 2.0 - s * 3.2, reach + margin + s * 2.9, s * 4.0)
            }
        }
    }

    fn render(&mut self, frame: &mut Frame, at: (f32, f32)) {
        let (h, s, b) = (self.hand, self.hand.size, self.bounds());
        let item = match h.switch_area {
            Some(a) => {
                fx_set!(self.switch, "body" => (a.w, a.h), "origin" => (3.0f32, 3.0f32), "thumb" => (s / 2.0 - a.x, s / 2.0 - a.y), "radius" => s / 2.0, "lift" => self.lift.value)
            }
            None => {
                let (reach, margin) = (h.travel + s / 2.0, s * 0.3);
                fx_set!(self.slider, "center" => (reach + margin, s * 3.2), "size" => s, "back" => reach,
                    "lag" => ((h.travel - self.trail.value) / 20.0).clamp(-1.0, 1.0), "squeeze" => self.squeeze.eased(out_back),
                    "near" => self.near.value, "scrape" => self.scrape.value)
            }
        };
        item.set_rect(at.0 + b.x, at.1 + b.y, b.w, b.h).set("area", (b.w, b.h));
        frame.draw(&mut [item]);
    }
}

pub fn knob(p: &Palette, hand: &Hand) -> impl KnobEffect + use<> {
    let gold = mix(p.yellow, p.peach, 0.3);
    let slider = fx_with!(ShaderItem::new("sugar/Knob.frag"),
        "fill" => 1.0f32, "cFrost" => p.accent, "cFrostLight" => frosting_light(p), "cFrostShade" => frosting_shade(p),
        "cFilm" => sparkle(p), "cMetal" => metal(p), "cMetalShade" => metal_shade(p), "cMeringue" => cream(p), "cHandle" => mix(p.peach, p.bg, 0.45));
    let switch = fx_with!(ShaderItem::new("sugar/Knob.switch.frag"),
        "cChoux" => choux(p), "cChouxDeep" => choux_deep(p), "cChouxLight" => sponge(p), "cGlaze" => p.accent,
        "cGlazeLight" => frosting_light(p), "cGlazeShade" => frosting_shade(p), "cSheen" => sparkle(p),
        "cChocolate" => chocolate(p), "cGold" => gold, "cGoldShade" => mix(gold, chocolate(p), 0.5));
    let mut knob = SugarKnob {
        hand: *hand,
        pointer_x: hand.pointer.0 - hand.size / 2.0 + hand.travel,
        near: Smoothed::new(0.0, 5.0),
        moving: false,
        settle: 0.0,
        back: false,
        scrape: Animated::new(0.0, 0.14),
        squeeze: Animated::new(f32::from(hand.pressed), 0.2),
        trail: Spring::new(hand.travel, 5.0, 0.7),
        turn: hand.travel,
        lift: Animated::new(lift_of(hand), 0.14),
        slider,
        switch,
    };
    let near = knob.near_target();
    knob.near.snap(near);
    knob
}

// ── Interactions ──

#[derive(Default)]
struct SugarInteract {
    piped: Owed,
}

impl InteractionEffect for ParticlesOnly<SugarInteract> {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        if dx > 0.0 && self.state.piped.trigger(dx as f64, 70.0) {
            self.bits.emit(SPARKLE, Spawn::at(at.0 as f64 - rnd(10.0, 30.0), at.1 as f64 - rnd(2.0, 5.0), 0.35, rnd(7.0, 10.0).round()));
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        self.bits.emit(SPARKLE, Spawn::at(at.0 as f64 + rnd(-3.0, 3.0), at.1 as f64 - rnd(9.0, 12.0), 0.4, 10.0));
    }

    fn pick(&mut self, _area: Rect, at: (f32, f32)) {
        self.bits.emit(SIFT, Spawn::at(at.0 as f64, at.1 as f64 + 4.0, 0.95, 48.0));
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        if !on {
            return;
        }
        let cy = (area.y + area.h * 0.35) as f64;
        for i in 0..2 {
            let f = i as f64;
            self.bits.emit(SPARKLE, Spawn::at(area.x as f64 + area.w as f64 * (0.22 + f * 0.25), cy + f * 2.0, 0.4, 8.0 + f).delay(0.12 + f * 0.1));
        }
    }
}

pub fn interactions(p: &Palette, clock: EffectClock) -> impl InteractionEffect + use<> {
    ParticlesOnly::<SugarInteract>::new(bits(p, clock))
}

// ── Launcher transition ──

const ENTER_TIME: f64 = 1.0;
const EXIT_TIME: f64 = 0.48;
const TAIL_TIME: f64 = 0.25;
const PIPE_START: f64 = 0.055;
const PIPE_END: f64 = PIPE_START + 1.65;
const CHERRY_START: f64 = PIPE_END + 0.18;
const LIFT_TIME: f64 = 0.5;
const CHERRY_GAP: f64 = 0.45;
const CHERRY_DROP: f64 = 0.55;
const MARGIN: f32 = 140.0;
const BITE_AT: [f64; 4] = [0.0, 0.18, 0.36, 0.6];
const CHERRIES: [&str; 8] = ["cherry0", "cherry1", "cherry2", "cherry3", "cherry4", "cherry5", "cherry6", "cherry7"];
const BITES: [&str; 4] = ["bite0", "bite1", "bite2", "bite3"];

struct SugarLauncher {
    radius: f32,
    last_rect: Rect,
    open: f64,
    bitten: usize,
    bites: Vec<[f32; 3]>,
    next_glint: f64,
    cherry_spots: Vec<[f32; 3]>,
    item: ShaderItem,
    bits: Particles,
}

impl SugarLauncher {
    fn cherries_set(&self) -> bool {
        self.open >= CHERRY_START + self.cherry_spots.len().saturating_sub(1) as f64 * CHERRY_GAP + CHERRY_DROP
    }

    fn sync_rect(&mut self, rect: Rect) {
        if rect != self.last_rect {
            self.last_rect = rect;
            self.place_cherries(rect);
        }
    }

    fn place_cherries(&mut self, r: Rect) {
        let (w, h) = (r.w as f64 / 2.0, r.h as f64 / 2.0);
        let rad = (self.radius as f64).min(w).min(h);
        let (a, b, d, (wide, tall)) = (w - rad, h - rad, FRAC_1_SQRT_2, (r.w > 360.0, r.h > 360.0));
        let pts = [
            (wide, 0.0, -h, 0.0, -1.0),
            (true, a + rad * d, -b - rad * d, d, -d),
            (tall, w, 0.0, 1.0, 0.0),
            (true, a + rad * d, b + rad * d, d, d),
            (wide, 0.0, h, 0.0, 1.0),
            (true, -a - rad * d, b + rad * d, -d, d),
            (tall, -w, 0.0, -1.0, 0.0),
            (true, -a - rad * d, -b - rad * d, -d, -d),
        ];
        self.cherry_spots =
            pts.into_iter().filter(|p| p.0).map(|(_, x, y, nx, ny)| [(x + nx * 6.0) as f32, (y + ny * 6.0) as f32, ny.atan2(nx) as f32]).collect();
    }

    fn cherry(&self, i: usize) -> [f32; 4] {
        let Some(s) = self.cherry_spots.get(i) else { return [0.0; 4] };
        let t0 = CHERRY_START + i as f64 * CHERRY_GAP;
        [s[0], s[1], s[2], LauncherStage::span(self.open, t0, t0 + CHERRY_DROP) as f32]
    }

    fn plan_bites(&mut self) {
        let mut sides = [0, 1, 2, 3];
        for i in (1..sides.len()).rev() {
            sides.swap(i, ((random() * (i + 1) as f64) as usize).min(i));
        }
        let side_pt = |side: i32, t: f64, off: f64| match side {
            0 => (t, -off),
            1 => (1.0 + off, t),
            2 => (t, 1.0 + off),
            _ => (-off, t),
        };
        let mut plan: Vec<[f32; 3]> = sides[..3]
            .iter()
            .map(|&s| {
                let (x, y) = side_pt(s, 0.15 + 0.7 * random(), 0.02);
                [x as f32, y as f32, (0.32 + 0.12 * random()) as f32]
            })
            .collect();
        let (x, y) = side_pt(sides[3], 0.3 + 0.4 * random(), 0.05);
        plan.push([x as f32, y as f32, 0.0]);
        self.bites = plan;
    }

    fn bite(&self, i: usize, rect: Rect, leave: f64) -> [f32; 4] {
        let Some(b) = self.bites.get(i) else { return [0.0; 4] };
        let ((rx, ry, rw, rh), (bx, by, bz)) = ((rect.x as f64, rect.y as f64, rect.w as f64, rect.h as f64), (b[0] as f64, b[1] as f64, b[2] as f64));
        let k = LauncherStage::span(leave, BITE_AT[i], BITE_AT[i] + if i == 3 { 0.36 } else { 0.16 });
        let snap = if k <= 0.0 { 0.0 } else { 1.0 + 2.2 * (k - 1.0).powi(3) + 1.2 * (k - 1.0).powi(2) };
        let size = if i == 3 { (bx.max(1.0 - bx) * rw).hypot(by.max(1.0 - by) * rh) + 30.0 } else { rw.min(rh) * bz };
        [(rx + bx * rw) as f32, (ry + by * rh) as f32, (size * snap) as f32, (i as f64 * 1.7 + 0.3) as f32]
    }

    fn crumbs(&mut self, i: usize, rect: Rect, leave: f64) {
        let Some(&raw) = self.bites.get(i) else { return };
        let (b, c) = (self.bite(i, rect, leave), raw.map(|v| v as f64));
        let (rx, ry, rw, rh) = (rect.x as f64, rect.y as f64, rect.w as f64, rect.h as f64);
        for _ in 0..if i == 3 { 10 } else { 6 } {
            let (a, reach) = (random() * 2.0 * PI, rw.min(rh) * if i == 3 { rnd(0.2, 0.6) } else { c[2] * rnd(0.6, 1.0) });
            let p = Spawn::at(rx + c[0] * rw + a.cos() * reach, ry + c[1] * rh + a.sin() * reach, rnd(0.5, 0.75), rnd(14.0, 26.0).round())
                .vel(a.cos() * rnd(60.0, 220.0), a.sin() * rnd(60.0, 160.0) - 120.0)
                .gravity(900.0)
                .spin(rnd(0.0, 360.0), rnd(-300.0, 300.0))
                .delay(if i == 3 { 0.1 } else { 0.04 });
            self.bits.emit(CRUMB, p);
        }
        if i < 3 {
            self.bits.emit(PUFF, Spawn::at(b[0] as f64, b[1] as f64, 0.45, 44.0).vel(0.0, -20.0).drag(2.0).delay(0.04));
        }
    }
}

impl LauncherBody for SugarLauncher {
    fn set_frame_rate(&mut self, fps: u32) {
        self.bits.set_frame_rate(fps);
    }

    fn on_active(&mut self, active: bool, stage: &LauncherStage, _rect: Rect) {
        if !active && stage.leave == 0.0 {
            self.plan_bites();
        }
    }

    fn advance(&mut self, real_dt: f64, stage: &mut LauncherStage, rect: Rect) {
        self.sync_rect(rect);
        stage.lingering = self.bits.live() > 0;
        if let Some(dt) = stage.advance(real_dt) {
            let (active, leave) = (stage.active, stage.leave);
            if active && leave == 0.0 && !self.cherries_set() {
                self.open += dt;
            }
            if !active && leave > 0.0 {
                while self.bitten < BITE_AT.len() && leave >= BITE_AT[self.bitten] {
                    self.crumbs(self.bitten, rect, leave);
                    self.bitten += 1;
                }
            } else {
                while self.bitten > 0 && leave <= BITE_AT[self.bitten - 1] {
                    self.bitten -= 1;
                }
            }
            if active && leave == 0.0 && self.cherries_set() {
                self.next_glint -= dt;
                if self.next_glint <= 0.0 && !self.cherry_spots.is_empty() {
                    self.next_glint = rnd(2.2, 4.5);
                    let s = self.cherry_spots[((random() * self.cherry_spots.len() as f64) as usize).min(self.cherry_spots.len() - 1)];
                    self.bits.emit(
                        SPARKLE,
                        Spawn::at(
                            rect.x as f64 + rect.w as f64 / 2.0 + s[0] as f64 - 1.8,
                            rect.y as f64 + rect.h as f64 / 2.0 + s[1] as f64 - 3.1,
                            0.45,
                            rnd(8.0, 11.0).round(),
                        ),
                    );
                }
            }
        }
        self.bits.advance(real_dt);
    }

    fn render(&mut self, frame: &mut Frame, stage: &LauncherStage, panel: Option<&Texture>, rect: Rect, radius: f32) {
        self.sync_rect(rect);
        let (span, open, leave) = (LauncherStage::span, self.open, stage.leave);
        let (x, y, w, h) = (rect.x - MARGIN, rect.y - MARGIN, rect.w + 2.0 * MARGIN, rect.h + 2.0 * MARGIN);
        let cherries: [[f32; 4]; 8] = std::array::from_fn(|i| self.cherry(i));
        let bites: [[f32; 4]; 4] = std::array::from_fn(|i| self.bite(i, rect, leave));
        self.item.visible = leave < 1.0 || stage.active;
        fx_set!(self.item.set_source(panel).set_rect(x, y, w, h),
            "origin" => (x, y), "resolution" => (w, h), "rect" => rect, "radius" => radius, "capture" => stage.capturing(),
            "pipe" => span(open, PIPE_START, PIPE_END) as f32, "arrive" => span(open, 0.0, PIPE_START + 0.15) as f32,
            "lift" => span(open, PIPE_END, PIPE_END + LIFT_TIME) as f32);
        for (name, c) in CHERRIES.iter().zip(cherries) {
            self.item.set(name, c);
        }
        for (name, b) in BITES.iter().zip(bites) {
            self.item.set(name, b);
        }
        frame.draw(&mut [&mut self.item]);
        self.bits.render(frame);
    }
}

pub fn launcher_transition(p: &Palette, rect: Rect, radius: f32, clock: EffectClock) -> impl LauncherEffect + use<> {
    let mut body = SugarLauncher {
        radius,
        last_rect: rect,
        open: 0.0,
        bitten: 0,
        bites: Vec::new(),
        next_glint: 0.6,
        cherry_spots: Vec::new(),
        item: fx_with!(ShaderItem::new("sugar/LauncherTransition.frag"),
            "cFrost" => p.accent, "cFrostLight" => frosting_light(p), "cFrostShade" => frosting_shade(p), "cFilm" => sparkle(p),
            "cMetal" => metal(p), "cMetalShade" => metal_shade(p), "cSponge" => sponge(p), "cCream" => cream(p),
            "cBerry" => berry(p), "cBerryDeep" => berry_deep(p), "cBerryLight" => berry_light(p), "cStem" => mix(p.success, mix(p.peach, p.bg, 0.45), 0.55)),
        bits: bits(p, clock),
    };
    body.place_cherries(rect);
    let mut stage = LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock);
    stage.enter = 1.0;
    Launcher::new(stage, rect, radius, body)
}

// ── Wallpaper transition ──

const POUR_TIME: f64 = 1.7;

struct SugarWallpaper {
    outgoing: Texture,
    item: ShaderItem,
}

impl WallpaperBody for SugarWallpaper {
    fn render(&mut self, frame: &mut Frame, stage: &WallpaperStage) {
        let progress = (stage.clock.clock / POUR_TIME).min(1.0);
        if progress >= 1.0 {
            return;
        }
        let (w, h) = frame.size;
        fx_set!(self.item.set_texture("source", &self.outgoing, true).set_rect(0.0, 0.0, w, h), "resolution" => (w, h), "progress" => progress as f32);
        frame.draw(&mut [&mut self.item]);
    }
}

pub fn wallpaper_transition(p: &Palette, _width: f32, _height: f32, outgoing: Texture, _incoming: &Rc<Texture>, clock: EffectClock) -> impl Effect + use<> {
    let item = fx_with!(ShaderItem::new("sugar/WallpaperTransition.frag"),
        "seed" => random() as f32, "cInk" => p.crust, "cFrost" => p.accent, "cFrostLight" => frosting_light(p), "cFrostShade" => frosting_shade(p), "cFilm" => sparkle(p));
    Wallpaper::new(POUR_TIME, clock, SugarWallpaper { outgoing, item })
}
