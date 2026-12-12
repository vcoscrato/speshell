//! relampago/WallpaperTransition.qml on common/WallpaperStage.qml: a fat cartoon bolt
//! strikes down the screen, the picture jolts through a two-tone halftone impact frame
//! and a flash, a starburst bursts where it lands, and the old wallpaper splits along its
//! path; arcs snap across the gap as the two halves are flung off to either side, tipping
//! outward, their torn edges inked, scorched, and glowing, speed lines streaming off them
//! and sparks spilling into the gap.
//!
//! The bolt's path, forks, and embers are worked out once into an RGBA32F table
//! (`WallpaperTransition.tear.frag`), and each frame while sparks fly a second RGBA32F
//! table (`WallpaperTransition.embers.frag`) bins the sparks reaching each 16-row band.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::gpu::Texture;
use crate::themes::fx::item::ShaderItem;
use crate::themes::fx::palette::{Color, Palette};
use crate::themes::fx::stage::WallpaperStage;
use crate::themes::fx::target::{Effect, Frame};

const SPLIT_TIME: f64 = 1.15;
const DURATION: f64 = SPLIT_TIME + 0.1;

pub struct WallpaperTransition {
    pub stage: WallpaperStage,
    width: f32,
    height: f32,
    columns: u32,
    bands: u32,
    seed: f32,
    colors: [(&'static str, Color); 5],
    outgoing: Texture,
    tear_tex: Option<Texture>,
    tear_pass: ShaderItem,
    embers_tex: Option<Texture>,
    embers_pass: ShaderItem,
    item: ShaderItem,
}

impl WallpaperTransition {
    /// From the old wallpaper (`outgoing`, `width` × `height` logical px) to the new one
    /// drawn beneath this transition; draws its `seed` through `fx::random()`.
    pub fn new(t: &Palette, width: f32, height: f32, outgoing: Texture, clock: EffectClock) -> WallpaperTransition {
        let columns = ((height as f64).ceil() as u32 + 2).max(2 * 4 + 2 * 32);
        let bands = ((height as f64) / 16.0).ceil().max(1.0) as u32;
        let mut tear_pass = ShaderItem::new("relampago/WallpaperTransition.tear.frag");
        tear_pass.blending = false;
        let mut embers_pass = ShaderItem::new("relampago/WallpaperTransition.embers.frag");
        embers_pass.blending = false;
        WallpaperTransition {
            stage: WallpaperStage::new(DURATION, clock),
            width,
            height,
            columns,
            bands,
            seed: crate::themes::fx::random() as f32,
            colors: [
                ("cCore", super::core(t)),
                ("cGlow", super::glow(t)),
                ("cEdge", super::edge(t)),
                ("cPaint", super::paint(t)),
                ("cRubber", super::rubber(t)),
            ],
            outgoing,
            tear_tex: None,
            tear_pass,
            embers_tex: None,
            embers_pass,
            item: ShaderItem::new("relampago/WallpaperTransition.frag"),
        }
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
        let progress = (self.stage.clock.clock / SPLIT_TIME).min(1.0);
        if progress >= 1.0 {
            self.item.visible = false;
            return;
        }
        let cols = self.columns as f32;
        let bands = self.bands as f32;
        if self.tear_tex.is_none() {
            let tex = frame.gpu.layer_f32(self.columns, 2);
            self.tear_pass.set_rect(0.0, 0.0, cols, 2.0).set("resolution", (self.width, self.height)).set("seed", self.seed).set("columns", cols);
            frame.draw_into(&tex, (cols, 2.0), &mut [&mut self.tear_pass]);
            self.tear_tex = Some(tex);
        }

        let split = ((progress - 0.16) / 0.84).clamp(0.0, 1.0);
        let gap = self.width as f64 * 0.72 * split.powf(2.1);
        if split > 0.0 && split < 0.32 {
            let embers = self.embers_tex.get_or_insert_with(|| frame.gpu.layer_f32(self.bands, 16));
            if let Some(tear) = &self.tear_tex {
                self.embers_pass.set_texture("tear", tear, false);
            }
            self.embers_pass.set_rect(0.0, 0.0, bands, 16.0).set("s", split as f32).set("gap", gap as f32).set("columns", cols).set("bands", bands);
            frame.draw_into(embers, (bands, 16.0), &mut [&mut self.embers_pass]);
        }

        self.item.visible = true;
        if let Some(tear) = &self.tear_tex {
            self.item.set_texture("tear", tear, false);
        }
        if let Some(embers) = &self.embers_tex {
            self.item.set_texture("embers", embers, false);
        }
        self.item
            .set_texture("source", &self.outgoing, true)
            .set_rect(0.0, 0.0, self.width, self.height)
            .set("resolution", (self.width, self.height))
            .set("progress", progress as f32)
            .set("seed", self.seed)
            .set("columns", cols)
            .set("bands", bands);
        for (name, c) in self.colors {
            self.item.set(name, c);
        }
        frame.draw(&mut [&mut self.item]);
    }

    fn animating(&self) -> bool {
        !self.stage.done
    }

    fn finished(&self) -> bool {
        self.stage.done
    }
}
