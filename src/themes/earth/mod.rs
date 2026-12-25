//! Earth theme effects: carved stone clock face, rolling stone knob, rock-chip and dust
//! interactions, stone-slab launcher transition with hovering boulders, and log-polar
//! shattering wallpaper transition.
use std::{f64::consts::PI, rc::Rc};

use crate::themes::fx::{
    Look, Rect, Shader,
    clock::EffectClock,
    gpu::{Sampler, Texture},
    knob::{Hand, KnobEffect, SimpleKnob, Thumb},
    particles::{Particle, Particles, Spawn},
    random, rnd,
    shader::{mix, params, shaders},
    stage::{Hands, LauncherBody, LauncherStage, Owed, ParticlesOnly, WallpaperBody, WallpaperStage, switch_thumb},
    target::{Frame, InteractionEffect},
};

shaders! {
    // The slab's stone and the stones round it, then the broken wallpaper's cracks and dust.
    colors(theme) {
        stone_light = mix(theme.subtext1, theme.peach, 0.2);
        stone_mid = mix(mix(theme.surface2, theme.subtext0, 0.42), theme.peach, 0.12);
        stone_dark = mix(theme.surface1, theme.peach, 0.12);
        stone_edge = mix(theme.crust, theme.peach, 0.1);
        crevice = mix(theme.crust, theme.peach, 0.15);
        lip = mix(theme.text, theme.peach, 0.3);
        dust_light = mix(theme.subtext1, theme.peach, 0.3);
        dust_shade = mix(theme.subtext0, theme.peach, 0.45);
    }

    Clock: Hands = "Clock.frag" {}
    Knob: Thumb = "Knob.frag" {}
    /// Chips of stone, dust and grit.
    Bit[many]: Particle = "Bits.frag" {}

    /// The panel as a slab, broken into `columns` by `rows` stones `chunk` px wide.
    Slab = "Slab.frag" {
        source: Sampler,
        chunk: f32,
        columns: f32,
        rows: f32,
        /// How far it is from its place.
        offset: (f32, f32),
        /// How far the cracks run, and how far the stones have fallen, 0 to 1.
        cracks: f32,
        crumble: f32,
    }
    Ground = "Ground.frag" {
        crack_len: f32,
        crack_open: f32,
        /// How long ago the chips flew, below 0 if they have not.
        burst: f32,
        dust: f32,
    }
    Band: Floating = "Floating.glsl" "Band.frag" {}
    FarStone: Floating = "Floating.glsl" "FarStone.frag" {}
    Boulder: Floating = "Floating.glsl" "Boulder.frag" {}
    Mote: Floating = "Floating.glsl" "Mote.frag" {}

    Cells = "Shatter.glsl" "Cells.frag" {}
    Chips = "Shatter.glsl" "Chips.frag" { source: Sampler }
    Rank = "Shatter.glsl" "Cells.glsl" "Rank.frag" { cells: Sampler }
    Order = "Order.frag" { ranks: Sampler }
    Map = "Shatter.glsl" "Cells.glsl" "Map.frag" { cells: Sampler, cracks: bool }
    Standing = "Shatter.glsl" "Cells.glsl" "Standing.frag" { source: Sampler, cells: Sampler, cell_map: Sampler, crack_map: Sampler }
    Dust = "Shatter.glsl" "Cells.glsl" "Dust.frag" { cells: Sampler }
    Shard = "Shatter.glsl" "Cells.glsl" "Shard.frag" {
        source: Sampler,
        cells: Sampler,
        cell_map: Sampler,
        crack_map: Sampler,
        order: Sampler,
    }
    Chip = "Shatter.glsl" "Chip.frag" { chips: Sampler }
    Crater = "Shatter.glsl" "Crater.frag" {}
}

params! {
    /// How far what hovers round the open launcher has risen, and how far dropped again.
    Floating { lift: f32, fall: f32 }
}

pub fn knob(hand: &Hand) -> impl KnobEffect + use<> {
    let bounds = |h: &Hand| {
        // Its stones stand along the track behind it.
        let r = if h.slides() { h.travel + h.size / 2.0 + 3.0 } else { h.size };
        Rect::new(h.size / 2.0 - r.max(h.size), -h.size * 0.5, r.max(h.size) + h.size, h.size * 2.0)
    };
    SimpleKnob::new::<Knob>(hand, bounds).dims_over(0.15)
}

// ── Interactions ──

const CHIP: f64 = 0.0;
const DUST: f64 = 1.0;
const GRIT: f64 = 2.0;

