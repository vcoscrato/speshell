//! Overnight theme effects: a girl's watch, icing & birthday candle knob, wishing dust interactions,
//! glittering launcher under a dollhouse, and magazine page wallpaper turn.
use std::rc::Rc;

use crate::themes::fx::{
    Look, Rect, Shader,
    clock::EffectClock,
    gpu::{Sampler, Texture},
    knob::{Hand, KnobEffect, SimpleKnob, Thumb},
    particles::{Particle, Particles, Spawn},
    random, rnd,
    shader::{lighter, mix, shaders},
    stage::{Hands, LauncherBody, LauncherStage, Owed, ParticlesOnly, WallpaperBody, WallpaperStage, switch_thumb},
    target::{Frame, InteractionEffect},
};

shaders! {
    // Plastic, print and icing.
    colors(theme) {
        gloss = lighter(theme.text, 1.04);
        shade = mix(theme.accent, theme.crust, 0.42);
        dial = mix(theme.text, theme.yellow, 0.12);
        violet = mix(theme.blue, theme.accent, 0.38);
    }

    Clock: Hands = "Clock.frag" {}
    Knob: Thumb = "Knob.frag" {}
    /// Wishing dust, glints, hearts, stars and sweets.
    Bit[many]: Particle = "Bits.frag" {}
    /// The panel where its sequins lie flat.
    Settled = "Sequins.glsl" "Settled.frag" { source: Sampler, cell: f32, enter: f32, leave: f32, seed: f32 }
    /// The sequins on the move, a strip for each.
    Sequin = "Sequins.glsl" "Sequin.frag" { source: Sampler, cell: f32, enter: f32, leave: f32, seed: f32, columns: f32 }
    Dollhouse = "Dollhouse.frag" {
        /// Between its walls, in logical px.
        width: f32,
        /// How many of its rooms are lit, 0 to 1.
        lit: f32,
        /// How much taller it stands than at rest.
        squash: f32,
        /// How far its roof leans.
        sway: f32,
    }
    /// The old wallpaper as a page, turned from its corner.
    Page = "Page.frag" { source: Sampler, turn: f32 }
}

const FLAKE: f64 = 0.0;
const GLINT: f64 = 1.0;
const SHAPE: f64 = 2.0;

/// A rosette whose candle goes out as it is let go, until the pointer comes back to it.
struct Candle {
    thumb: SimpleKnob,
    pressed: bool,
    out: bool,
}

impl KnobEffect for Candle {
    fn set(&mut self, hand: &Hand) {
        self.out = !hand.pressed && hand.hovered && (self.out || self.pressed);
        self.pressed = hand.pressed;
        self.thumb.set(&Hand { hovered: hand.hovered && !self.out, ..*hand });
    }

    fn advance(&mut self, dt: f64) {
        self.thumb.advance(dt);
    }

    fn animating(&self) -> bool {
        self.thumb.animating()
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.thumb.set_frame_rate(fps);
    }

    fn time(&self) -> f32 {
        self.thumb.time()
    }

    fn bounds(&self) -> Rect {
        self.thumb.bounds()
    }

    fn render(&mut self, frame: &Frame, at: (f32, f32)) {
        self.thumb.render(frame, at);
    }
}

pub fn knob(hand: &Hand) -> impl KnobEffect + use<> {
    let bounds = |h: &Hand| {
        let s = h.size;
        // The candle stands on a slider's.
        if h.slides() { Rect::new(-3.0, -s * 1.4, s + 6.0, s * 2.4 + 3.0) } else { Rect::new(-3.0, -3.0, s + 6.0, s + 6.0) }
    };
    Candle { thumb: SimpleKnob::new::<Knob>(hand, bounds).dims_over(0.18), pressed: hand.pressed, out: false }
}

// ── Interactions ──

#[derive(Default)]
struct Glitter {
    shed: Owed,
}

impl ParticlesOnly<Bit, Glitter> {
    /// A flake tossed up that flutters down.
    fn toss(&mut self, x: f64, y: f64, vx: f64, vy: f64, life: f64) {
        self.bits.emit(FLAKE, Spawn::at(x, y, life, rnd(5.0, 9.0)).vel(vx, vy).gravity(330.0).drag(2.4).spin(rnd(0.0, 360.0), rnd(-200.0, 200.0)));
    }
}

impl InteractionEffect for ParticlesOnly<Bit, Glitter> {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        let ((x, y), back) = ((at.0 as f64, at.1 as f64), -(dx as f64).signum());
        for _ in 0..self.state.shed.drain((dx as f64).abs(), 40.0, 11.0) {
            self.toss(x + back * rnd(4.0, 9.0), y + rnd(-4.0, 4.0), back * rnd(10.0, 45.0), rnd(-70.0, -20.0), rnd(0.45, 0.75));
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        // The candle goes out, and the wish goes up.
        let (x, y) = (at.0 as f64, at.1 as f64 - 24.0);
        for _ in 0..9 {
            self.toss(x + rnd(-3.0, 3.0), y, rnd(-55.0, 55.0), rnd(-130.0, -50.0), rnd(0.6, 1.0));
        }
        self.bits.emit(GLINT, Spawn::at(x, y, 0.4, 24.0).z(1.0));
    }

