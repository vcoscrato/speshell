//! Water theme: pool clock face, stretching drop knob, splashes and drips,
//! water-whip launcher transition, and ripple wallpaper transition.
use std::{f64::consts::PI, rc::Rc};

use crate::themes::fx::{
    Look, Rect, Shader,
    clock::EffectClock,
    gpu::{Sampler, Texture},
    knob::{Hand, KnobEffect, SimpleKnob, Spring, Thumb, Trail, centered},
    particles::{Particle, Particles, Spawn},
    random, rnd,
    shader::{lighter, mix, shaders},
    stage::{Hands, LauncherBody, LauncherStage, Owed, ParticlesOnly, WallpaperBody, WallpaperStage, switch_thumb},
    target::{Frame, InteractionEffect},
};

shaders! {
    // The theme's water tones, shared by the clock, transitions and streams.
    colors(theme) {
        deep = mix(theme.accent, theme.base, 0.45);
        mid = mix(theme.accent, theme.crust, 0.1);
        foam = lighter(mix(theme.text, theme.sky, 0.2), 1.15);
    }

    Clock: Hands = "Clock.frag" {}
    Knob: Thumb = "Knob.frag" {}
    /// Drops, ripples, crowns and jets.
    Bit[many]: Particle = "Interactions.frag" {
        /// 0 falls freely, 1 grows as it pours in, 2 arcs to a landing.
        arrive: f32,
        /// Vertical foreshortening of a ripple.
        squash: f32,
        /// Tilt of a crown or jet from the motion that raised it.
        lean: f32,
    }
    /// A stream of water spiraling into or out of the panel's middle.
    Whip = "Whip.frag" { r0: f32, k: f32, th0: f32, head: f32, len: f32 }
    /// The captured panel seen through a sheet of water.
    Sheet = "Sheet.frag" { source: Sampler, origin: (f32, f32), grow: f32, settle: f32 }
    /// Orbiting mist and water orbs, packed into a 31×2 float table.
    Motes = "Held.glsl" "Motes.frag" { flow: f32 }
    /// Translucent currents, drifting mist and wobbling orbs around the open panel.
    Held = "Held.glsl" "Held.frag" { motes: Sampler, flow: f32 }
    /// Stream droplets, packed into a 36×2 float table.
    Drops = "Streams.glsl" "Drops.frag" { flow: f32 }
    /// Streams of water and flung droplets orbiting the open panel.
    Stream = "Streams.glsl" "Stream.frag" { drop_table: Sampler, flow: f32 }
    /// A splash and spreading ripple between the outgoing and incoming wallpapers.
    Ripple = "Ripple.frag" { outgoing: Sampler, incoming: Sampler, ring: f32, strength: f32, calm: f32, age: f32 }
}

pub fn knob(hand: &Hand) -> impl KnobEffect + use<> {
    SimpleKnob::new::<Knob>(hand, |h| centered(h.size, 2.0)).animated().trailed(Trail::Spring(Spring::new(hand.travel, 6.0, 0.25)))
}

// ── Interactions ──

const DROP: f64 = 0.0;
const RIPPLE: f64 = 1.0;
const CROWN: f64 = 2.0;
const JET: f64 = 3.0;
const PLAIN: Bit = Bit { arrive: 0.0, squash: 1.0, lean: 0.0 };

struct WaterState {
    drop: Owed,
    ripple: Owed,
    ripple_every: f64,
}

impl Default for WaterState {
    fn default() -> Self {
        Self { drop: Owed::default(), ripple: Owed::default(), ripple_every: 30.0 }
    }
}

pub fn interactions(look: Look, clock: EffectClock) -> impl InteractionEffect {
    ParticlesOnly::<Bit, WaterState>::new(look, Particles::new(PLAIN, clock).with_capacity(128))
}

impl ParticlesOnly<Bit, WaterState> {
    fn drop(&mut self, x: f64, y: f64, vx: f64, vy: f64) {
        self.bits.emit(DROP, Spawn::at(x, y, rnd(0.4, 0.6), rnd(7.0, 11.0).round()).vel(vx, vy).gravity(900.0).orient().z(2.0));
    }

