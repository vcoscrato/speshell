//! sugar/LauncherTransition.qml on common/LauncherStage.qml: the launcher opens at once,
//! and while you use it a piping bag comes in at its top-left corner and slowly pipes a
//! shell border of frosting round it, just outside its edge; done, it lifts away, and
//! glacé cherries are set on the border one by one, at its corners and the middles of its
//! long sides, now and then catching the light. Closing, it is eaten: bites chomp in from
//! its edges, showing the sponge inside and throwing crumbs, until a last big bite takes
//! the rest.
use std::f64::consts::{FRAC_1_SQRT_2, PI};

use super::bits::{self, CRUMB, PUFF, SPARKLE};
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::js_round;
use crate::themes::fx::palette::{Color, Palette};
use crate::themes::fx::particles::{Particles, Spawn};
use crate::themes::fx::stage::{LauncherStage, PanelCapture};
use crate::themes::fx::target::{Effect, Frame, LauncherEffect};

// The stage's timing (s): LauncherStage's default entrance, which nothing here follows.
const ENTER_TIME: f64 = 1.0;
const EXIT_TIME: f64 = 0.48;
// At least, and until the last crumbs fall.
const TAIL_TIME: f64 = 0.25;
// The choreography (s).
const PIPE_START: f64 = 0.15;
const PIPE_TIME: f64 = 3.2;
const LIFT_TIME: f64 = 0.5;
// Between one cherry and the next, and one cherry's way down onto the border.
const CHERRY_GAP: f64 = 0.45;
const CHERRY_DROP: f64 = 0.55;
const MARGIN: f32 = 140.0;
// When each bite starts, as leave; the last is the big one.
const BITE_AT: [f64; 4] = [0.0, 0.18, 0.36, 0.6];
const CHERRIES: [&str; 8] = ["cherry0", "cherry1", "cherry2", "cherry3", "cherry4", "cherry5", "cherry6", "cherry7"];
const BITES: [&str; 4] = ["bite0", "bite1", "bite2", "bite3"];

pub struct LauncherTransition {
    pub panel_rect: Rect,
    pub panel_radius: f32,
    stage: LauncherStage,
    // Seconds open, which paces the decorating.
    open: f64,
    // Bites taken, so each throws its crumbs once; one undone by a reopen counts again.
    bitten: usize,
    // Where the bites land, planned at random as it closes: (x, y) on the panel from its
    // top-left as a fraction of its size, z the bite's size as a fraction of its shorter
    // side. Floats, as the QML keeps them in Qt.vector3d.
    bites: Vec<[f32; 3]>,
    next_glint: f64,
    // Where the cherries sit (px, from the panel's center), z the angle facing out there.
    cherry_spots: Vec<[f32; 3]>,
    colors: Vec<(&'static str, Color)>,
    panel: PanelCapture,
    // The panel as it is eaten, the border, the cherries, and the bag.
    item: ShaderItem,
    bits: Particles,
}

impl LauncherTransition {
    /// Created when the launcher opens; call `set_active(true)` to play the entrance.
    /// `clock` carries the user's launcherTransitionSpeed and the power mode's frame rate.
    pub fn new(t: &Palette, panel_rect: Rect, panel_radius: f32, clock: EffectClock) -> LauncherTransition {
        let colors = vec![
            ("cFrost", super::frosting(t)),
            ("cFrostLight", super::frosting_light(t)),
            ("cFrostShade", super::frosting_shade(t)),
            ("cFilm", super::sparkle(t)),
            ("cMetal", super::metal(t)),
            ("cMetalShade", super::metal_shade(t)),
            ("cSponge", super::sponge(t)),
            ("cCream", super::cream(t)),
            ("cBerry", super::berry(t)),
            ("cBerryDeep", super::berry_deep(t)),
            ("cBerryLight", super::berry_light(t)),
            ("cStem", super::stem(t)),
        ];
        let mut transition = LauncherTransition {
            panel_rect,
            panel_radius,
            stage: LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock),
            open: 0.0,
            bitten: 0,
            bites: Vec::new(),
            next_glint: 0.6,
            cherry_spots: Vec::new(),
            colors,
            panel: PanelCapture::default(),
            item: ShaderItem::new("sugar/LauncherTransition.frag"),
            bits: bits::bits(t, clock),
        };
        transition.place_cherries();
        transition
    }

