//! air/Wind.qml: wind streaks along the streamlines of a breeze, vortex, and source
//! (Wind.frag), bent by turbulence worked out each frame at an eighth of the resolution
//! into an RGBA16F layer (Wind.drift.frag).
use crate::themes::fx::gpu::Texture;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::{Color, Palette, mix};
use crate::themes::fx::target::Frame;

pub struct WindParams {
    pub rect: Rect,
    pub visible: bool,
    pub opacity: f32,
    pub time: f32,
    pub center: (f32, f32),
    pub axes: (f32, f32),
    pub wind: f32,
    pub wind_angle: f32,
    pub obstacle: f32,
    pub vortex: f32,
    pub source: f32,
    pub spacing: f32,
    pub dash: f32,
    pub travel: f32,
    pub duty: f32,
    pub density: f32,
    pub line_width: f32,
    pub sheet: f32,
    pub inner: f32,
    pub outer: f32,
    pub mist: f32,
    pub turbulence: f32,
    pub mask: Rect,
    pub mask_radius: f32,
}

impl Default for WindParams {
    fn default() -> Self {
        WindParams {
            rect: Rect::default(),
            visible: true,
            opacity: 1.0,
            time: 0.0,
            center: (0.0, 0.0),
            axes: (300.0, 200.0),
            wind: 0.0,
            wind_angle: 0.0,
            obstacle: 0.0,
            vortex: 0.0,
            source: 0.0,
            spacing: 0.12,
            dash: 1.0,
            travel: 0.0,
            duty: 0.35,
            density: 0.5,
            line_width: 3.5,
            sheet: 0.25,
            inner: 0.0,
            outer: 2.0,
            mist: 0.0,
            turbulence: 14.0,
            mask: Rect::default(),
            mask_radius: 10.0,
        }
    }
}

pub struct Wind {
    c_body: Color,
    c_rim: Color,
    drift_tex: Option<Texture>,
    drift_pass: ShaderItem,
    pub item: ShaderItem,
}

impl Wind {
    pub fn new(t: &Palette) -> Wind {
        let mut drift_pass = ShaderItem::new("air/Wind.drift.frag");
        drift_pass.blending = false;
        Wind {
            c_body: mix(t.rosewater, t.text, 0.15).lighter(1.05),
            c_rim: mix(t.blue, t.accent, 0.15),
            drift_tex: None,
            drift_pass,
            item: ShaderItem::new("air/Wind.frag"),
        }
    }

    /// Updates uniforms and, when visible with turbulence, renders the eighth-resolution
    /// drift layer that `item` samples. Call before drawing `item`.
    pub fn prepare(&mut self, frame: &mut Frame, p: &WindParams) {
        self.item.visible = p.visible && p.opacity > 0.0;
        self.item.opacity = p.opacity;
        self.item.set_rect(p.rect.x, p.rect.y, p.rect.w, p.rect.h);
        if !self.item.visible || p.rect.w <= 0.0 || p.rect.h <= 0.0 {
            return;
        }
        if p.turbulence > 0.0 {
            let dw = (p.rect.w as f64 / 8.0).ceil().max(1.0) as u32;
            let dh = (p.rect.h as f64 / 8.0).ceil().max(1.0) as u32;
            if self.drift_tex.as_ref().is_none_or(|t| (t.width, t.height) != (dw, dh)) {
                self.drift_tex = Some(frame.gpu.layer(dw, dh, true));
            }
            let (fw, fh) = (dw as f32, dh as f32);
            self.drift_pass
                .set_rect(0.0, 0.0, fw, fh)
                .set("time", p.time)
                .set("area", (p.rect.w, p.rect.h))
                .set("origin", (p.rect.x, p.rect.y))
                .set("center", p.center)
                .set("axes", p.axes)
                .set("turbulence", p.turbulence);
            if let Some(tex) = &self.drift_tex {
                frame.draw_into(tex, (fw, fh), &mut [&mut self.drift_pass]);
                self.item.set_texture("drift", tex, true);
            }
        }
        self.item
            .set("time", p.time)
            .set("resolution", (p.rect.w, p.rect.h))
            .set("origin", (p.rect.x, p.rect.y))
            .set("center", p.center)
            .set("axes", p.axes)
            .set("wind", p.wind)
            .set("windAngle", p.wind_angle)
            .set("obstacle", p.obstacle)
            .set("vortex", p.vortex)
            .set("source", p.source)
            .set("spacing", p.spacing)
            .set("dash", p.dash)
            .set("travel", p.travel)
            .set("duty", p.duty)
            .set("density", p.density)
            .set("lineWidth", p.line_width)
            .set("sheet", p.sheet)
            .set("inner", p.inner)
            .set("outer", p.outer)
            .set("mist", p.mist)
            .set("turbulence", p.turbulence)
            .set("mask", p.mask)
            .set("maskRadius", p.mask_radius)
            .set("cBody", self.c_body)
            .set("cRim", self.c_rim);
    }
}