    fn pour(&mut self, tx: f64, ty: f64, t: f64) {
        let g = 1400.0;
        let (x, y) = (tx + rnd(-4.0, 4.0), ty - rnd(46.0, 72.0));
        self.bits.emit_as(
            DROP,
            Spawn::at(x, y, t, rnd(15.0, 20.0).round()).vel((tx - x) / t, (ty - y) / t - 0.5 * g * t).gravity(g).orient().z(2.0),
            Bit { arrive: 1.0, ..PLAIN },
        );
        self.bits.emit_as(RIPPLE, Spawn::at(tx, ty, 0.3, rnd(16.0, 22.0).round()).delay(t), Bit { squash: 0.35, ..PLAIN });
        if random() < 0.5 {
            for _ in 0..2 {
                let p = Spawn::at(tx, ty - 2.0, rnd(0.2, 0.3), 6.0).vel(rnd(-80.0, 80.0), -rnd(90.0, 150.0)).gravity(900.0).delay(t).orient().z(2.0);
                self.bits.emit(DROP, p);
            }
        }
    }

    fn ripple(&mut self, x: f64, y: f64, size: f64, squash: f32, delay: f64) {
        self.bits.emit_as(RIPPLE, Spawn::at(x, y, 0.55, size).delay(delay), Bit { squash, ..PLAIN });
    }

    fn fling(&mut self, (x, y): (f64, f64), (vx, vy): (f64, f64), ground: f64, size: f64, delay: f64) {
        let g = 900.0;
        let t = (-vy + (vy * vy + 2.0 * g * ground.max(0.0)).sqrt()) / g;
        self.bits.emit_as(DROP, Spawn::at(x, y, t, size).vel(vx, vy).gravity(g).delay(delay).orient().z(2.0), Bit { arrive: 2.0, ..PLAIN });
        self.ripple(x + vx * t, y + ground, (size * rnd(1.6, 2.4)).round(), 0.3, delay + t);
    }

    fn splash(&mut self, x: f64, y: f64, scale: f64, jet: bool) {
        let ((t, g), fall, vx) = ((0.13, 1400.0), (y + 14.0).min(70.0) * scale, rnd(-70.0, 70.0) * scale);
        let (vy, lean) = (fall / t - 0.5 * g * t, vx / 70.0);
        self.bits.emit_as(
            DROP,
            Spawn::at(x - vx * t, y - fall, t, (16.0 * scale).round()).vel(vx, vy).gravity(g).orient().z(2.0),
            Bit { arrive: 1.0, ..PLAIN },
        );
        self.bits.emit_as(CROWN, Spawn::at(x, y, 0.42, (46.0 * scale).round()).delay(t).z(1.0), Bit { lean: lean as f32, ..PLAIN });
        self.ripple(x, y + 2.0, (50.0 * scale).round(), 0.3, t + 0.04);
        self.ripple(x + vx * 0.08, y + 3.0, (rnd(56.0, 70.0) * scale).round(), 0.28, t + 0.2);
        for _ in 0..(rnd(6.0, 10.0) * scale).round() as u32 {
            let (a, v) = (-PI / 2.0 + rnd(-1.35, 1.35) + lean * 0.4, rnd(70.0, 220.0) * scale.sqrt());
            self.fling((x, y - 3.0), (a.cos() * v, a.sin() * v), rnd(-1.0, 8.0) * scale + 3.0, (rnd(4.0, 10.0) * scale.sqrt()).round(), t + rnd(0.02, 0.09));
        }
        for _ in 0..6 {
            let (b, sv) = (-PI / 2.0 + rnd(-1.5, 1.5), rnd(150.0, 300.0) * scale);
            let p = Spawn::at(x, y - 2.0, rnd(0.2, 0.35), 4.0).vel(b.cos() * sv, b.sin() * sv).drag(5.0).gravity(300.0).delay(t).orient().z(2.0);
            self.bits.emit(DROP, p);
        }
        if jet {
            let l = rnd(-0.35, 0.35) + lean * 0.2;
            self.bits.emit_as(JET, Spawn::at(x, y - 0.9 * 15.0 * scale, 0.55, (30.0 * scale).round()).delay(t + 0.16).z(1.0), Bit { lean: l as f32, ..PLAIN });
        }
        if random() < 0.6 {
            let ox = rnd(8.0, 16.0) * if random() < 0.5 { -1.0 } else { 1.0 } * scale;
            let p = Spawn::at(x + ox - vx * t, y - fall, t, (9.0 * scale).round()).vel(vx, vy).gravity(g).delay(0.07).orient().z(2.0);
            self.bits.emit_as(DROP, p, Bit { arrive: 1.0, ..PLAIN });
            self.ripple(x + ox, y + 3.0, (28.0 * scale).round(), 0.32, t + 0.07);
            for _ in 0..2 {
                self.fling((x + ox, y + 1.0), (rnd(-70.0, 70.0), -rnd(90.0, 150.0)), 3.0, 5.0, t + 0.07);
            }
        }
    }
}

