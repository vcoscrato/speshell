//! earth/WallpaperTransition.qml on common/WallpaperStage.qml: a blow strikes the old
//! wallpaper just below the middle; cracks race out from it and branch, and the shards
//! break loose one by one, small rubble first and broad slabs last, dropping away in
//! dust while chips are flung from the cracks and a crater of dust rises at impact.
//!
//! Static per-cell, per-chip, draw-order, and per-pixel cell/crack tables are rendered
//! once on the first frame into float layers (`RGBA32F` for the compact tables, `RGBA16F`
//! for the screen-sized maps). Each frame draws the standing wallpaper, then diamond
//! strips (`WallpaperTransition.vert`) for the dust puffs, falling shards, and flung
//! chips, and finally the impact crater.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::gpu::Texture;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::{Color, Palette};
use crate::themes::fx::stage::WallpaperStage;
use crate::themes::fx::target::{Effect, Frame};

// The last shards break loose at about 1.65 s and take up to 0.75 s to fall and settle.
const DURATION: f64 = 2.4;

// Table dimensions from Shatter.glsl: KX cells along a ray by N around the impact, CELL
// texels each; chip grid of CHIP_G px squares padded by 2 on each side, CHIP texels each.
const KX: u32 = 32;
const N: u32 = 30;
const CELL: u32 = 3;
const CELL_COUNT: u32 = KX * N;
const CHIP_G: f64 = 64.0;
const CHIP: u32 = 3;

struct Tables {
    cells: Texture,
    chips: Texture,
    order: Texture,
    cell_map: Texture,
    crack_map: Texture,
}

pub struct WallpaperTransition {
    pub stage: WallpaperStage,
    width: f32,
    height: f32,
    chip_grid: (u32, u32),
    c_crack: Color,
    c_lip: Color,
    c_dust: Color,
    c_dust_shade: Color,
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

impl WallpaperTransition {
    /// From the old wallpaper (`outgoing`, `width` × `height` logical px) to the new one
    /// drawn beneath this transition; `clock` carries the user's speed and frame rate.
    pub fn new(t: &Palette, width: f32, height: f32, outgoing: Texture, clock: EffectClock) -> WallpaperTransition {
        let chip_grid = ((width as f64 / CHIP_G).ceil().max(0.0) as u32 + 4, (height as f64 / CHIP_G).ceil().max(0.0) as u32 + 4);
        let chip_slots = chip_grid.0 * chip_grid.1;

        let mut cells_pass = ShaderItem::new("earth/WallpaperTransition.cells.frag");
        cells_pass.blending = false;
        let mut chips_pass = ShaderItem::new("earth/WallpaperTransition.chips.frag");
        chips_pass.blending = false;
        let mut order_pass = ShaderItem::new("earth/WallpaperTransition.order.frag");
        order_pass.blending = false;
        let mut map_pass = ShaderItem::new("earth/WallpaperTransition.map.frag");
        map_pass.blending = false;

        let mut dust = ShaderItem::with_vertex("earth/WallpaperTransition.dust.frag", "earth/WallpaperTransition.vert");
        dust.grid(1, 3 * CELL_COUNT - 1);
        let mut shard = ShaderItem::with_vertex("earth/WallpaperTransition.shard.frag", "earth/WallpaperTransition.vert");
        shard.grid(1, 3 * CELL_COUNT - 1);
        let mut chip = ShaderItem::with_vertex("earth/WallpaperTransition.chip.frag", "earth/WallpaperTransition.vert");
        chip.grid(1, 3 * chip_slots - 1);

        WallpaperTransition {
            stage: WallpaperStage::new(DURATION, clock),
            width,
            height,
            chip_grid,
            c_crack: super::tone(t.crust, t, 0.15),
            c_lip: super::tone(t.text, t, 0.3),
            c_dust: super::tone(t.subtext_bright, t, 0.3),
            c_dust_shade: super::tone(t.subtext, t, 0.45),
            outgoing,
            tables: None,
            cells_pass,
            chips_pass,
            order_pass,
            map_pass,
            standing: ShaderItem::new("earth/WallpaperTransition.frag"),
            dust,
            shard,
            chip,
            crater: ShaderItem::new("earth/WallpaperTransition.crater.frag"),
        }
    }

