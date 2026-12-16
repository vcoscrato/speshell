//! Water theme: pool clock face, stretching drop knob, splashes and drips,
//! water-whip launcher transition, and ripple wallpaper transition.
use std::{f64::consts::PI, rc::Rc};

use crate::{
    fx_set, fx_with,
    themes::fx::{
        clock::EffectClock,
        gpu::Texture,
        item::{Rect, ShaderItem},
        knob::{Hand, KnobEffect, KnobTrail, SimpleKnob, centered},
        palette::{Color, Palette, mix},
        particles::{Particles, Spawn},
        random, rnd,
        stage::{Face, Launcher, LauncherBody, LauncherStage, Owed, ParticlesOnly, Wallpaper, WallpaperBody, WallpaperStage, switch_thumb},
        target::{Effect, Frame, InteractionEffect, LauncherEffect},
    },
};

macro_rules! color_fns {
    ($t:ident; $($name:ident => $expr:expr),+ $(,)?) => { $(fn $name($t: &Palette) -> Color { $expr })+ };
}
color_fns! { t; deep => mix(t.accent, t.bg, 0.45), mid => mix(t.accent, t.crust, 0.1), foam => mix(t.text, t.sky, 0.2).lighter(1.15) }
fn water_colors(t: &Palette) -> [(&'static str, Color); 4] {
    [("cDeep", deep(t)), ("cMid", mid(t)), ("cLight", t.sky), ("cFoam", foam(t))]
}

// ── Clock face & Knob ──

pub fn clock_face(p: &Palette, x: f32, y: f32, size: f32) -> Face {
    Face::new(
        "water/Clock.frag",
        [("cDeep", deep(p)), ("cMid", mid(p)), ("cLight", p.sky), ("cFoam", foam(p)), ("cAbyss", p.crust), ("cRim", p.surface2), ("cTeal", p.teal)],
        x,
        y,
        size,
    )
}

pub fn knob(p: &Palette, hand: &Hand) -> impl KnobEffect + use<> {
    SimpleKnob::new(
        "water/Knob.frag",
        [("cWater", p.accent), ("cLight", p.sky), ("cFoam", p.text), ("cDeep", p.crust)],
        hand,
        true,
        None,
        KnobTrail::spring(hand.travel, 6.0, 0.25, "stretch", 14.0),
        0.0,
        |h| (centered(h.size, 2.0), None, None),
    )
}

// ── Interactions ──

const DROP: f64 = 0.0;
const RIPPLE: f64 = 1.0;
const CROWN: f64 = 2.0;
const JET: f64 = 3.0;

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

pub fn interactions(p: &Palette, clock: EffectClock) -> impl InteractionEffect + use<> {
    let props = vec![
        ("arrive", 0.0_f32.into()),
        ("squash", 1.0_f32.into()),
        ("lean", 0.0_f32.into()),
        ("cWater", p.accent.into()),
        ("cLight", p.sky.into()),
        ("cFoam", p.text.into()),
        ("cDeep", p.crust.into()),
    ];
    ParticlesOnly::<WaterState>::new(Particles::new("water/Interactions.frag", props, clock).with_capacity(128))
}

impl ParticlesOnly<WaterState> {
    fn drop(&mut self, x: f64, y: f64, vx: f64, vy: f64) {
        self.bits.emit(DROP, Spawn::at(x, y, rnd(0.4, 0.6), rnd(7.0, 11.0).round()).vel(vx, vy).gravity(900.0).orient().z(2.0).prop("arrive", 0.0_f32));
    }

    fn pour(&mut self, tx: f64, ty: f64, t: f64) {
        let g = 1400.0;
        let (x, y) = (tx + rnd(-4.0, 4.0), ty - rnd(46.0, 72.0));
        self.bits.emit(
            DROP,
            Spawn::at(x, y, t, rnd(15.0, 20.0).round()).vel((tx - x) / t, (ty - y) / t - 0.5 * g * t).gravity(g).orient().z(2.0).prop("arrive", 1.0_f32),
        );
        self.bits.emit(RIPPLE, Spawn::at(tx, ty, 0.3, rnd(16.0, 22.0).round()).delay(t).prop("squash", 0.35_f32));
        if random() < 0.5 {
            for _ in 0..2 {
                let p = Spawn::at(tx, ty - 2.0, rnd(0.2, 0.3), 6.0)
                    .vel(rnd(-80.0, 80.0), -rnd(90.0, 150.0))
                    .gravity(900.0)
                    .delay(t)
                    .orient()
                    .z(2.0)
                    .prop("arrive", 0.0_f32);
                self.bits.emit(DROP, p);
            }
        }
    }

    fn ripple(&mut self, x: f64, y: f64, size: f64, squash: f32, delay: f64) {
        self.bits.emit(RIPPLE, Spawn::at(x, y, 0.55, size).delay(delay).prop("squash", squash));
    }

    fn fling(&mut self, (x, y): (f64, f64), (vx, vy): (f64, f64), ground: f64, size: f64, delay: f64) {
        let g = 900.0;
        let t = (-vy + (vy * vy + 2.0 * g * ground.max(0.0)).sqrt()) / g;
        self.bits.emit(DROP, Spawn::at(x, y, t, size).vel(vx, vy).gravity(g).delay(delay).orient().z(2.0).prop("arrive", 2.0_f32));
        self.ripple(x + vx * t, y + ground, (size * rnd(1.6, 2.4)).round(), 0.3, delay + t);
    }

    fn splash(&mut self, x: f64, y: f64, scale: f64, jet: bool) {
        let ((t, g), fall, vx) = ((0.13, 1400.0), (y + 14.0).min(70.0) * scale, rnd(-70.0, 70.0) * scale);
        let (vy, lean) = (fall / t - 0.5 * g * t, vx / 70.0);
        self.bits.emit(DROP, Spawn::at(x - vx * t, y - fall, t, (16.0 * scale).round()).vel(vx, vy).gravity(g).orient().z(2.0).prop("arrive", 1.0_f32));
        self.bits.emit(CROWN, Spawn::at(x, y, 0.42, (46.0 * scale).round()).delay(t).z(1.0).prop("lean", lean as f32));
        self.ripple(x, y + 2.0, (50.0 * scale).round(), 0.3, t + 0.04);
        self.ripple(x + vx * 0.08, y + 3.0, (rnd(56.0, 70.0) * scale).round(), 0.28, t + 0.2);
        for _ in 0..(rnd(6.0, 10.0) * scale).round() as u32 {
            let (a, v) = (-PI / 2.0 + rnd(-1.35, 1.35) + lean * 0.4, rnd(70.0, 220.0) * scale.sqrt());
            self.fling((x, y - 3.0), (a.cos() * v, a.sin() * v), rnd(-1.0, 8.0) * scale + 3.0, (rnd(4.0, 10.0) * scale.sqrt()).round(), t + rnd(0.02, 0.09));
        }
        for _ in 0..6 {
            let (b, sv) = (-PI / 2.0 + rnd(-1.5, 1.5), rnd(150.0, 300.0) * scale);
            let p = Spawn::at(x, y - 2.0, rnd(0.2, 0.35), 4.0)
                .vel(b.cos() * sv, b.sin() * sv)
                .drag(5.0)
                .gravity(300.0)
                .delay(t)
                .orient()
                .z(2.0)
                .prop("arrive", 0.0_f32);
            self.bits.emit(DROP, p);
        }
        if jet {
            let l = rnd(-0.35, 0.35) + lean * 0.2;
            self.bits.emit(JET, Spawn::at(x, y - 0.9 * 15.0 * scale, 0.55, (30.0 * scale).round()).delay(t + 0.16).z(1.0).prop("lean", l as f32));
        }
        if random() < 0.6 {
            let ox = rnd(8.0, 16.0) * if random() < 0.5 { -1.0 } else { 1.0 } * scale;
            let p = Spawn::at(x + ox - vx * t, y - fall, t, (9.0 * scale).round()).vel(vx, vy).gravity(g).delay(0.07).orient().z(2.0).prop("arrive", 1.0_f32);
            self.bits.emit(DROP, p);
            self.ripple(x + ox, y + 3.0, (28.0 * scale).round(), 0.32, t + 0.07);
            for _ in 0..2 {
                self.fling((x + ox, y + 1.0), (rnd(-70.0, 70.0), -rnd(90.0, 150.0)), 3.0, 5.0, t + 0.07);
            }
        }
    }
}

impl InteractionEffect for ParticlesOnly<WaterState> {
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
                    .z(2.0)
                    .prop("arrive", 0.0_f32);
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

const ENTER_TIME: f64 = 1.0;
const EXIT_TIME: f64 = 0.65;
const TAIL_TIME: f64 = 0.1;
const PAD: f32 = 40.0;
const HELD_MARGIN: f32 = 240.0;
const STREAM_MARGIN: f32 = 120.0;

fn smooth_curve(x: f64) -> f64 {
    x * x * (3.0 - 2.0 * x)
}

fn prepare_whip(item: &mut ShaderItem, rect: Rect, time: f32, center: (f32, f32), r0: Option<f32>, span: (f32, f32)) {
    item.set_box(rect);
    if !item.visible || rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    if let Some(r0) = r0 {
        item.set("r0", r0);
    }
    fx_set!(item, "time" => time, "resolution" => (rect.w, rect.h), "center" => center, "head" => span.0, "len" => span.1);
}

struct WaterLauncher {
    arriving: ShaderItem,
    departing: ShaderItem,
    sheet: ShaderItem,
    motes_pass: ShaderItem,
    motes_tex: Option<Texture>,
    held: ShaderItem,
    drops_pass: ShaderItem,
    drops_tex: Option<Texture>,
    stream: ShaderItem,
}

pub fn launcher_transition(p: &Palette, rect: Rect, radius: f32, clock: EffectClock) -> impl LauncherEffect + use<> {
    let colors = water_colors(p);
    let body = WaterLauncher {
        arriving: fx_with!(ShaderItem::new("water/Whip.frag").with_colors(colors), "k" => 0.2_f32, "th0" => 2.4_f32, "spin" => 1.0_f32, "tubeWidth" => 24.0_f32),
        departing: fx_with!(ShaderItem::new("water/Whip.frag").with_colors(colors), "r0" => 22.0_f32, "k" => -0.2_f32, "th0" => -0.7_f32, "spin" => 1.0_f32, "tubeWidth" => 24.0_f32),
        sheet: ShaderItem::new("water/LauncherTransition.frag").with_colors(colors),
        motes_pass: ShaderItem::new("water/LauncherTransition.motes.frag").blending(false),
        motes_tex: None,
        held: ShaderItem::new("water/LauncherTransition.held.frag").with_colors(colors),
        drops_pass: fx_with!(ShaderItem::new("water/LauncherTransition.drops.frag").blending(false), "gap" => 15.0_f32, "speed" => 170.0_f32, "tubeWidth" => 10.0_f32),
        drops_tex: None,
        stream: fx_with!(ShaderItem::new("water/LauncherTransition.stream.frag").with_colors(colors), "gap" => 15.0_f32, "speed" => 170.0_f32, "tubeWidth" => 10.0_f32),
    };
    Launcher::new(LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock), rect, radius, body)
}

impl LauncherBody for WaterLauncher {
    fn render(&mut self, frame: &mut Frame, stage: &LauncherStage, panel: Option<&Texture>, pr: Rect, radius: f32) {
        let reach = (pr.w as f64).hypot(pr.h as f64) / 2.0;
        if pr.w <= 0.0 || pr.h <= 0.0 || reach <= 0.0 {
            return;
        }
        let ((enter, leave, t), (span, ease)) = ((stage.enter, stage.leave, stage.clock.sim_time as f32), (LauncherStage::span, LauncherStage::ease));
        let grow = if leave > 0.0 { 1.0 - ease(span(leave, 0.25, 0.75)) } else { ease(span(enter, 0.36, 0.75)) };
        let flow = if leave > 0.0 { 1.0 - span(leave, 0.0, 0.3) } else { ease(span(enter, 0.7, 1.0)) };
        let settle = if leave > 0.0 { 1.0 - ease(span(leave, 0.0, 0.35)) } else { ease(span(enter, 0.62, 1.0)) };
        let (full, center) = (Rect::new(0.0, 0.0, frame.size.0, frame.size.1), pr.center());

        let start_r = (reach * 3.4).max(22.0);
        let (arrive, arr_s) = ((start_r / 22.0).ln() / 0.2, span(enter, 0.0, 0.46));
        self.arriving.visible = leave == 0.0 && enter < 0.7;
        let arr_span = (((0.5 * arr_s + 0.5 * smooth_curve(arr_s)) * arrive) as f32, (5.0 * (1.0 - smooth_curve(span(enter, 0.4, 0.68)))) as f32);
        prepare_whip(&mut self.arriving, full, t, center, Some(start_r as f32), arr_span);

        let dep_head = span(leave, 0.55, 1.0).powf(1.7) * (arrive + 5.0);
        self.departing.visible = leave > 0.55;
        prepare_whip(&mut self.departing, full, t, center, None, (dep_head as f32, dep_head.min(5.0) as f32));

        let sheet_rect = Rect::new(pr.x - PAD, pr.y - PAD, pr.w + 2.0 * PAD, pr.h + 2.0 * PAD);
        self.sheet.visible = stage.capturing() && panel.is_some() && grow > 0.0;
        fx_set!(self.sheet.set_source(panel).set_box(sheet_rect), "time" => t, "rect" => sheet_rect, "panel" => pr, "radius" => radius, "grow" => grow as f32, "settle" => settle as f32);

        let flowing = flow > 0.0;
        (self.held.visible, self.stream.visible) = (flowing, flowing);
        if flowing {
            for (pass, tex, out, (tw, th), margin, sampler) in [
                (&mut self.motes_pass, &mut self.motes_tex, &mut self.held, (31u32, 2u32), HELD_MARGIN, "motes"),
                (&mut self.drops_pass, &mut self.drops_tex, &mut self.stream, (36u32, 2u32), STREAM_MARGIN, "dropTable"),
            ] {
                let target = tex.get_or_insert_with(|| frame.gpu.layer_f32(tw, th));
                fx_set!(pass.set_rect(0.0, 0.0, tw as f32, th as f32), "time" => t, "panel" => pr, "radius" => radius, "flow" => flow as f32);
                frame.draw_into(target, (tw as f32, th as f32), &mut [pass]);
                let r = Rect::new(pr.x - margin, pr.y - margin, pr.w + 2.0 * margin, pr.h + 2.0 * margin);
                fx_set!(out.set_box(r).set_texture(sampler, target, false), "time" => t, "rect" => r, "panel" => pr, "radius" => radius, "flow" => flow as f32);
            }
        }
        frame.draw(&mut [&mut self.arriving, &mut self.departing, &mut self.sheet, &mut self.held, &mut self.stream]);
    }
}

// ── Wallpaper transition ──

const SPREAD_TIME: f64 = 1.5;
const CALM_TIME: f64 = 0.6;

struct WaterWallpaper {
    outgoing: Texture,
    incoming: Rc<Texture>,
    item: ShaderItem,
}

pub fn wallpaper_transition(p: &Palette, _width: f32, _height: f32, outgoing: Texture, incoming: &Rc<Texture>, clock: EffectClock) -> impl Effect + use<> {
    let item = fx_with!(ShaderItem::new("water/WallpaperTransition.frag"), "cLight" => p.text, "cDark" => mix(p.crust, p.accent, 0.3), "cWater" => mid(p));
    Wallpaper::new(SPREAD_TIME + CALM_TIME, clock, WaterWallpaper { outgoing, incoming: Rc::clone(incoming), item })
}

impl WallpaperBody for WaterWallpaper {
    fn render(&mut self, frame: &mut Frame, stage: &WallpaperStage) {
        let (width, height) = frame.size;
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let ((w, h), clock) = ((width as f64, height as f64), stage.clock.clock);
        let (sweep, calm_phase) = ((clock / SPREAD_TIME).min(1.0), ((clock - SPREAD_TIME) / CALM_TIME).clamp(0.0, 1.0));
        let reach = (w * 0.5).hypot(h * 0.55) + 120.0;
        let ring = (1.0 - (1.0 - sweep).powf(1.6)) * reach;
        let calm = calm_phase.max(if sweep > 0.85 { (sweep - 0.85) / 0.6 } else { 0.0 });
        fx_set!(self.item.set_texture("outgoingTex", &self.outgoing, true).set_texture("incomingTex", &self.incoming, true).set_rect(0.0, 0.0, width, height),
            "resolution" => (width, height), "center" => ((w * 0.5) as f32, (h * 0.55) as f32),
            "ring" => ring as f32, "strength" => (21.0 * (1.0 - 0.5 * sweep)) as f32, "calm" => calm as f32, "age" => (sweep * SPREAD_TIME) as f32);
        frame.draw(&mut [&mut self.item]);
    }
}