    fn pick(&mut self, area: Rect, at: (f32, f32)) {
        // From round the control, which stays clear, and lower where there is no room to rise.
        let (x, y) = (at.0 as f64, at.1 as f64);
        let (w, h) = ((area.w as f64 / 2.0 + 3.0).min(26.0), (area.h as f64 / 2.0 + 2.0).min(18.0));
        let up = (y / 70.0).clamp(0.25, 1.0);
        for _ in 0..16 {
            let (sin, cos) = rnd(0.0, std::f64::consts::TAU).sin_cos();
            self.toss(x + cos * w, y + sin * h, cos * rnd(50.0, 120.0), rnd(-190.0, -70.0) * up, rnd(0.6, 1.0));
        }
        for side in [-1.0, 1.0] {
            let shape = Spawn::at(x + side * w, y, rnd(0.7, 0.9), rnd(14.0, 18.0).round()).vel(side * rnd(50.0, 100.0), rnd(-180.0, -130.0) * up);
            self.bits.emit(SHAPE, shape.gravity(360.0).drag(1.8).spin(rnd(0.0, 360.0), side * rnd(120.0, 260.0)));
        }
        self.bits.emit(GLINT, Spawn::at(x + w, y - h, 0.35, 16.0).z(1.0));
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        let (x, y) = switch_thumb(area, on);
        for _ in 0..if on { 8 } else { 3 } {
            self.toss(x, y - 3.0, rnd(-60.0, 60.0), rnd(-150.0, -60.0), rnd(0.5, 0.8));
        }
        if on {
            self.bits.emit(GLINT, Spawn::at(x + 9.0, y - 9.0, 0.4, 14.0).z(1.0));
        }
    }
}

pub fn interactions(look: Look, clock: EffectClock) -> impl InteractionEffect {
    ParticlesOnly::<Bit, Glitter>::new(look, Particles::new(Bit {}, clock))
}

// ── Launcher transition ──

const ENTER_TIME: f64 = 0.5;
const EXIT_TIME: f64 = 0.62;
const TAIL_TIME: f64 = 0.05;
const CELL: f32 = 13.0;
/// The dollhouse comes down as the last of the panel is in.
const DROP_AT: f64 = 0.42;
const DROP_TIME: f64 = 0.24;
/// Its four rooms light up.
const LIGHT_TIME: f64 = 1.1;

struct OvernightLauncher {
    seed: f32,
    open: f64,
    next_flake: f64,
    bits: Particles<Bit>,
}

/// Where the dollhouse stands on the panel: the middle of its foot, and how wide it is.
struct Plot {
    x: f32,
    y: f32,
    width: f32,
}

impl Plot {
    /// None where there is no room for it over the panel.
    fn on(rect: Rect) -> Option<Plot> {
        let width = ((rect.y - 10.0) / 1.24).min(84.0);
        (width >= 44.0).then(|| Plot { x: rect.x + (rect.w * 0.17).max(width * 0.62), y: rect.y + 1.0, width })
    }
}

impl OvernightLauncher {
    /// Since the dollhouse landed, less than 0 before.
    fn settled(&self) -> f64 {
        self.open - DROP_AT - DROP_TIME
    }

    fn house(&self, rect: Rect, leave: f64) -> Option<(Dollhouse, Rect, f32)> {
        let fall = LauncherStage::span(self.open, DROP_AT, DROP_AT + DROP_TIME);
        let Plot { x, y, width } = Plot::on(rect).filter(|_| fall > 0.0)?;
        // It gives as it lands, and rocks the dust off its roof.
        let settled = self.settled().max(0.0);
        let ring = if settled > 0.0 { (-settled * 7.0).exp() } else { 0.0 };
        let (squash, sway) = (-0.12 * ring * (settled * 30.0).cos(), 0.07 * ring * (settled * 24.0).sin());
        let (w, h) = (width * 1.40, width * 1.22);
        let up = (90.0 * (1.0 - fall * fall) + 46.0 * leave).min((y - h) as f64);
        let shown = (fall * 4.0).min(1.0) * (1.0 - leave * 2.2).max(0.0);
        let lit = (settled / LIGHT_TIME).min(1.0) as f32;
        let house = Dollhouse { width, lit, squash: squash as f32, sway: sway as f32 };
        Some((house, Rect::new(x - w / 2.0, y - h - up as f32, w, h), shown as f32))
    }