    fn ensure_tables(&mut self, frame: &mut Frame, center: (f32, f32), reach: f32) {
        let (pw, ph) = ((self.width * frame.scale).round().max(1.0) as u32, (self.height * frame.scale).round().max(1.0) as u32);
        if self.tables.as_ref().is_some_and(|t| (t.cell_map.width, t.cell_map.height) == (pw, ph)) {
            return;
        }
        let gpu = frame.gpu;
        let (w, h) = (self.width, self.height);

        // 1. Each cell's site and shard, when the shard breaks loose and how it falls.
        let (cells_w, cells_h) = (KX * CELL, N);
        let cells = gpu.layer_f32(cells_w, cells_h);
        self.cells_pass.set_rect(0.0, 0.0, cells_w as f32, cells_h as f32).set("center", center).set("reach", reach);
        frame.draw_into(&cells, (cells_w as f32, cells_h as f32), &mut [&mut self.cells_pass]);

        // 2. Each chip: where it starts, when it is flung, how it flies, and its color.
        let (chips_w, chips_h) = (self.chip_grid.0 * CHIP, self.chip_grid.1);
        let chips = gpu.layer_f32(chips_w, chips_h);
        self.chips_pass
            .set_texture("source", &self.outgoing, true)
            .set_rect(0.0, 0.0, chips_w as f32, chips_h as f32)
            .set("resolution", (w, h))
            .set("center", center)
            .set("reach", reach)
            .set("grid", (self.chip_grid.0 as f32, self.chip_grid.1 as f32));
        frame.draw_into(&chips, (chips_w as f32, chips_h as f32), &mut [&mut self.chips_pass]);

        // 3. The order the shards are drawn in: each cell's rank, then the cell at each rank.
        let rank = gpu.layer_f32(CELL_COUNT, 1);
        self.order_pass
            .set_texture("cells", &cells, false)
            .set_texture("ranks", &cells, false)
            .set_rect(0.0, 0.0, CELL_COUNT as f32, 1.0)
            .set("center", center)
            .set("reach", reach)
            .set("which", 0.0f32);
        frame.draw_into(&rank, (CELL_COUNT as f32, 1.0), &mut [&mut self.order_pass]);

        let order = gpu.layer_f32(CELL_COUNT, 1);
        self.order_pass.set_texture("cells", &cells, false).set_texture("ranks", &rank, false).set("which", 1.0f32);
        frame.draw_into(&order, (CELL_COUNT as f32, 1.0), &mut [&mut self.order_pass]);

        // 4. Each screen point's shard (`smooth: false`) and nearest crack (`smooth: true`).
        let cell_map = gpu.layer(pw, ph, true);
        self.map_pass
            .set_texture("cells", &cells, false)
            .set_rect(0.0, 0.0, w, h)
            .set("resolution", (w, h))
            .set("center", center)
            .set("reach", reach)
            .set("which", 0.0f32);
        frame.draw_into(&cell_map, (w, h), &mut [&mut self.map_pass]);

        let crack_map = gpu.layer(pw, ph, true);
        self.map_pass.set("which", 1.0f32);
        frame.draw_into(&crack_map, (w, h), &mut [&mut self.map_pass]);

        self.tables = Some(Tables { cells, chips, order, cell_map, crack_map });
    }
}

impl Effect for WallpaperTransition {
    fn set_frame_rate(&mut self, fps: u32) {
        self.stage.clock.frame_rate = fps;
    }

    fn advance(&mut self, real_dt: f64) {
        self.stage.advance(real_dt);
    }

    fn render(&mut self, frame: &mut Frame) {
        let (w, h) = (self.width as f64, self.height as f64);
        let elapsed = self.stage.clock.clock;
        let (cx, cy) = (w * 0.5, h * 0.56);
        let center = (cx as f32, cy as f32);
        let reach = (cx * cx + cy * cy).sqrt() as f32;

        self.ensure_tables(frame, center, reach);
        let Some(tables) = &self.tables else { return };

        let time = elapsed as f32;
        let chip_grid = (self.chip_grid.0 as f32, self.chip_grid.1 as f32);
        let chip_slots = (self.chip_grid.0 * self.chip_grid.1) as f32;

        // 1. What still stands, with its cracks.
        self.standing
            .set_texture("source", &self.outgoing, true)
            .set_texture("cells", &tables.cells, false)
            .set_texture("cellMap", &tables.cell_map, false)
            .set_texture("crackMap", &tables.crack_map, true)
            .set_rect(0.0, 0.0, self.width, self.height)
            .set("resolution", (self.width, self.height))
            .set("center", center)
            .set("time", time)
            .set("reach", reach)
            .set("cCrack", self.c_crack)
            .set("cLip", self.c_lip);

        // 2–4. Pieces strips: dust behind shards, falling shards, and flung chips.
        for (item, kind, slots, visible) in [
            (&mut self.dust, 0.0f32, CELL_COUNT as f32, true),
            (&mut self.shard, 1.0f32, CELL_COUNT as f32, true),
            (&mut self.chip, 2.0f32, chip_slots, elapsed < 1.6),
        ] {
            item.visible = visible;
            if !visible {
                continue;
            }
            item.set_texture("source", &self.outgoing, true)
                .set_texture("cells", &tables.cells, false)
                .set_texture("chips", &tables.chips, false)
                .set_texture("cellMap", &tables.cell_map, false)
                .set_texture("crackMap", &tables.crack_map, true)
                .set_texture("order", &tables.order, false)
                .set_rect(0.0, 0.0, self.width, self.height)
                .set("resolution", (self.width, self.height))
                .set("center", center)
                .set("time", time)
                .set("reach", reach)
                .set("kind", kind)
                .set("slots", slots)
                .set("chipGrid", chip_grid)
                .set("cCrack", self.c_crack)
                .set("cLip", self.c_lip)
                .set("cDust", self.c_dust)
                .set("cDustShade", self.c_dust_shade);
        }

        // 5. The crater: a burst of dust at the point of impact.
        let crater_rect = Rect::new((cx - 152.0) as f32, (cy - 176.0) as f32, 304.0, 328.0);
        self.crater.visible = elapsed < 0.9;
        if self.crater.visible {
            self.crater
                .set_rect(crater_rect.x, crater_rect.y, crater_rect.w, crater_rect.h)
                .set("rect", crater_rect)
                .set("center", center)
                .set("time", time)
                .set("reach", reach)
                .set("cDust", self.c_dust)
                .set("cDustShade", self.c_dust_shade);
        }

        frame.draw(&mut [&mut self.standing, &mut self.dust, &mut self.shard, &mut self.chip, &mut self.crater]);
    }

    fn animating(&self) -> bool {
        !self.stage.done
    }

    fn finished(&self) -> bool {
        self.stage.done
    }
}
