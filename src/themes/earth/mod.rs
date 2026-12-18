//! Earth theme effects: carved stone clock face, rolling stone knob, rock-chip and dust
//! interactions, stone-slab launcher transition with hovering boulders, and log-polar
//! shattering wallpaper transition.
use std::{f64::consts::PI, rc::Rc};

use crate::{
    fx_set, fx_with,
    themes::fx::{
        clock::EffectClock,
        gpu::Texture,
        item::{Rect, ShaderItem},
        knob::{Hand, KnobEffect, KnobTrail, SimpleKnob},
        palette::{Color, Palette, mix},
        particles::{Particles, Spawn},
        random, rnd,
        stage::{Face, Launcher, LauncherBody, LauncherStage, Owed, ParticlesOnly, Wallpaper, WallpaperBody, WallpaperStage, switch_thumb},
        target::{Effect, Frame, InteractionEffect, LauncherEffect},
    },
};

fn tone(color: Color, t: &Palette, warmth: f32) -> Color {
    mix(color, t.peach, warmth)
}

// ── Clock face & Knob ──

pub fn clock_face(p: &Palette, x: f32, y: f32, size: f32) -> Face {
    Face::new(
        "earth/Clock.frag",
        [
            ("cStone", p.card),
            ("cStoneLight", p.surface2),
            ("cRock", p.overlay),
            ("cLight", p.subtext_bright),
            ("cShade", p.crust),
            ("cWarm", p.peach),
            ("cJade", p.accent),
            ("cGlint", p.text),
            ("cGold", p.yellow),
        ],
        x,
        y,
        size,
    )
}

