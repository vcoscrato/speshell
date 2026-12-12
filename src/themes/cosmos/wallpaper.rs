//! cosmos/WallpaperTransition.qml on common/WallpaperStage.qml: a star flares in the
//! middle of the screen and goes supernova, its shock front sweeping the old wallpaper
//! away to the new one.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::gpu::Texture;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::{Color, Palette};
use crate::themes::fx::stage::WallpaperStage;
use crate::themes::fx::target::{Effect, Frame};

// Choreography (s).
const FLARE_TIME: f64 = 0.3;
const SWEEP_TIME: f64 = 1.3;
const DURATION: f64 = FLARE_TIME + SWEEP_TIME;
const GLINT_SIZE: f32 = 520.0;

pub struct WallpaperTransition {
    pub stage: WallpaperStage,
    width: f32,
    height: f32,
    c_hot: Color,
    c_warm: Color,
    c_gold: Color,
    c_violet: Color,
    outgoing: Texture,
    portal: ShaderItem,
    glint: ShaderItem,
}

impl WallpaperTransition {
    /// From the old wallpaper (`outgoing`, `width` × `height` logical px) to the new one
    /// drawn beneath this transition; `clock` carries the user's speed and frame rate.
    pub fn new(t: &Palette, width: f32, height: f32, outgoing: Texture, clock: EffectClock) -> WallpaperTransition {
        WallpaperTransition {
            stage: WallpaperStage::new(DURATION, clock),
            width,
            height,
            c_hot: super::hot(t),
            c_warm: t.accent,
            c_gold: t.yellow,
            c_violet: t.pink,
            outgoing,
            portal: ShaderItem::new("cosmos/Portal.frag"),
            glint: ShaderItem::new("cosmos/Glint.frag"),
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
        let (w, h) = (self.width as f64, self.height as f64);
        let clock = self.stage.clock.clock;
        let flare = (clock / FLARE_TIME).min(1.0);
        let sweep = ((clock - FLARE_TIME) / SWEEP_TIME).clamp(0.0, 1.0);
        let (ox, oy) = (w / 2.0, h / 2.0);
        let max_radius = (w * w + h * h).sqrt() / 2.0 + 40.0;
        let eased = 1.0 - (1.0 - sweep).powf(2.2);

        let full = Rect::new(0.0, 0.0, self.width, self.height);
        let p = &mut self.portal;
        p.visible = sweep < 1.0;
        p.set_texture("source", &self.outgoing, true)
            .set_rect(0.0, 0.0, self.width, self.height)
            .set("rect", full)
            .set("panel", full)
            .set("radius", 0.0f32)
            .set("origin", (ox as f32, oy as f32))
            .set("circle", (eased * max_radius) as f32)
            .set("outside", 1.0f32)
            .set("lens", (40.0 * (1.0 - sweep * 0.6)) as f32)
            .set("ringWidth", 3.0f32)
            .set("ring", if sweep > 0.0 { (1.0 - sweep.powi(4)) as f32 } else { 0.0f32 })
            .set("debris", 1.0f32)
            .set("cHot", self.c_hot)
            .set("cGlow", self.c_warm)
            .set("cHaze", self.c_violet);

        let k = if sweep == 0.0 { flare } else { (1.0 - sweep * 1.6).max(0.0) };
        let g = &mut self.glint;
        g.visible = k > 0.001;
        g.set_rect(ox as f32 - GLINT_SIZE / 2.0, oy as f32 - GLINT_SIZE / 2.0, GLINT_SIZE, GLINT_SIZE)
            .set("k", k as f32)
            .set("spin", (0.2 + eased * 0.6) as f32)
            .set("cHot", self.c_hot)
            .set("cGlow", self.c_gold);

        frame.draw(&mut [&mut self.portal, &mut self.glint]);
    }

    fn animating(&self) -> bool {
        !self.stage.done
    }

    fn finished(&self) -> bool {
        self.stage.done
    }
}