#[derive(Default)]
struct EarthOwed {
    chip: Owed,
    dust: Owed,
}

impl ParticlesOnly<Bit, EarthOwed> {
    fn chip(&mut self, x: f64, y: f64, vx: f64, vy: f64, floor: f64) {
        self.bits
            .emit(CHIP, Spawn::at(x, y, rnd(0.55, 0.85), rnd(8.0, 12.0).round()).vel(vx, vy).floor(floor).spin(rnd(0.0, 360.0), rnd(-600.0, 600.0)).z(1.0));
    }
    fn pebble(&mut self, x: f64, y: f64, vx: f64, vy: f64, floor: f64) {
        let p = Spawn::at(x, y, rnd(0.8, 0.95), rnd(13.0, 16.0).round()).vel(vx, vy).floor(floor).bounce(0.45).spin(rnd(0.0, 360.0), rnd(-320.0, 320.0)).z(2.0);
        self.bits.emit(CHIP, p);
    }
    fn grit(&mut self, x: f64, y: f64, vx: f64, vy: f64, floor: f64) {
        self.bits.emit(GRIT, Spawn::at(x, y, rnd(0.4, 0.65), rnd(5.0, 7.0).round()).vel(vx, vy).floor(floor).drag(0.8).z(1.0));
    }
    fn puff(&mut self, x: f64, y: f64, vx: f64, size: f64) {
        self.bits.emit(DUST, Spawn::at(x, y, rnd(0.4, 0.6), size).vel(vx, -rnd(10.0, 30.0)).drag(5.0).gravity(-20.0));
    }
}

impl InteractionEffect for ParticlesOnly<Bit, EarthOwed> {
    fn slide(&mut self, at: (f32, f32), dx: f32) {
        let ((x, y, dx), back) = ((at.0 as f64, at.1 as f64, dx as f64), if dx > 0.0 { -1.0 } else { 1.0 });
        for _ in 0..self.state.chip.drain(dx.abs(), 40.0, 9.0) {
            self.chip(x + back * rnd(2.0, 7.0), y + rnd(0.0, 3.0), back * rnd(50.0, 170.0), -rnd(140.0, 300.0), y + 9.0);
        }
        if self.state.dust.trigger(dx.abs(), 24.0) {
            self.puff(x + back * 6.0, y + 5.0, back * rnd(20.0, 50.0), 18.0);
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        let (x, y) = (at.0 as f64, at.1 as f64);
        self.puff(x - 7.0, y + 5.0, -35.0, 16.0);
        self.puff(x + 7.0, y + 5.0, 35.0, 16.0);
        self.chip(x, y, rnd(-50.0, 50.0), -rnd(90.0, 140.0), y + 9.0);
        self.grit(x - 3.0, y, -rnd(30.0, 80.0), -rnd(80.0, 140.0), y + 9.0);
        self.grit(x + 3.0, y, rnd(30.0, 80.0), -rnd(80.0, 140.0), y + 9.0);
    }

    fn pick(&mut self, area: Rect, at: (f32, f32)) {
        let ((cx, cy), floor, side) = ((at.0 as f64, at.1 as f64), (area.y + area.h) as f64 + 6.0, if random() < 0.5 { -1.0 } else { 1.0 });
        self.puff(cx, cy, 0.0, 26.0);
        self.pebble(cx + side * 3.0, cy, side * rnd(30.0, 90.0), -rnd(300.0, 360.0), floor);
        self.pebble(cx - side * 3.0, cy, -side * rnd(60.0, 130.0), -rnd(220.0, 280.0), floor);
        for i in 0..5 {
            let s = if i % 2 == 1 { side } else { -side };
            self.chip(cx + rnd(-6.0, 6.0), cy, s * rnd(70.0, 200.0), -rnd(160.0, 320.0), floor);
        }
        for _ in 0..8 {
            self.grit(cx + rnd(-5.0, 5.0), cy, rnd(-240.0, 240.0), -rnd(120.0, 380.0), floor);
        }
        self.puff(cx - 14.0, floor - 6.0, -35.0, 18.0);
        self.puff(cx + 14.0, floor - 6.0, 35.0, 18.0);
    }

    fn toggle(&mut self, area: Rect, on: bool) {
        let ((x, cy), floor) = (switch_thumb(area, on), (area.y + area.h) as f64 + 6.0);
        if on {
            self.pebble(x, cy, rnd(20.0, 90.0), -rnd(260.0, 320.0), floor);
            for _ in 0..3 {
                self.chip(x, cy, rnd(-40.0, 160.0), -rnd(180.0, 300.0), floor);
            }
            for _ in 0..5 {
                self.grit(x, cy, rnd(-80.0, 200.0), -rnd(120.0, 320.0), floor);
            }
        } else {
            self.puff(x - 5.0, floor - 6.0, -30.0, 18.0);
            self.puff(x + 5.0, floor - 6.0, 30.0, 18.0);
        }
    }
}

pub fn interactions(look: Look, clock: EffectClock) -> impl InteractionEffect {
    ParticlesOnly::<Bit, EarthOwed>::new(look, Particles::new(Bit {}, clock).with_gravity(900.0))
}

// ── Launcher transition ──

const ENTER_TIME: f64 = 1.02;
const EXIT_TIME: f64 = 0.66;
const TAIL_TIME: f64 = 0.25;
const PAD: f64 = 30.0;
const BURST_AT: f64 = 0.08;
const CHUNK: f32 = 64.0;
const CRUMBS: i32 = 2 * 42;

fn back_out(x: f64) -> f64 {
    let xm1 = x - 1.0;
    1.0 + 2.25 * xm1.powi(3) + 1.25 * xm1.powi(2)
}

struct EarthLauncher {
    burst: f64,
}

impl LauncherBody for EarthLauncher {
    fn advance(&mut self, real_dt: f64, stage: &mut LauncherStage, _rect: Rect) {
        if let Some(dt) = stage.advance(real_dt)
            && stage.active
            && stage.leave == 0.0
            && stage.enter >= BURST_AT
        {
            self.burst = if self.burst < 0.0 { 0.0 } else { self.burst + dt };
        }
    }

