//! Cosmos theme effects: orrery clock face, ringed planet knob, stardust/constellation
//! interactions, solar-system launcher transition, and supernova wallpaper wipe.
use std::{f32::consts::PI, f64::consts::TAU, rc::Rc};

use crate::themes::fx::{
    Look, Rect, Shader,
    clock::EffectClock,
    gpu::{Sampler, Texture},
    knob::{Hand, KnobEffect, SimpleKnob, Thumb, centered},
    particles::{Particle, Particles, Spawn},
    random, rnd,
    shader::{lighter, mix, shaders},
    stage::{Hands, LauncherBody, LauncherStage, Owed, ParticlesOnly, WallpaperBody, WallpaperStage, switch_thumb},
    target::{Frame, InteractionEffect},
};

shaders! {
    // `hot` is the white-hot of a star, a portal's rim and a comet's head.
    colors(theme) {
        hot = lighter(mix(theme.text, theme.yellow, 0.15), 1.2);
    }

    Clock: Hands = "Clock.frag" {}
    Knob: Thumb = "Knob.frag" {}
    /// Motes, glints and constellations.
    Bit[many]: Particle = "Interactions.frag" {
        /// How far a constellation may rise.
        room: f32,
        /// The control it keeps off, from its middle.
        keep_off: Rect,
    }
    /// The planets about the panel, with its glow, outside the opening portal.
    Orrery = "Orrery.frag" {
        /// How far the portal has opened over the panel.
        circle: f32,
        open: f32,
        sun: (f32, f32),
        /// The orbits' middle, and the length their sizes are in.
        center: (f32, f32),
        scale: f32,
        /// Where the planets are along their orbits, and the moon about the third.
        angles: [f32; 4],
        outer_angle: f32,
        moon_angle: f32,
    }
    Comet = "Comet.frag" {
        /// Eight points along the tail, from the head.
        tail: [[f32; 4]; 4],
        /// The way the sun's wind blows.
        away: (f32, f32),
        size: f32,
        k: f32,
    }
    /// The panel or wallpaper through a round opening with a burning rim: what is inside it,
    /// or outside.
    Portal = "Portal.frag" { source: Sampler, circle: f32, lens: f32, ring: f32, outside: bool }
    /// A star's flash.
    Glint = "Glint.frag" { k: f32, spin: f32 }
}