    /// Dust off the peak of the roof, carried along the panel's top.
    fn shed(&mut self, dt: f64, plot: &Plot) {
        self.next_flake -= dt;
        if self.next_flake > 0.0 {
            return;
        }
        self.next_flake = rnd(0.10, 0.26);
        let (x, y) = (plot.x as f64, (plot.y - plot.width * 1.12) as f64);
        if random() < 0.12 {
            return self.bits.emit(GLINT, Spawn::at(x + rnd(-2.0, 60.0), y + rnd(0.0, 24.0), 0.6, rnd(10.0, 16.0).round()));
        }
        // Slow enough to end above the panel, not over it.
        let flake = Spawn::at(x, y, rnd(2.2, 3.4), rnd(4.5, 8.0)).vel(rnd(60.0, 190.0), rnd(-10.0, 0.0));
        let fall = plot.width as f64 / 84.0;
        self.bits.emit(FLAKE, flake.gravity(rnd(12.0, 20.0) * fall).drag(0.45).spin(rnd(0.0, 360.0), rnd(-90.0, 90.0)));
    }

    fn burst(&mut self, plot: &Plot) {
        let width = plot.width as f64;
        for _ in 0..22 {
            let (dx, dy) = (rnd(-0.5, 0.5) * width, rnd(0.0, 0.55) * width);
            let flake = Spawn::at(plot.x as f64 + dx, plot.y as f64 - dy, rnd(0.5, 0.8), rnd(5.0, 10.0));
            self.bits.emit(FLAKE, flake.vel(dx * 2.5, rnd(-190.0, -60.0)).gravity(420.0).drag(1.6).spin(rnd(0.0, 360.0), rnd(-200.0, 200.0)));
        }
    }
}

impl LauncherBody for OvernightLauncher {
    fn set_frame_rate(&mut self, fps: u32) {
        self.bits.set_frame_rate(fps);
    }

    fn on_active(&mut self, active: bool, stage: &LauncherStage, rect: Rect) {
        if let Some(plot) = Plot::on(rect).filter(|_| !active && stage.leave == 0.0 && self.settled() >= 0.0) {
            self.burst(&plot);
        }
    }

    fn advance(&mut self, real_dt: f64, stage: &mut LauncherStage, rect: Rect) {
        // Opened again as it goes, the panel is back at once.
        if stage.active && stage.leave > 0.0 {
            (stage.leave, stage.enter) = (0.0, 1.0);
            self.bits = Particles::new(Bit {}, stage.clock);
        }
        if let Some(dt) = stage.advance(real_dt)
            && stage.active
            && stage.leave == 0.0
        {
            self.open += dt;
            if let Some(plot) = Plot::on(rect).filter(|_| self.settled() >= 0.0) {
                self.shed(dt, &plot);
            }
        }
        // What is in the air goes with the panel.
        self.bits.opacity = 1.0 - stage.leave as f32;
        self.bits.advance(real_dt);
    }

    fn render(&mut self, frame: &Frame, stage: &LauncherStage, panel: Option<&Texture>, rect: Rect) {
        if stage.leave >= 1.0 {
            return;
        }
        if let Some((house, at, shown)) = self.house(rect, stage.leave) {
            frame.draw(house.at(at).opacity(shown));
        }
        if let Some(panel) = panel.filter(|_| stage.capturing()) {
            let (enter, leave, seed) = (stage.enter as f32, stage.leave as f32, self.seed);
            frame.draw(Settled { source: panel.smooth(), cell: CELL, enter, leave, seed }.at(rect));
            let (columns, rows) = ((rect.w / CELL).ceil() + 1.0, (rect.h / (CELL * 0.866)).ceil() + 1.0);
            frame.draw_mesh(Sequin { source: panel.smooth(), cell: CELL, enter, leave, seed, columns }.at(rect), 4, (columns * rows) as i32);
        }
        self.bits.render(frame);
    }
}

pub fn launcher_transition(_: Rect, _: f32, clock: EffectClock) -> (LauncherStage, impl LauncherBody) {
    let bits = Particles::new(Bit {}, clock);
    (LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock), OvernightLauncher { seed: random() as f32, open: 0.0, next_flake: 0.0, bits })
}

// ── Wallpaper transition ──

const TURN_TIME: f64 = 1.5;

struct OvernightWallpaper {
    outgoing: Texture,
}

impl WallpaperBody for OvernightWallpaper {
    fn render(&mut self, frame: &Frame, stage: &WallpaperStage) {
        let t = (stage.clock.clock / TURN_TIME).min(1.0);
        if t >= 1.0 {
            return;
        }
        // The corner lifts slowly, then the page goes over.
        let turn = (t * t * (3.0 - 2.0 * t)).powf(1.15) as f32;
        frame.draw(Page { source: self.outgoing.smooth(), turn }.at(Rect::new(0.0, 0.0, frame.size.0, frame.size.1)));
    }
}

pub fn wallpaper_transition(_: (f32, f32), outgoing: Texture, _: &Rc<Texture>, clock: EffectClock) -> (WallpaperStage, impl WallpaperBody + use<>) {
    (WallpaperStage::new(TURN_TIME, clock), OvernightWallpaper { outgoing })
}