    fn render(&mut self, frame: &Frame, stage: &LauncherStage, panel: Option<&Texture>, pr: Rect) {
        let ((enter, leave), span) = ((stage.enter, stage.leave), LauncherStage::span);
        let (ground, depth) = (pr.y as f64 + pr.h as f64, pr.h as f64 + 24.0);
        // Strike the ground, lift a solid slab, then let the fault travel through it.
        let lift_s = back_out(span(enter, 0.055, 0.31));
        let rise = (1.0 - lift_s * (1.0 - span(leave, 0.32, 0.90).powi(2))) * depth;
        let cracks = span(enter, 0.22, 0.36) * (1.0 - span(leave, 0.38, 0.57));
        let crumble = span(enter, 0.21, 0.98) * (1.0 - span(leave, 0.0, 0.41));
        let jolt_s = span(enter, 0.18, 0.32);
        let jolt = 3.0 * (jolt_s * PI * 3.0).sin() * (1.0 - jolt_s);
        let crack_open =
            if leave > 0.0 { span(leave, 0.15, 0.3).min(1.0 - span(leave, 0.88, 1.0)) } else { span(enter, 0.0, 0.1).min(1.0 - span(enter, 0.48, 0.75)) };
        let crack_len = (pr.w as f64 / 2.0 + 40.0) * if leave > 0.0 { 1.0 } else { span(enter, 0.0, 0.14) };
        let (lift, fall) = (span(enter, 0.25, 0.94), span(leave, 0.0, 0.55));
        let dust = if leave > 0.0 { span(leave, 0.22, 1.0) } else { span(enter, 0.08, 1.0) };

        if let Some(panel) = panel.filter(|_| stage.capturing()) {
            let top = ground.min(pr.y as f64 + rise - PAD);
            let area = Rect::new((pr.x as f64 - PAD) as f32, top as f32, (pr.w as f64 + 2.0 * PAD) as f32, (ground + 1.0 - top) as f32);
            // With a ring of stones outside the slab, which overlap its edges.
            let stones = |length: f32| (length / CHUNK).ceil() + 2.0;
            let (columns, rows) = (stones(pr.w), stones(pr.h));
            let slab = Slab {
                source: panel.smooth(),
                chunk: CHUNK,
                columns,
                rows,
                offset: (jolt as f32, rise as f32),
                cracks: cracks as f32,
                crumble: crumble as f32,
            };
            frame.draw_mesh(slab.at(area), 4, 1 + (columns * rows) as i32 + CRUMBS);
        }
        if stage.capturing() || dust < 1.0 {
            let burst = if leave > 0.0 { -1.0 } else { self.burst as f32 };
            let line = Ground { crack_len: crack_len as f32, crack_open: crack_open as f32, burst, dust: dust as f32 };
            frame.draw_mesh(line.at(Rect::new(pr.x - 260.0, ground as f32 - 170.0, pr.w + 520.0, 250.0)), 4, 1 + 14);
        }
        if lift > 0.0 && fall < 1.0 {
            let (floating, area) = (Floating { lift: lift as f32, fall: fall as f32 }, pr.grown(240.0));
            // Ribbons of 48 segments.
            frame.draw_mesh(Band {}.with(floating, area), 2 * (48 + 1), 2);
            frame.draw_mesh(FarStone {}.with(floating, area), 4, 14);
            frame.draw_mesh(Boulder {}.with(floating, area), 4, 7);
            frame.draw_mesh(Mote {}.with(floating, area), 4, 26);
        }
    }
}

pub fn launcher_transition(_: Rect, _: f32, clock: EffectClock) -> (LauncherStage, impl LauncherBody) {
    (LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock), EarthLauncher { burst: -1.0 })
}