    fn pipe_end() -> f64 {
        PIPE_START + PIPE_TIME
    }

    fn cherry_start() -> f64 {
        Self::pipe_end() + 0.35
    }

    fn cherries_set(&self) -> bool {
        self.open >= Self::cherry_start() + (self.cherry_spots.len() as f64 - 1.0) * CHERRY_GAP + CHERRY_DROP
    }

    // cherrySpots: on the border's shells, clockwise from the top edge as the bag went.
    fn place_cherries(&mut self) {
        let r = self.panel_rect;
        let (w, h) = (r.w as f64 / 2.0, r.h as f64 / 2.0);
        let rad = (self.panel_radius as f64).min(w).min(h);
        let (a, b, d, off) = (w - rad, h - rad, FRAC_1_SQRT_2, 6.0);
        let mut spots = Vec::new();
        let mut at = |x: f64, y: f64, nx: f64, ny: f64| spots.push([(x + nx * off) as f32, (y + ny * off) as f32, ny.atan2(nx) as f32]);
        let (wide, tall) = (r.w > 360.0, r.h > 360.0);
        if wide {
            at(0.0, -h, 0.0, -1.0);
        }
        at(a + rad * d, -b - rad * d, d, -d);
        if tall {
            at(w, 0.0, 1.0, 0.0);
        }
        at(a + rad * d, b + rad * d, d, d);
        if wide {
            at(0.0, h, 0.0, 1.0);
        }
        at(-a - rad * d, b + rad * d, -d, d);
        if tall {
            at(-w, 0.0, -1.0, 0.0);
        }
        at(-a - rad * d, -b - rad * d, -d, -d);
        self.cherry_spots = spots;
    }

    // Cherry i: where it sits, the angle facing out there, and its way down (0..1).
    fn cherry(&self, i: usize) -> [f32; 4] {
        let Some(s) = self.cherry_spots.get(i) else { return [0.0; 4] };
        let t0 = Self::cherry_start() + i as f64 * CHERRY_GAP;
        [s[0], s[1], s[2], LauncherStage::span(self.open, t0, t0 + CHERRY_DROP) as f32]
    }

    // Where the bites land: three on different sides, and the last on the fourth.
    fn plan_bites(&mut self) {
        let random = crate::themes::fx::random;
        let mut plan = Vec::new();
        let mut sides = [0, 1, 2, 3];
        v4_sort(&mut sides, &mut |_, _| random() - 0.5 < 0.0);
        for &side in &sides[..3] {
            let t = 0.15 + 0.7 * random();
            let x = match side {
                0 | 2 => t,
                1 => 1.02,
                _ => -0.02,
            };
            let y = match side {
                0 => -0.02,
                2 => 1.02,
                _ => t,
            };
            plan.push([x as f32, y as f32, (0.32 + 0.12 * random()) as f32]);
        }
        // The last, from the side not yet bitten, takes the rest.
        let (t3, s3) = (0.3 + 0.4 * random(), sides[3]);
        let x = if s3 == 0 || s3 == 2 {
            t3
        } else if s3 == 1 {
            1.05
        } else {
            -0.05
        };
        let y = if s3 == 1 || s3 == 3 {
            t3
        } else if s3 == 0 {
            -0.05
        } else {
            1.05
        };
        plan.push([x as f32, y as f32, 0.0]);
        self.bites = plan;
    }

    // Bite i: its center (px), its radius as the jaws close (px), and its seed.
    fn bite(&self, i: usize) -> [f32; 4] {
        let r = self.panel_rect;
        let (rx, ry, rw, rh) = (r.x as f64, r.y as f64, r.w as f64, r.h as f64);
        let Some(b) = self.bites.get(i) else { return [0.0; 4] };
        let (bx, by, bz) = (b[0] as f64, b[1] as f64, b[2] as f64);
        let k = LauncherStage::span(self.stage.leave, BITE_AT[i], BITE_AT[i] + if i == 3 { 0.36 } else { 0.16 });
        // The jaws snap shut a little past the bite, then settle on it.
        let snap = if k <= 0.0 { 0.0 } else { 1.0 + 2.2 * (k - 1.0).powf(3.0) + 1.2 * (k - 1.0).powf(2.0) };
        // The last reaches the corner furthest from it.
        let size = if i == 3 { (bx.max(1.0 - bx) * rw).hypot(by.max(1.0 - by) * rh) + 30.0 } else { rw.min(rh) * bz };
        [(rx + bx * rw) as f32, (ry + by * rh) as f32, (size * snap) as f32, (i as f64 * 1.7 + 0.3) as f32]
    }

