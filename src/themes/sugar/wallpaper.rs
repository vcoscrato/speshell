//! sugar/WallpaperTransition.qml on common/WallpaperStage.qml: glaze pours down over
//! the old wallpaper, unevenly, in tongues, its drips running ahead and beads falling
//! off them, and slides off the bottom with the old wallpaper, thinning behind it onto
//! the new one.
//!
//! `WallpaperTransition.frag` computes its glaze-rim normal directly with `dFdy(db)`
//! against Qt OpenGL's bottom-up FBO orientation (`dFdy(p.y) = -1`), so the shader draws
//! bottom-up (`flip_y = true`) into a half-float layer and is composited right-side-up.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::gpu::Texture;
use crate::themes::fx::item::ShaderItem;
use crate::themes::fx::palette::{Color, Palette};
use crate::themes::fx::stage::WallpaperStage;
use crate::themes::fx::target::{Effect, Frame};

const POUR_TIME: f64 = 1.7;
const DURATION: f64 = POUR_TIME + 0.1;

pub struct WallpaperTransition {
    pub stage: WallpaperStage,
    width: f32,
    height: f32,
    seed: f32,
    colors: [(&'static str, Color); 5],
    outgoing: Texture,
    layer: Option<Texture>,
    item: ShaderItem,
    blit: ShaderItem,
}

impl WallpaperTransition {
    /// From the old wallpaper (`outgoing`, `width` × `height` logical px) to the new one
    /// drawn beneath this transition; draws its `seed` through `fx::random()`.
    pub fn new(t: &Palette, width: f32, height: f32, outgoing: Texture, clock: EffectClock) -> WallpaperTransition {
        let mut item = ShaderItem::new("sugar/WallpaperTransition.frag");
        item.blending = false;
        item.flip_y = true;
        let mut blit = ShaderItem::new("copy.frag");
        blit.flip_y = true;
        WallpaperTransition {
            stage: WallpaperStage::new(DURATION, clock),
            width,
            height,
            seed: crate::themes::fx::random() as f32,
            colors: [
                ("cInk", super::ink(t)),
                ("cFrost", super::frosting(t)),
                ("cFrostLight", super::frosting_light(t)),
                ("cFrostShade", super::frosting_shade(t)),
                ("cFilm", super::sparkle(t)),
            ],
            outgoing,
            layer: None,
            item,
            blit,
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
        let progress = (self.stage.clock.clock / POUR_TIME).min(1.0);
        if progress >= 1.0 {
            return;
        }
        let (pw, ph) = ((self.width * frame.scale).round().max(1.0) as u32, (self.height * frame.scale).round().max(1.0) as u32);
        if self.layer.as_ref().is_none_or(|l| (l.width, l.height) != (pw, ph)) {
            self.layer = Some(frame.gpu.layer(pw, ph, true));
        }
        self.item
            .set_texture("source", &self.outgoing, true)
            .set_rect(0.0, 0.0, self.width, self.height)
            .set("resolution", (self.width, self.height))
            .set("progress", progress as f32)
            .set("seed", self.seed);
        for (name, c) in self.colors {
            self.item.set(name, c);
        }
        if let Some(layer) = &self.layer {
            frame.draw_into(layer, (self.width, self.height), &mut [&mut self.item]);
            self.blit.set_rect(0.0, 0.0, self.width, self.height).set_texture("source", layer, false);
        }
        frame.draw(&mut [&mut self.blit]);
    }

    fn animating(&self) -> bool {
        !self.stage.done
    }

    fn finished(&self) -> bool {
        self.stage.done
    }
}