// ── Wallpaper transition ──

const WALLPAPER_DURATION: f64 = 2.4;
/// Cells along a ray and round the impact, and the pixels to a chip: Shatter.glsl's KX, N and CHIP_G.
const KX: u32 = 32;
const N: u32 = 30;
const CHIP_G: f32 = 64.0;
/// Texels for each cell and each chip: Shatter.glsl's CELL and CHIP.
const TEXELS: u32 = 3;

/// How the wallpaper breaks, for a frame of `size`. The shaders say what each holds.
struct Tables {
    size: (f32, f32),
    cells: Texture,
    chips: Texture,
    order: Texture,
    cell_map: Texture,
    crack_map: Texture,
}

impl Tables {
    fn new(frame: &Frame, outgoing: &Texture, (width, height): (u32, u32)) -> Tables {
        let (gpu, chips) = (frame.gpu, |length: f32| (length / CHIP_G).ceil() as u32 + 4);
        let tables = Tables {
            size: frame.size,
            cells: gpu.layer_f32(KX * TEXELS, N),
            chips: gpu.layer_f32(chips(frame.size.0) * TEXELS, chips(frame.size.1)),
            order: gpu.layer_f32(KX * N, 1),
            cell_map: gpu.layer(width, height, true),
            crack_map: gpu.layer(width, height, true),
        };
        let (cells, ranks) = (tables.cells.nearest(), gpu.layer_f32(KX * N, 1));
        frame.fill(&tables.cells, Cells {});
        frame.fill(&tables.chips, Chips { source: outgoing.smooth() });
        frame.fill(&ranks, Rank { cells });
        frame.fill(&tables.order, Order { ranks: ranks.nearest() });
        frame.fill(&tables.cell_map, Map { cells, cracks: false });
        frame.fill(&tables.crack_map, Map { cells, cracks: true });
        tables
    }
}

struct EarthWallpaper {
    outgoing: Texture,
    tables: Option<Tables>,
}

impl WallpaperBody for EarthWallpaper {
    fn render(&mut self, frame: &Frame, stage: &WallpaperStage) {
        let ((w, h), elapsed) = (frame.size, stage.clock.clock);
        let pixels = |length: f32| (length * frame.scale).round().max(1.0) as u32;
        let physical = (pixels(w), pixels(h));
        let tables = match self.tables.take().filter(|t| t.size == frame.size && (t.cell_map.width, t.cell_map.height) == physical) {
            Some(tables) => tables,
            None => Tables::new(frame, &self.outgoing, physical),
        };
        let t = self.tables.insert(tables);
        let (full, shards) = (Rect::new(0.0, 0.0, w, h), (KX * N) as i32);
        let (source, cells, cell_map, crack_map) = (self.outgoing.smooth(), t.cells.nearest(), t.cell_map.nearest(), t.crack_map.smooth());
        frame.draw(Standing { source, cells, cell_map, crack_map }.at(full));
        frame.draw_mesh(Dust { cells }.at(full), 4, shards);
        frame.draw_mesh(Shard { source, cells, cell_map, crack_map, order: t.order.nearest() }.at(full), 4, shards);
        if elapsed < 1.6 {
            frame.draw_mesh(Chip { chips: t.chips.nearest() }.at(full), 4, (t.chips.width / TEXELS * t.chips.height) as i32);
        }
        if elapsed < 0.9 {
            frame.draw(Crater {}.at(Rect::new(w * 0.5 - 152.0, h * 0.56 - 176.0, 304.0, 328.0)));
        }
    }
}

pub fn wallpaper_transition(_: (f32, f32), outgoing: Texture, _: &Rc<Texture>, clock: EffectClock) -> (WallpaperStage, impl WallpaperBody + use<>) {
    (WallpaperStage::new(WALLPAPER_DURATION, clock), EarthWallpaper { outgoing, tables: None })
}
