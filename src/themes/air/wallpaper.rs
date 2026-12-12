//! air/WallpaperTransition.qml on common/WallpaperStage.qml: a whirlwind eye opens in
//! the middle of the screen and widens until the old wallpaper is gone, wringing it into
//! the spin as the wind and debris whirl out.
use std::f64::consts::PI;

use crate::themes::air::debris::{Debris, DebrisParams};
use crate::themes::air::wind::{Wind, WindParams};
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::gpu::Texture;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::{Color, Palette, mix};
use crate::themes::fx::stage::WallpaperStage;
use crate::themes::fx::target::{Effect, Frame};

const SPREAD_TIME: f64 = 1.3;
const SPIN: f64 = 1.0;
const DURATION: f64 = SPREAD_TIME + 0.3;

pub struct WallpaperTransition {
    pub stage: WallpaperStage,
    width: f32,
    height: f32,
    c_rim: Color,
    c_haze: Color,
    c_glint: Color,
    outgoing: Texture,
    item: ShaderItem,
    wind: Wind,
    debris: Debris,
}

impl WallpaperTransition {
    /// From the old wallpaper (`outgoing`, `width` × `height` logical px) to the new one
    /// drawn beneath this transition; `clock` carries the user's speed and frame rate.
    pub fn new(t: &Palette, width: f32, height: f32, outgoing: Texture, clock: EffectClock) -> WallpaperTransition {
        WallpaperTransition {
            stage: WallpaperStage::new(DURATION, clock),
            width,
            height,
            c_rim: mix(t.rosewater, t.sky, 0.25),
            c_haze: t.rosewater,
            c_glint: t.text,
            outgoing,
            item: ShaderItem::new("air/WallpaperTransition.frag"),
            wind: Wind::new(t),
            debris: Debris::new(t),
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
        let sweep = (self.stage.clock.clock / SPREAD_TIME).min(1.0);
        let sim_time = self.stage.clock.sim_time;
        let (cx, cy) = (w * 0.5, h * 0.55);
        let reach = ((w * 0.5).powi(2) + (h * 0.55).powi(2)).sqrt() * 1.1 + 40.0;
        let eye = sweep.powf(1.6) * reach;

        let twist = 1.25 * (PI * (sweep * 1.15).min(1.0)).sin();
        self.item.visible = sweep < 1.0;
        self.item
            .set_texture("source", &self.outgoing, true)
            .set_rect(0.0, 0.0, self.width, self.height)
            .set("resolution", (self.width, self.height))
            .set("center", (cx as f32, cy as f32))
            .set("eye", eye as f32)
            .set("twist", twist as f32)
            .set("time", sim_time as f32)
            .set("spin", SPIN as f32)
            .set("cRim", self.c_rim)
            .set("cHaze", self.c_haze)
            .set("cGlint", self.c_glint);

        let wind_opacity = (sweep / 0.08).min(1.0 - ((sweep - 0.75) / 0.25).max(0.0));
        let inner = (eye / 300.0 * 0.95).max(0.2);
        self.wind.prepare(
            frame,
            &WindParams {
                rect: Rect::new(0.0, 0.0, self.width, self.height),
                visible: wind_opacity > 0.0,
                opacity: wind_opacity as f32,
                time: sim_time as f32,
                center: (cx as f32, cy as f32),
                axes: (300.0, 300.0),
                source: 24.0,
                vortex: (-3.0 * SPIN) as f32,
                spacing: 0.1,
                dash: 2.0,
                travel: (4.0 * sweep + 0.3 * sim_time) as f32,
                duty: 0.5,
                density: 0.45,
                line_width: 4.0,
                sheet: 0.2,
                inner: inner as f32,
                outer: (inner + 2.6) as f32,
                mist: (0.8 * (PI * sweep).sin()) as f32,
                turbulence: 40.0,
                ..WindParams::default()
            },
        );

        let debris_opacity = (sweep / 0.1).min(1.0 - ((sweep - 0.7) / 0.3).max(0.0));
        self.debris.prepare(&DebrisParams {
            visible: debris_opacity > 0.0,
            opacity: debris_opacity as f32,
            time: sim_time as f32,
            center: (cx, cy),
            leaves: 12.0,
            dust: 22.0,
            r0: 80.0 + eye * 1.05,
            spin: SPIN as f32,
            head: (sweep * 7.0 + sim_time * 0.5) as f32,
            leaf_size: 18.0,
            turbulence: 20.0,
            mask: Rect::default(),
            mask_radius: 10.0,
        });

        frame.draw(&mut [&mut self.item, &mut self.wind.item, &mut self.debris.item]);
    }

    fn animating(&self) -> bool {
        !self.stage.done
    }

    fn finished(&self) -> bool {
        self.stage.done
    }
}
