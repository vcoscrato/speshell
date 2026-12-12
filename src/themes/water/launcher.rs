//! water/LauncherTransition.qml on common/LauncherStage.qml: a whip of water spirals in
//! to the middle of the launcher and spreads into a sheet in its shape; the water clears
//! to leave the launcher, and two streams keep circling it while it is open, among orbs,
//! currents, and mist held in the air. Closing turns it back to water, draws it into an
//! orb, and whips away.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::gpu::Texture;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::{Color, Palette};
use crate::themes::fx::stage::{LauncherStage, PanelCapture};
use crate::themes::fx::target::{Effect, Frame, LauncherEffect};
use crate::themes::water::whip::{Whip, WhipParams};

// The stage's timing (s).
const ENTER_TIME: f64 = 1.0;
const EXIT_TIME: f64 = 0.65;
const TAIL_TIME: f64 = 0.1;

const PAD: f32 = 40.0;
const HELD_MARGIN: f32 = 240.0;
const STREAM_MARGIN: f32 = 120.0;
const MOTES_SIZE: (u32, u32) = (31, 2);
const DROPS_SIZE: (u32, u32) = (36, 2);

fn smooth_curve(x: f64) -> f64 {
    x * x * (3.0 - 2.0 * x)
}

pub struct LauncherTransition {
    pub panel_rect: Rect,
    pub panel_radius: f32,
    stage: LauncherStage,
    colors: [(&'static str, Color); 4],
    panel: PanelCapture,
    arriving: Whip,
    departing: Whip,
    sheet: ShaderItem,
    motes_pass: ShaderItem,
    motes_tex: Option<Texture>,
    held: ShaderItem,
    drops_pass: ShaderItem,
    drops_tex: Option<Texture>,
    stream: ShaderItem,
}

impl LauncherTransition {
    /// Created when the launcher opens; call `set_active(true)` to play the entrance.
    /// `clock` carries the user's launcherTransitionSpeed and the power mode's frame rate.
    pub fn new(t: &Palette, panel_rect: Rect, panel_radius: f32, clock: EffectClock) -> LauncherTransition {
        let mut motes_pass = ShaderItem::new("water/LauncherTransition.motes.frag");
        motes_pass.blending = false;
        let mut drops_pass = ShaderItem::new("water/LauncherTransition.drops.frag");
        drops_pass.blending = false;
        LauncherTransition {
            panel_rect,
            panel_radius,
            stage: LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock),
            colors: [("cDeep", super::deep(t)), ("cMid", super::mid(t)), ("cLight", super::light(t)), ("cFoam", super::foam(t))],
            panel: PanelCapture::default(),
            arriving: Whip::new(t),
            departing: Whip::new(t),
            sheet: ShaderItem::new("water/LauncherTransition.frag"),
            motes_pass,
            motes_tex: None,
            held: ShaderItem::new("water/LauncherTransition.held.frag"),
            drops_pass,
            drops_tex: None,
            stream: ShaderItem::new("water/LauncherTransition.stream.frag"),
        }
    }
}

impl LauncherEffect for LauncherTransition {
    fn set_panel_image(&mut self, pixels: &[u8], width: u32, height: u32) {
        self.panel.set(pixels, width, height);
    }

    fn set_panel_rect(&mut self, rect: Rect) {
        self.panel_rect = rect;
    }

    fn set_active(&mut self, active: bool) {
        self.stage.set_active(active);
    }

    fn capturing(&self) -> bool {
        self.stage.capturing()
    }

    fn closing_finished(&self) -> bool {
        self.stage.exit_done
    }
}

impl Effect for LauncherTransition {
    fn set_frame_rate(&mut self, fps: u32) {
        self.stage.clock.frame_rate = fps;
    }

    fn advance(&mut self, real_dt: f64) {
        self.stage.advance(real_dt);
    }