impl InteractionEffect for ParticlesOnly<Bit, WaterState> {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        let ((x, y, dx), back, every) = ((at.0 as f64, at.1 as f64, dx as f64), if dx > 0.0 { -1.0 } else { 1.0 }, if dx < 0.0 { 5.0 } else { 8.0 });
        let n = self.state.drop.drain(dx.abs(), 48.0, every);
        for i in (0..n).rev() {
            let owed = self.state.drop.0 + i as f64 * every;
            if dx < 0.0 {
                let p = Spawn::at(x + owed + rnd(2.0, 8.0), y + 4.0, rnd(0.45, 0.6), rnd(10.0, 15.0).round())
                    .vel(rnd(-8.0, 8.0), rnd(10.0, 60.0))
                    .gravity(1100.0)
                    .delay(rnd(0.0, 0.05))
                    .orient()
                    .z(2.0);
                self.bits.emit(DROP, p);
            } else {
                self.pour(x - owed - rnd(4.0, 22.0), y + 1.0, rnd(0.16, 0.22));
            }
        }
        if self.state.ripple.trigger(dx.abs(), self.state.ripple_every) {
            self.state.ripple_every = rnd(24.0, 48.0);
            self.ripple(x + back * rnd(0.0, 6.0), y + rnd(1.0, 4.0), rnd(26.0, 44.0).round(), rnd(0.28, 0.42) as f32, 0.0);
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        self.ripple(x, y + 2.0, 48.0, 0.35, 0.0);
        for _ in 0..3 {
            self.drop(x, y - 3.0, rnd(-80.0, 80.0), -rnd(160.0, 240.0));
        }
    }

    fn pick(&mut self, _area: Rect, at: (f32, f32)) {
        self.splash(at.0 as f64, at.1 as f64, 1.0, true);
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        let (x, cy) = switch_thumb(area, on);
        if on {
            self.splash(x, cy, 0.6, false);
        } else {
            self.ripple(x, cy + area.h as f64 / 2.0, 40.0, 0.35, 0.0);
            self.drop(x, cy + 4.0, rnd(-20.0, 20.0), 40.0);
        }
    }
}

// ── Launcher transition ──

const ENTER_TIME: f64 = 1.04;
const EXIT_TIME: f64 = 0.72;
const TAIL_TIME: f64 = 0.1;
const PAD: f32 = 76.0;
const SPIRAL_PITCH: f64 = 0.37;
const CORE: f32 = 22.0;
const START_ANGLE: f64 = 2.65;
const HELD_MARGIN: f32 = 240.0;
const STREAM_MARGIN: f32 = 120.0;

fn smooth_curve(x: f64) -> f64 {
    x * x * (3.0 - 2.0 * x)
}

#[derive(Default)]
struct WaterLauncher {
    motes: Option<Texture>,
    drops: Option<Texture>,
}

pub fn launcher_transition(_: Rect, _: f32, clock: EffectClock) -> (LauncherStage, impl LauncherBody) {
    (LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock), WaterLauncher::default())
}