pub fn knob(hand: &Hand) -> impl KnobEffect + use<> {
    let bounds = |h: &Hand| {
        if let Some(switch) = h.switch_area {
            return switch.grown(h.size * 0.5);
        }
        let (b, r) = (centered(h.size, 2.4), h.travel + 8.0);
        Rect::new(b.x.min(-r), b.y, b.x + b.w - b.x.min(-r), b.h)
    };
    SimpleKnob::new::<Knob>(hand, bounds).animated().dims_over(0.2)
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

const MOTE: f64 = 0.0;
const GLINT: f64 = 1.0;
const CONSTELLATION: f64 = 2.0;

const FREE: Bit = Bit { room: 10000.0, keep_off: Rect::new(0.0, 0.0, 0.0, 0.0) };

impl ParticlesOnly<Bit, CosmosInteractions> {
    fn mote(&mut self, x: f64, y: f64, vx: f64, vy: f64) {
        self.bits.emit(MOTE, Spawn::at(x, y, rnd(0.5, 0.9), rnd(4.0, 7.0).round()).vel(vx, vy).drag(2.0).z(1.0));
    }

    fn glint(&mut self, x: f64, y: f64, size: f64) {
        self.bits.emit(GLINT, Spawn::at(x, y, 0.4, size).z(2.0));
    }

    fn constellation(&mut self, x: f64, y: f64, size: f64, life: f64, room: f64, area: Option<Rect>) {
        let keep_off = area.map_or(FREE.keep_off, |a| Rect::new(a.x - x as f32, a.y - y as f32, a.w, a.h));
        self.bits.emit_as(CONSTELLATION, Spawn::at(x, y, life, size).z(1.0), Bit { room: room as f32, keep_off });
    }
}

impl InteractionEffect for ParticlesOnly<Bit, CosmosInteractions> {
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

pub fn interactions(look: Look, clock: EffectClock) -> impl InteractionEffect {
    ParticlesOnly::<Bit, CosmosInteractions>::new(look, Particles::new(FREE, clock))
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
/// How far out the panel's glow shows.
const CORONA: f32 = 120.0;
const COMET_CYCLE: f32 = 40.0;
const COMET_PACE: f32 = 4.0;
const COMET_LEAD: f32 = COMET_CYCLE / 2.0 - 1.3 * COMET_PACE;

struct CosmosLauncher {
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
    comet_tail: [[f32; 4]; 4],
    comet_reach: f32,
}

impl CosmosLauncher {
    fn lift(&self) -> f32 {
        (self.half_height + 12.0 + self.half_width * TILT.sin().abs() - RATIO * self.half_width * (INNER_ORBIT * INNER_ORBIT - 1.0).sqrt()).max(0.0)
    }
    fn spread(&self) -> f32 {
        1.0 - (1.0 - ((self.open - 0.12) / 0.88).max(0.0)).powi(3)
    }
    fn scale(&self) -> f32 {
        self.half_width * (0.12 + 0.88 * self.spread())
    }
    fn center(&self) -> (f32, f32) {
        (self.cx, self.cy + self.lift() * self.spread())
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
            self.comet_show = 0.0;
            return;
        }
        let v = self.comet_in_plane(time);
        let head = self.on_screen(v);
        let r = v.0.hypot(v.1).max(1e-3);
        (self.comet, self.comet_depth) = (head, v.1 / r);
        let length = 70.0 + 90.0 * (1.5 * self.scale() / r).min(1.0);
        let mut reach = 0.0f32;
        for i in 1..=8 {
            let f = i as f32 / 8.0;
            let was = self.on_screen(self.comet_in_plane(time - 0.9 * f));
            let (ax, ay) = (was.0 - self.cx, was.1 - self.cy);
            let al = ax.hypot(ay).max(1e-3);
            let (x, y) = (0.4 * (was.0 - head.0) + length * f * ax / al, 0.4 * (was.1 - head.1) + length * f * ay / al);
            let point = &mut self.comet_tail[(i - 1) / 2][(i - 1) % 2 * 2..];
            (point[0], point[1]) = (x, y);
            reach = reach.max(x.hypot(y));
        }
        self.comet_reach = reach;
        let m = (((time + COMET_LEAD) % COMET_CYCLE) - COMET_CYCLE / 2.0).abs() / COMET_PACE;
        self.comet_show = (self.open * 2.0).min(1.0) * (time / 2.5).min(1.0) * (4.2 - m).clamp(0.0, 1.0);
    }

    fn glint_k(&self, active: bool) -> f32 {
        if active {
            if self.flaring { self.flare } else { (1.0 - self.open * 2.5).max(0.0) }
        } else if self.open > 0.0 {
            ((0.35 - self.open) / 0.35).max(0.0)
        } else {
            (if self.flaring { self.flare } else { 1.0 }) * (1.0 - self.tail / TAIL_TIME)
        }
    }
}

impl LauncherBody for CosmosLauncher {
    fn time(&self, clock: &EffectClock) -> f64 {
        clock.clock
    }
    fn on_active(&mut self, active: bool, _stage: &LauncherStage, _rect: Rect) {
        if active {
            self.flare = if self.open == 0.0 { (if self.flaring { self.flare } else { 1.0 }) * (1.0 - self.tail / TAIL_TIME) } else { 0.0 };
            (self.flaring, self.tail) = (self.open == 0.0, 0.0);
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
            let ((mx, my), k) = (rect.center(), if self.half_width == 0.0 { 1.0 } else { 1.0 - (-dt * 10.0).exp() });
            self.cx += (mx - self.cx) * k;
            self.cy += (my - self.cy) * k;
            self.half_width += (rect.w / 2.0 - self.half_width) * k;
            self.half_height += (rect.h / 2.0 - self.half_height) * k;
        }
        let w = 2.0 * PI * dt * (0.12 + 0.88 * self.spread()).powf(-1.5).min(10.0);
        for (a, p) in self.angles.iter_mut().zip(PERIODS) {
            *a += w / p;
        }
        self.moon_angle += 2.0 * PI * dt / 3.2;
        self.move_comet(stage.clock.clock as f32);
        if stage.active {
            if self.flaring {
                self.flare = (self.flare + dt / FLARE_TIME).min(1.0);
                self.flaring = self.flare < 1.0;
            } else {
                self.open = (self.open + dt / OPEN_TIME).min(1.0);
            }
        } else if self.open > 0.0 {
            self.open = (self.open - dt / CLOSE_TIME).max(0.0);
        } else {
            self.tail = (self.tail + dt).min(TAIL_TIME);
            if self.tail >= TAIL_TIME {
                stage.exit_done = true;
            }
        }
        (stage.enter, stage.leave) = (self.open as f64, f64::from(!stage.active));
    }

    fn render(&mut self, frame: &Frame, stage: &LauncherStage, panel: Option<&Texture>, rect: Rect) {
        // Open the portal ahead of the orbit expansion so the input is readable early.
        let aperture = 1.0 - (1.0 - self.open).powi(6);
        let circle = aperture * (rect.w.hypot(rect.h) / 2.0 + 6.0);
        let (sun, placed) = ((self.cx, self.cy), self.half_width > 0.0);

        if placed && self.open > 0.0 {
            let (reach, lift) = (OUTER_ORBIT * self.half_width + 70.0, self.lift());
            let depth = RATIO * reach;
            let (above, below) = ((self.half_height + CORONA).max(depth - lift), (self.half_height + CORONA).max(lift + depth));
            let [a, b, c, d, outer_angle] = self.angles;
            let orrery = Orrery {
                circle,
                open: self.open,
                sun,
                center: self.center(),
                scale: self.scale(),
                angles: [a, b, c, d],
                outer_angle,
                moon_angle: self.moon_angle,
            };
            frame.draw(orrery.at(Rect::new(self.cx - reach, self.cy - above, 2.0 * reach, above + below)));
        }
        if placed && self.comet_show > 0.0 {
            let (dx, dy) = (self.comet.0 - self.cx, self.comet.1 - self.cy);
            let l = dx.hypot(dy).max(1e-3);
            let comet = Comet { tail: self.comet_tail, away: (dx / l, dy / l), size: 1.7 * (1.0 + 0.3 * self.comet_depth), k: self.comet_show };
            frame.draw(comet.at(Rect::about(self.comet, 2.0 * (self.comet_reach * 1.3 + 16.0))));
        }
        if let Some(panel) = panel.filter(|_| stage.capturing()) {
            let ring = if self.open > 0.0 && self.open < 1.0 { 1.0 } else { 0.0 };
            frame.draw(Portal { source: panel.smooth(), circle, lens: 14.0 * (1.0 - aperture), ring, outside: false }.at(rect.grown(28.0)));
        }
        let k = self.glint_k(stage.active);
        if k > 0.001 {
            frame.draw(Glint { k, spin: 0.2 + self.open * 0.8 }.at(Rect::about(rect.center(), 200.0)));
        }
    }
}

pub fn launcher_transition(_: Rect, _: f32, clock: EffectClock) -> (LauncherStage, impl LauncherBody) {
    let stage = LauncherStage::new(OPEN_TIME as f64, CLOSE_TIME as f64, TAIL_TIME as f64, clock);
    let body = CosmosLauncher {
        open: 0.0,
        flare: 0.0,
        flaring: true,
        tail: 0.0,
        angles: [0.3, 2.5, 4.4, 1.4, 3.3],
        moon_angle: 0.0,
        cx: 0.0,
        cy: 0.0,
        half_width: 0.0,
        half_height: 0.0,
        comet: (0.0, 0.0),
        comet_depth: 0.0,
        comet_show: 0.0,
        comet_tail: [[0.0; 4]; 4],
        comet_reach: 0.0,
    };
    (stage, body)
}

// ── Wallpaper transition ──

const WALL_FLARE_TIME: f64 = 0.3;
const WALL_SWEEP_TIME: f64 = 1.3;
const GLINT_SIZE: f32 = 520.0;

struct CosmosWallpaper {
    outgoing: Texture,
}

impl WallpaperBody for CosmosWallpaper {
    fn render(&mut self, frame: &Frame, stage: &WallpaperStage) {
        let ((w, h), clock) = (frame.size, stage.clock.clock);
        let (flare, sweep) = ((clock / WALL_FLARE_TIME).min(1.0), ((clock - WALL_FLARE_TIME) / WALL_SWEEP_TIME).clamp(0.0, 1.0));
        let (reach, eased) = ((w as f64).hypot(h as f64) / 2.0 + 40.0, 1.0 - (1.0 - sweep).powf(2.2));
        if sweep < 1.0 {
            let ring = if sweep > 0.0 { 1.0 - sweep.powi(4) } else { 0.0 };
            let (circle, lens) = ((eased * reach) as f32, (40.0 * (1.0 - sweep * 0.6)) as f32);
            frame.draw(Portal { source: self.outgoing.smooth(), circle, lens, ring: ring as f32, outside: true }.at(frame.whole()));
        }
        let k = if sweep == 0.0 { flare } else { (1.0 - sweep * 1.6).max(0.0) };
        if k > 0.001 {
            frame.draw(Glint { k: k as f32, spin: (0.2 + eased * 0.6) as f32 }.at(Rect::about((w / 2.0, h / 2.0), GLINT_SIZE)));
        }
    }
}

pub fn wallpaper_transition(_: (f32, f32), outgoing: Texture, _: &Rc<Texture>, clock: EffectClock) -> (WallpaperStage, impl WallpaperBody + use<>) {
    (WallpaperStage::new(WALL_FLARE_TIME + WALL_SWEEP_TIME, clock), CosmosWallpaper { outgoing })
}