pub fn knob(p: &Palette, hand: &Hand) -> impl KnobEffect + use<> {
    SimpleKnob::new(
        "earth/Knob.frag",
        [("cStone", p.overlay), ("cLight", p.subtext_bright), ("cShade", p.crust), ("cJade", p.accent), ("cGlint", p.text)],
        hand,
        false,
        Some(0.15),
        KnobTrail::None,
        0.5,
        |h| (Rect::new(0.0, 0.0, h.size, h.size), None, None),
    )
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

impl ParticlesOnly<EarthOwed> {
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

impl InteractionEffect for ParticlesOnly<EarthOwed> {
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

pub fn interactions(p: &Palette, clock: EffectClock) -> impl InteractionEffect + use<> {
    let props =
        vec![("cStone", mix(p.overlay, p.subtext, 0.4).into()), ("cLight", p.subtext_bright.into()), ("cShade", p.crust.into()), ("cDust", p.peach.into())];
    ParticlesOnly::<EarthOwed>::new(Particles::new("earth/Interactions.frag", props, clock).with_gravity(900.0))
}

// ── Launcher transition ──

const ENTER_TIME: f64 = 1.02;
const EXIT_TIME: f64 = 0.66;
const TAIL_TIME: f64 = 0.25;
const PAD: f64 = 30.0;
const BURST_AT: f64 = 0.08;
const BOULDERS_MARGIN: f32 = 240.0;
const CHUNK: f32 = 64.0;
const CRUMBS: u32 = 2 * 42;
const GROUND_ROWS: u32 = 4 * (1 + 14);
const BOULDER_PASSES: [(&str, f32, u32); 3] =
    [("earth/Boulders.frag", 0.0, 2 * (48 + 3) + 4 * 14), ("earth/Boulders.rock.frag", 1.0, 4 * 7), ("earth/Boulders.frag", 2.0, 4 * 26)];

fn back_out(x: f64) -> f64 {
    let xm1 = x - 1.0;
    1.0 + 2.25 * xm1.powi(3) + 1.25 * xm1.powi(2)
}

struct EarthLauncher {
    burst: f64,
    slab: ShaderItem,
    ground_band: ShaderItem,
    boulders: [ShaderItem; 3],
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

    fn render(&mut self, frame: &mut Frame, stage: &LauncherStage, panel: Option<&Texture>, pr: Rect, radius: f32) {
        let ((enter, leave), span) = ((stage.enter, stage.leave), LauncherStage::span);
        if pr.w <= 0.0 || pr.h <= 0.0 {
            frame.draw(&mut []);
            return;
        }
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

        let capturing = stage.capturing();
        let slab_y = ground.min(pr.y as f64 + rise - PAD);
        let slab_rect = Rect::new((pr.x as f64 - PAD) as f32, slab_y as f32, (pr.w as f64 + 2.0 * PAD) as f32, (ground + 1.0 - slab_y) as f32);
        // One strip per stone, plus the panel and the small chips. Include a ring of
        // cells outside the slab for stones that overlap its edges.
        let columns = (pr.w / CHUNK).ceil() as u32 + 2;
        let count = columns * ((pr.h / CHUNK).ceil() as u32 + 2);
        let rows = 4 * (1 + count + CRUMBS);
        self.slab.grid(1, rows - 1);
        self.slab.visible = capturing && panel.is_some();
        fx_set!(self.slab.set_source(panel).set_box(slab_rect),
            "rect" => slab_rect, "panel" => pr, "radius" => radius, "ground" => ground as f32,
            "columns" => columns as f32, "count" => count as f32, "rows" => rows as f32,
            "offset" => (jolt as f32, rise as f32), "cracks" => cracks as f32, "crumble" => crumble as f32);

        let g_rect = Rect::new(pr.x - 260.0, ground as f32 - 170.0, pr.w + 520.0, 250.0);
        self.ground_band.visible = capturing || dust < 1.0;
        fx_set!(self.ground_band.set_box(g_rect),
            "rect" => g_rect, "origin" => (pr.x + pr.w / 2.0, ground as f32), "crackLen" => crack_len as f32,
            "crackOpen" => crack_open as f32, "burst" => if leave > 0.0 { -1.0 } else { self.burst as f32 },
            "dust" => dust as f32, "spread" => pr.w / 2.0);

        let b_rect = Rect::new(pr.x - BOULDERS_MARGIN, pr.y - BOULDERS_MARGIN, pr.w + 2.0 * BOULDERS_MARGIN, pr.h + 2.0 * BOULDERS_MARGIN);
        let boulders_visible = lift > 0.0 && fall < 1.0;
        for item in &mut self.boulders {
            item.visible = boulders_visible;
            if boulders_visible {
                fx_set!(item.set_box(b_rect), "time" => stage.clock.sim_time as f32, "rect" => b_rect, "panel" => pr,
                    "ground" => ground as f32, "lift" => lift as f32, "fall" => fall as f32);
            }
        }
        let [far, rocks, motes] = &mut self.boulders;
        frame.draw(&mut [&mut self.slab, &mut self.ground_band, far, rocks, motes]);
    }
}

pub fn launcher_transition(t: &Palette, rect: Rect, radius: f32, clock: EffectClock) -> impl LauncherEffect + use<> {
    let (slab_light, slab_mid) = (tone(t.subtext_bright, t, 0.2), mix(mix(t.surface2, t.subtext, 0.42), t.peach, 0.12));
    let slab_colors = [("cLight", slab_light), ("cMid", slab_mid), ("cDark", tone(t.card_hover, t, 0.12)), ("cEdge", tone(t.crust, t, 0.1))];
    let ground_colors = [("cDust", mix(slab_mid, slab_light, 0.55)), ("cDustShade", slab_mid), ("cRock", slab_mid), ("cDark", tone(t.bg, t, 0.1))];
    let slab = ShaderItem::new("earth/LauncherTransition.frag").with("chunk", CHUNK).with_colors(slab_colors);
    let ground_band =
        ShaderItem::new("earth/LauncherTransition.ground.frag").grid_size(1, GROUND_ROWS - 1).with("rows", GROUND_ROWS as f32).with_colors(ground_colors);
    let boulders = BOULDER_PASSES
        .map(|(shader, kind, rows)| ShaderItem::new(shader).grid_size(1, rows - 1).with("kind", kind).with("rows", rows as f32).with_colors(slab_colors));
    Launcher::new(LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock), rect, radius, EarthLauncher { burst: -1.0, slab, ground_band, boulders })
}

// ── Wallpaper transition ──

const WALLPAPER_DURATION: f64 = 2.4;
const KX: u32 = 32;
const N: u32 = 30;
const CELL: u32 = 3;
const CELL_COUNT: u32 = KX * N;
const CHIP_G: f64 = 64.0;
const CHIP_TEXELS: u32 = 3;

struct Tables {
    logical: (f32, f32),
    chip_grid: (u32, u32),
    cells: Texture,
    chips: Texture,
    order: Texture,
    cell_map: Texture,
    crack_map: Texture,
}

struct EarthWallpaper {
    outgoing: Texture,
    tables: Option<Tables>,
    cells_pass: ShaderItem,
    chips_pass: ShaderItem,
    order_pass: ShaderItem,
    map_pass: ShaderItem,
    standing: ShaderItem,
    dust: ShaderItem,
    shard: ShaderItem,
    chip: ShaderItem,
    crater: ShaderItem,
}

impl EarthWallpaper {
    fn ensure_tables(&mut self, frame: &mut Frame, center: (f32, f32), reach: f32) {
        let (w, h) = frame.size;
        let (pw, ph) = ((w * frame.scale).round().max(1.0) as u32, (h * frame.scale).round().max(1.0) as u32);
        if self.tables.as_ref().is_some_and(|t| t.logical == (w, h) && (t.cell_map.width, t.cell_map.height) == (pw, ph)) {
            return;
        }
        let chip_grid = ((w as f64 / CHIP_G).ceil().max(0.0) as u32 + 4, (h as f64 / CHIP_G).ceil().max(0.0) as u32 + 4);
        self.chip.grid(1, 3 * chip_grid.0 * chip_grid.1 - 1);
        let gpu = frame.gpu;

        let (cells_w, cells_h) = (KX * CELL, N);
        let cells = gpu.layer_f32(cells_w, cells_h);
        fx_set!(self.cells_pass.set_rect(0.0, 0.0, cells_w as f32, cells_h as f32), "center" => center, "reach" => reach);
        frame.draw_into(&cells, (cells_w as f32, cells_h as f32), &mut [&mut self.cells_pass]);

        let (chips_w, chips_h) = (chip_grid.0 * CHIP_TEXELS, chip_grid.1);
        let chips = gpu.layer_f32(chips_w, chips_h);
        fx_set!(self.chips_pass.set_texture("source", &self.outgoing, true).set_rect(0.0, 0.0, chips_w as f32, chips_h as f32),
            "resolution" => (w, h), "center" => center, "reach" => reach, "grid" => (chip_grid.0 as f32, chip_grid.1 as f32));
        frame.draw_into(&chips, (chips_w as f32, chips_h as f32), &mut [&mut self.chips_pass]);

        let rank = gpu.layer_f32(CELL_COUNT, 1);
        self.order_pass.set_texture("cells", &cells, false).set_texture("ranks", &cells, false).set_rect(0.0, 0.0, CELL_COUNT as f32, 1.0).set("which", 0.0f32);
        frame.draw_into(&rank, (CELL_COUNT as f32, 1.0), &mut [&mut self.order_pass]);

        let order = gpu.layer_f32(CELL_COUNT, 1);
        self.order_pass.set_texture("cells", &cells, false).set_texture("ranks", &rank, false).set("which", 1.0f32);
        frame.draw_into(&order, (CELL_COUNT as f32, 1.0), &mut [&mut self.order_pass]);

        let cell_map = gpu.layer(pw, ph, true);
        fx_set!(self.map_pass.set_texture("cells", &cells, false).set_rect(0.0, 0.0, w, h), "resolution" => (w, h), "center" => center, "reach" => reach, "which" => 0.0f32);
        frame.draw_into(&cell_map, (w, h), &mut [&mut self.map_pass]);

        let crack_map = gpu.layer(pw, ph, true);
        self.map_pass.set("which", 1.0f32);
        frame.draw_into(&crack_map, (w, h), &mut [&mut self.map_pass]);

        self.tables = Some(Tables { logical: (w, h), chip_grid, cells, chips, order, cell_map, crack_map });
    }
}

impl WallpaperBody for EarthWallpaper {
    fn render(&mut self, frame: &mut Frame, stage: &WallpaperStage) {
        let ((w, h), elapsed) = (frame.size, stage.clock.clock);
        let (cx, cy) = (w as f64 * 0.5, h as f64 * 0.56);
        let (center, reach, time) = ((cx as f32, cy as f32), cx.hypot(cy).max(1.0) as f32, elapsed as f32);
        self.ensure_tables(frame, center, reach);
        let Some(tables) = &self.tables else { return };

        for item in [&mut self.standing, &mut self.shard] {
            fx_set!(item.set_texture("source", &self.outgoing, true).set_texture("cells", &tables.cells, false)
                .set_texture("cellMap", &tables.cell_map, false).set_texture("crackMap", &tables.crack_map, true).set_rect(0.0, 0.0, w, h),
                "resolution" => (w, h), "center" => center, "time" => time);
        }
        self.shard.set_texture("order", &tables.order, false);
        fx_set!(self.dust.set_texture("cells", &tables.cells, false).set_rect(0.0, 0.0, w, h), "center" => center, "time" => time);

        self.chip.visible = elapsed < 1.6;
        if self.chip.visible {
            fx_set!(self.chip.set_texture("chips", &tables.chips, false).set_rect(0.0, 0.0, w, h),
                "time" => time, "slots" => (tables.chip_grid.0 * tables.chip_grid.1) as f32, "chipGrid" => (tables.chip_grid.0 as f32, tables.chip_grid.1 as f32));
        }

        let crater_rect = Rect::new((cx - 152.0) as f32, (cy - 176.0) as f32, 304.0, 328.0);
        self.crater.visible = elapsed < 0.9;
        if self.crater.visible {
            fx_set!(self.crater.set_box(crater_rect), "rect" => crater_rect, "center" => center, "time" => time);
        }
        frame.draw(&mut [&mut self.standing, &mut self.dust, &mut self.shard, &mut self.chip, &mut self.crater]);
    }
}

pub fn wallpaper_transition(t: &Palette, _width: f32, _height: f32, outgoing: Texture, _incoming: &Rc<Texture>, clock: EffectClock) -> impl Effect + use<> {
    let (c_crack, c_lip, c_dust, c_dust_shade) = (tone(t.crust, t, 0.15), tone(t.text, t, 0.3), tone(t.subtext_bright, t, 0.3), tone(t.subtext, t, 0.45));
    Wallpaper::new(
        WALLPAPER_DURATION,
        clock,
        EarthWallpaper {
            outgoing,
            tables: None,
            cells_pass: ShaderItem::new("earth/WallpaperTransition.cells.frag").blending(false),
            chips_pass: ShaderItem::new("earth/WallpaperTransition.chips.frag").blending(false),
            order_pass: ShaderItem::new("earth/WallpaperTransition.order.frag").blending(false),
            map_pass: ShaderItem::new("earth/WallpaperTransition.map.frag").blending(false),
            standing: fx_with!(ShaderItem::new("earth/WallpaperTransition.frag"), "cCrack" => c_crack, "cLip" => c_lip),
            dust: fx_with!(ShaderItem::new("earth/WallpaperTransition.dust.frag").grid_size(1, 3 * CELL_COUNT - 1),
                "kind" => 0.0f32, "slots" => CELL_COUNT as f32, "cDust" => c_dust, "cDustShade" => c_dust_shade),
            shard: fx_with!(ShaderItem::new("earth/WallpaperTransition.shard.frag").grid_size(1, 3 * CELL_COUNT - 1),
                "kind" => 1.0f32, "slots" => CELL_COUNT as f32, "cCrack" => c_crack, "cLip" => c_lip),
            chip: fx_with!(ShaderItem::new("earth/WallpaperTransition.chip.frag"), "kind" => 2.0f32, "cCrack" => c_crack),
            crater: fx_with!(ShaderItem::new("earth/WallpaperTransition.crater.frag"), "cDust" => c_dust, "cDustShade" => c_dust_shade),
        },
    )
}