impl LauncherBody for WaterLauncher {
    fn render(&mut self, frame: &Frame, stage: &LauncherStage, panel: Option<&Texture>, pr: Rect) {
        let reach = (pr.w as f64).hypot(pr.h as f64) / 2.0;
        let ((enter, leave), (span, ease)) = ((stage.enter, stage.leave), (LauncherStage::span, LauncherStage::ease));
        // The spiral gathers into a pool. Its wake runs out to the frame
        // while the last of the incoming stream curls behind the panel.
        let grow = smooth_curve(span(enter, 0.19, 0.54)) * (1.0 - smooth_curve(span(leave, 0.12, 0.61)));
        let settle = span(enter, 0.26, 0.79) * (1.0 - span(leave, 0.0, 0.49));
        let flow = (ease(span(enter, 0.55, 1.0)) * (1.0 - smooth_curve(span(leave, 0.0, 0.37)))) as f32;
        let full = Rect::new(0.0, 0.0, frame.size.0, frame.size.1);
        let start_r = (reach * 1.85).max(CORE as f64);
        let arc = (start_r / CORE as f64).ln() / SPIRAL_PITCH;
        let head = arc * span(enter, 0.0, 0.48);
        let tail = 4.7 * (1.0 - smooth_curve(span(enter, 0.27, 0.58)));
        if tail > 0.0 && leave < 0.2 {
            let whip = Whip { r0: start_r as f32, k: SPIRAL_PITCH as f32, th0: START_ANGLE as f32, head: head as f32, len: head.min(tail) as f32 };
            frame.draw(whip.at(full).opacity((1.0 - span(leave, 0.0, 0.2)) as f32));
        }

        let dep_head = (arc + 3.6) * span(leave, 0.45, 1.0);
        if enter > 0.19 && dep_head > 0.0 && leave < 1.0 {
            let whip = Whip { r0: CORE, k: -SPIRAL_PITCH as f32, th0: -0.7, head: dep_head as f32, len: dep_head.min(4.7) as f32 };
            frame.draw(whip.at(full).opacity((span(enter, 0.19, 0.42) * (1.0 - span(leave, 0.89, 1.0))) as f32));
        }

        if let Some(panel) = panel.filter(|_| stage.capturing() && grow > 0.0) {
            // Keep the first drop attached to the tip, then let it settle at the center.
            let offset = start_r * (-SPIRAL_PITCH * head).exp() * (1.0 - smooth_curve(span(enter, 0.20, 0.40)));
            let (sin, cos) = (START_ANGLE + head).sin_cos();
            let sheet = Sheet { source: panel.smooth(), origin: ((cos * offset) as f32, (sin * offset) as f32), grow: grow as f32, settle: settle as f32 };
            frame.draw(sheet.at(pr.grown(PAD)));
        }

        if flow > 0.0 {
            let motes = self.motes.get_or_insert_with(|| frame.gpu.layer_f32(31, 2));
            frame.fill(motes, Motes { flow });
            frame.draw(Held { motes: motes.nearest(), flow }.at(pr.grown(HELD_MARGIN)));

            let drops = self.drops.get_or_insert_with(|| frame.gpu.layer_f32(36, 2));
            frame.fill(drops, Drops { flow });
            frame.draw(Stream { drop_table: drops.nearest(), flow }.at(pr.grown(STREAM_MARGIN)));
        }
    }
}

// ── Wallpaper transition ──

const SPREAD_TIME: f64 = 1.5;
const CALM_TIME: f64 = 0.6;

struct WaterWallpaper {
    outgoing: Texture,
    incoming: Rc<Texture>,
}

pub fn wallpaper_transition(_: (f32, f32), outgoing: Texture, incoming: &Rc<Texture>, clock: EffectClock) -> (WallpaperStage, impl WallpaperBody + use<>) {
    (WallpaperStage::new(SPREAD_TIME + CALM_TIME, clock), WaterWallpaper { outgoing, incoming: Rc::clone(incoming) })
}

impl WallpaperBody for WaterWallpaper {
    fn render(&mut self, frame: &Frame, stage: &WallpaperStage) {
        let ((width, height), clock) = (frame.size, stage.clock.clock);
        let (w, h) = (width as f64, height as f64);
        let (sweep, calm_phase) = ((clock / SPREAD_TIME).min(1.0), ((clock - SPREAD_TIME) / CALM_TIME).clamp(0.0, 1.0));
        let reach = (w * 0.5).hypot(h * 0.55) + 120.0;
        let ring = (1.0 - (1.0 - sweep).powf(1.6)) * reach;
        let calm = calm_phase.max(if sweep > 0.85 { (sweep - 0.85) / 0.6 } else { 0.0 });
        let ripple = Ripple {
            outgoing: self.outgoing.smooth(),
            incoming: self.incoming.smooth(),
            ring: ring as f32,
            strength: (21.0 * (1.0 - 0.5 * sweep)) as f32,
            calm: calm as f32,
            age: (sweep * SPREAD_TIME) as f32,
        };
        frame.draw(ripple.at(Rect::new(0.0, 0.0, width, height)));
    }
}