    fn render(&mut self, frame: &mut Frame) {
        let st = &self.stage;
        let pr = self.panel_rect;
        let (enter, leave, sim_time) = (st.enter, st.leave, st.clock.sim_time);
        let (span, ease) = (LauncherStage::span, LauncherStage::ease);

        let cx = pr.x as f64 + pr.w as f64 / 2.0;
        let cy = pr.y as f64 + pr.h as f64 / 2.0;
        let reach = (pr.w as f64 * pr.w as f64 + pr.h as f64 * pr.h as f64).sqrt() / 2.0;

        let grow = if leave > 0.0 { 1.0 - ease(span(leave, 0.25, 0.75)) } else { ease(span(enter, 0.36, 0.75)) };
        let flow = if leave > 0.0 { 1.0 - span(leave, 0.0, 0.3) } else { ease(span(enter, 0.7, 1.0)) };
        let settle = if leave > 0.0 { 1.0 - ease(span(leave, 0.0, 0.35)) } else { ease(span(enter, 0.62, 1.0)) };

        let full = Rect::new(0.0, 0.0, frame.size.0, frame.size.1);
        let center = (cx as f32, cy as f32);
        let t = sim_time as f32;

        // Arriving whip: spirals in to the middle, then its tail drains in after it.
        let k0 = 0.2_f64;
        let start_r = reach * 3.4;
        let arrive = (start_r / 22.0).ln() / k0;
        let full_len = 5.0_f64;
        let arr_s = span(enter, 0.0, 0.46);
        self.arriving.prepare(&WhipParams {
            rect: full,
            visible: leave == 0.0 && enter < 0.7,
            time: t,
            center,
            r0: start_r as f32,
            k: k0 as f32,
            th0: 2.4,
            spin: 1.0,
            head: ((0.5 * arr_s + 0.5 * smooth_curve(arr_s)) * arrive) as f32,
            len: (full_len * (1.0 - smooth_curve(span(enter, 0.4, 0.68)))) as f32,
            tube_width: 24.0,
        });

        // Departing whip: unwinds out of the orb.
        let dep_head = span(leave, 0.55, 1.0).powf(1.7) * ((reach * 3.4 / 22.0).ln() / 0.2 + 5.0);
        self.departing.prepare(&WhipParams {
            rect: full,
            visible: leave > 0.55,
            time: t,
            center,
            r0: 22.0,
            k: -0.2,
            th0: -0.7,
            spin: 1.0,
            head: dep_head as f32,
            len: dep_head.min(5.0) as f32,
            tube_width: 24.0,
        });

        // The panel as a sheet of water; otherwise the real panel shows.
        let capturing = st.capturing();
        let source = self.panel.texture(frame.gpu);
        let sheet_rect = Rect::new(pr.x - PAD, pr.y - PAD, pr.w + 2.0 * PAD, pr.h + 2.0 * PAD);
        self.sheet.visible = capturing && source.is_some() && grow > 0.0;
        if let Some(tex) = source {
            self.sheet.set_texture("source", tex, true);
        }
        self.sheet
            .set_rect(sheet_rect.x, sheet_rect.y, sheet_rect.w, sheet_rect.h)
            .set("time", t)
            .set("rect", sheet_rect)
            .set("panel", pr)
            .set("radius", self.panel_radius)
            .set("grow", grow as f32)
            .set("settle", settle as f32);
        for (name, c) in &self.colors {
            self.sheet.set(name, *c);
        }

        // Glints, orbs, currents, and the two circling streams, driven by two RGBA32F tables.
        let flowing = flow > 0.0;
        self.held.visible = flowing;
        self.stream.visible = flowing;
        if flowing {
            let (mw, mh) = MOTES_SIZE;
            let motes_tex = self.motes_tex.get_or_insert_with(|| frame.gpu.layer_f32(mw, mh));
            self.motes_pass.set_rect(0.0, 0.0, mw as f32, mh as f32).set("time", t).set("panel", pr).set("radius", self.panel_radius).set("flow", flow as f32);
            frame.draw_into(motes_tex, (mw as f32, mh as f32), &mut [&mut self.motes_pass]);

            let held_rect = Rect::new(pr.x - HELD_MARGIN, pr.y - HELD_MARGIN, pr.w + 2.0 * HELD_MARGIN, pr.h + 2.0 * HELD_MARGIN);
            self.held
                .set_rect(held_rect.x, held_rect.y, held_rect.w, held_rect.h)
                .set("time", t)
                .set("rect", held_rect)
                .set("panel", pr)
                .set("radius", self.panel_radius)
                .set("flow", flow as f32)
                .set_texture("motes", motes_tex, false);
            for (name, c) in &self.colors {
                self.held.set(name, *c);
            }

            let (dw, dh) = DROPS_SIZE;
            let drops_tex = self.drops_tex.get_or_insert_with(|| frame.gpu.layer_f32(dw, dh));
            self.drops_pass
                .set_rect(0.0, 0.0, dw as f32, dh as f32)
                .set("time", t)
                .set("panel", pr)
                .set("radius", self.panel_radius)
                .set("gap", 15.0_f32)
                .set("flow", flow as f32)
                .set("speed", 170.0_f32)
                .set("tubeWidth", 10.0_f32);
            frame.draw_into(drops_tex, (dw as f32, dh as f32), &mut [&mut self.drops_pass]);

            let stream_rect = Rect::new(pr.x - STREAM_MARGIN, pr.y - STREAM_MARGIN, pr.w + 2.0 * STREAM_MARGIN, pr.h + 2.0 * STREAM_MARGIN);
            self.stream
                .set_rect(stream_rect.x, stream_rect.y, stream_rect.w, stream_rect.h)
                .set("time", t)
                .set("rect", stream_rect)
                .set("panel", pr)
                .set("radius", self.panel_radius)
                .set("gap", 15.0_f32)
                .set("flow", flow as f32)
                .set("speed", 170.0_f32)
                .set("tubeWidth", 10.0_f32)
                .set_texture("dropTable", drops_tex, false);
            for (name, c) in &self.colors {
                self.stream.set(name, *c);
            }
        }

        frame.draw(&mut [&mut self.arriving.item, &mut self.departing.item, &mut self.sheet, &mut self.held, &mut self.stream]);
    }

    fn animating(&self) -> bool {
        !self.stage.exit_done
    }

    fn finished(&self) -> bool {
        self.stage.exit_done
    }
}
