//! water/WallpaperTransition.qml on common/WallpaperStage.qml: a drop lands in the
//! middle of the screen, splashing a crown and a jet, and its ripple spreads out,
//! carrying the new wallpaper in behind it.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::gpu::Texture;
use crate::themes::fx::item::ShaderItem;
use crate::themes::fx::palette::{Color, Palette, mix};
use crate::themes::fx::stage::WallpaperStage;
use crate::themes::fx::target::{Effect, Frame};

const SPREAD_TIME: f64 = 1.5;
const CALM_TIME: f64 = 0.6;
const DURATION: f64 = SPREAD_TIME + CALM_TIME;

pub struct WallpaperTransition {
    pub stage: WallpaperStage,
    width: f32,
    height: f32,
    c_light: Color,
    c_dark: Color,
    c_water: Color,
    outgoing: Texture,
    incoming: Texture,
    item: ShaderItem,
}

impl WallpaperTransition {
    /// From `outgoing` to `incoming` (both `width` × `height` logical px); `clock` carries
    /// the user's speed and frame rate.
    pub fn new(t: &Palette, width: f32, height: f32, outgoing: Texture, incoming: Texture, clock: EffectClock) -> WallpaperTransition {
        WallpaperTransition {
            stage: WallpaperStage::new(DURATION, clock),
            width,
            height,
            c_light: t.text,
            c_dark: mix(t.crust, t.accent, 0.3),
            c_water: super::mid(t),
            outgoing,
            incoming,
            item: ShaderItem::new("water/WallpaperTransition.frag"),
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
        let sweep = (clock / SPREAD_TIME).min(1.0);
        let calm_phase = ((clock - SPREAD_TIME) / CALM_TIME).clamp(0.0, 1.0);
        let (cx, cy) = (w * 0.5, h * 0.55);
        let reach = ((w * 0.5).powi(2) + (h * 0.55).powi(2)).sqrt() + 120.0;
        let ring = (1.0 - (1.0 - sweep).powf(1.6)) * reach;
        let strength = 21.0 * (1.0 - 0.5 * sweep);
        let calm = calm_phase.max(if sweep > 0.85 { (sweep - 0.85) / 0.6 } else { 0.0 });
        let age = sweep * SPREAD_TIME;

        self.item
            .set_texture("outgoingTex", &self.outgoing, true)
            .set_texture("incomingTex", &self.incoming, true)
            .set_rect(0.0, 0.0, self.width, self.height)
            .set("resolution", (self.width, self.height))
            .set("center", (cx as f32, cy as f32))
            .set("ring", ring as f32)
            .set("strength", strength as f32)
            .set("calm", calm as f32)
            .set("age", age as f32)
            .set("cLight", self.c_light)
            .set("cDark", self.c_dark)
            .set("cWater", self.c_water);
        frame.draw(&mut [&mut self.item]);
    }

    fn animating(&self) -> bool {
        !self.stage.done
    }

    fn finished(&self) -> bool {
        self.stage.done
    }
}