    // A glint on a cherry's highlight, on its side toward the light.
    fn glint(&mut self) {
        let r = self.panel_rect;
        let s = self.cherry_spots[(crate::themes::fx::random() * self.cherry_spots.len() as f64).floor() as usize];
        let p = Spawn {
            x: r.x as f64 + r.w as f64 / 2.0 + s[0] as f64 - 1.8,
            y: r.y as f64 + r.h as f64 / 2.0 + s[1] as f64 - 3.1,
            life: 0.45,
            size: js_round(Particles::rnd(8.0, 11.0)),
            ..Spawn::default()
        };
        self.bits.emit(SPARKLE, p);
    }

    // Crumbs thrown from bite i as it closes.
    fn crumbs(&mut self, i: usize) {
        let b = self.bite(i);
        let c = self.bites[i].map(|v| v as f64);
        let r = self.panel_rect;
        let (rx, ry, rw, rh) = (r.x as f64, r.y as f64, r.w as f64, r.h as f64);
        let rnd = Particles::rnd;
        for _ in 0..if i == 3 { 10 } else { 6 } {
            // From round the bite's edge, flung outward and falling.
            let a = crate::themes::fx::random() * 2.0 * PI;
            let reach = rw.min(rh) * if i == 3 { rnd(0.2, 0.6) } else { c[2] * rnd(0.6, 1.0) };
            let x = rx + c[0] * rw + a.cos() * reach;
            let y = ry + c[1] * rh + a.sin() * reach;
            let vx = a.cos() * rnd(60.0, 220.0);
            let vy = a.sin() * rnd(60.0, 160.0) - 120.0;
            let angle = rnd(0.0, 360.0);
            let spin = rnd(-300.0, 300.0);
            let life = rnd(0.5, 0.75);
            let size = js_round(rnd(14.0, 26.0));
            let delay = if i == 3 { 0.1 } else { 0.04 };
            self.bits.emit(CRUMB, Spawn { x, y, vx, vy, gravity: Some(900.0), angle, spin, life, size, delay, ..Spawn::default() });
        }
        if i < 3 {
            let p = Spawn { x: b[0] as f64, y: b[1] as f64, vy: -20.0, drag: 2.0, life: 0.45, size: 44.0, delay: 0.04, ..Spawn::default() };
            self.bits.emit(PUFF, p);
        }
    }
}

/// Array.prototype.sort as Qt's V4 runs it (sortHelper in qv4arraydata_p.h, the old
/// qSortHelper), so a random comparator draws the same numbers, in the same order.
fn v4_sort<T: Copy>(v: &mut [T], less: &mut impl FnMut(T, T) -> bool) {
    let (mut start, mut end) = (0, v.len());
    loop {
        let span = end - start;
        if span < 2 {
            return;
        }
        end -= 1;
        let (mut low, mut high) = (start, end - 1);
        let pivot = start + span / 2;
        if less(v[end], v[start]) {
            v.swap(end, start);
        }
        if span == 2 {
            return;
        }
        if less(v[pivot], v[start]) {
            v.swap(pivot, start);
        }
        if less(v[end], v[pivot]) {
            v.swap(end, pivot);
        }
        if span == 3 {
            return;
        }
        v.swap(pivot, end);
        while low < high {
            while low < high && less(v[low], v[end]) {
                low += 1;
            }
            while high > low && less(v[end], v[high]) {
                high -= 1;
            }
            if low < high {
                v.swap(low, high);
                low += 1;
                high -= 1;
            } else {
                break;
            }
        }
        if less(v[low], v[end]) {
            low += 1;
        }
        v.swap(end, low);
        v4_sort(&mut v[start..low], less);
        start = low + 1;
        end += 1;
    }
}

impl LauncherEffect for LauncherTransition {
    fn set_panel_image(&mut self, pixels: &[u8], width: u32, height: u32) {
        self.panel.set(pixels, width, height);
    }

    fn set_panel_rect(&mut self, rect: Rect) {
        if rect != self.panel_rect {
            self.panel_rect = rect;
            self.place_cherries();
        }
    }

    fn set_active(&mut self, active: bool) {
        // Where the bites land is planned as it closes.
        if active != self.stage.active && !active && self.stage.leave == 0.0 {
            self.plan_bites();
        }
        self.stage.set_active(active);
    }

    // The panel is captured only while it is eaten: the launcher opens at once.
    fn capturing(&self) -> bool {
        self.stage.leave > 0.0
    }

    fn closing_finished(&self) -> bool {
        self.stage.exit_done
    }
}

impl Effect for LauncherTransition {
    fn set_frame_rate(&mut self, fps: u32) {
        self.stage.clock.frame_rate = fps;
        self.bits.set_frame_rate(fps);
    }

    fn advance(&mut self, real_dt: f64) {
        // The end waits while the last crumbs fall.
        self.stage.lingering = self.bits.live() > 0;
        // advanced(dt): the stage has stepped enter and leave.
        if let Some(dt) = self.stage.advance(real_dt) {
            let (active, leave) = (self.stage.active, self.stage.leave);
            // `open` stops once the cherries are set, since nothing it paces moves after that.
            if active && leave == 0.0 && !self.cherries_set() {
                self.open += dt;
            }
            if !active && leave > 0.0 {
                while self.bitten < BITE_AT.len() && leave >= BITE_AT[self.bitten] {
                    self.crumbs(self.bitten);
                    self.bitten += 1;
                }
            } else {
                while self.bitten > 0 && leave <= BITE_AT[self.bitten - 1] {
                    self.bitten -= 1;
                }
            }
            // Once the cherries are set, now and then one catches the light.
            if active && leave == 0.0 && self.cherries_set() {
                self.next_glint -= dt;
                if self.next_glint <= 0.0 {
                    self.next_glint = Particles::rnd(2.2, 4.5);
                    self.glint();
                }
            }
        }
        // The particles' own clock ticks after the stage's.
        self.bits.advance(real_dt);
    }

    fn render(&mut self, frame: &mut Frame) {
        let span = LauncherStage::span;
        let (open, leave) = (self.open, self.stage.leave);
        let pr = self.panel_rect;
        let (x, y) = (pr.x - MARGIN, pr.y - MARGIN);
        let (w, h) = (pr.w + 2.0 * MARGIN, pr.h + 2.0 * MARGIN);
        let capturing = self.capturing();
        let cherries: [[f32; 4]; 8] = std::array::from_fn(|i| self.cherry(i));
        let bites: [[f32; 4]; 4] = std::array::from_fn(|i| self.bite(i));
        let source = self.panel.texture(frame.gpu);
        let it = &mut self.item;
        it.visible = leave < 1.0 || self.stage.active;
        if let Some(tex) = source {
            it.set_texture("source", tex, true);
        }
        it.set_rect(x, y, w, h)
            .set("origin", (x, y))
            .set("resolution", (w, h))
            .set("rect", pr)
            .set("radius", self.panel_radius)
            .set("capture", if capturing { 1.0 } else { 0.0 })
            .set("pipe", span(open, PIPE_START, Self::pipe_end()) as f32)
            // The bag coming in, and lifting away when done.
            .set("arrive", span(open, 0.0, PIPE_START + 0.15) as f32)
            .set("lift", span(open, Self::pipe_end(), Self::pipe_end() + LIFT_TIME) as f32);
        for (name, c) in CHERRIES.iter().zip(cherries) {
            it.set(name, c);
        }
        for (name, b) in BITES.iter().zip(bites) {
            it.set(name, b);
        }
        for (name, c) in &self.colors {
            it.set(name, *c);
        }
        frame.draw(&mut [&mut self.item]);
        self.bits.render(frame);
    }

    fn animating(&self) -> bool {
        !self.stage.exit_done
    }

    fn finished(&self) -> bool {
        self.stage.exit_done
    }
}
