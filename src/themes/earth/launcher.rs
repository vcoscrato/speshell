//! earth/LauncherTransition.qml on common/LauncherStage.qml: the ground cracks open below
//! the launcher and the launcher punches up out of it as a stone slab, flinging rock chips
//! and dust; it lands with a jolt that cracks it, and its stone breaks off from there
//! outward to leave the panel. Boulders rise after it and hover around the launcher while
//! it is open. Closing drops them, pulls the stone back over the panel, and sinks the slab
//! back into the ground.
use std::f64::consts::PI;

use crate::themes::earth::boulders::{Boulders, BouldersParams};
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::{Color, Palette, mix};
use crate::themes::fx::stage::{LauncherStage, PanelCapture};
use crate::themes::fx::target::{Effect, Frame, LauncherEffect};

// Choreography (s).
const ENTER_TIME: f64 = 1.0;
const EXIT_TIME: f64 = 0.7;
const TAIL_TIME: f64 = 0.25;

const PAD: f64 = 30.0;
const BURST_AT: f64 = 0.08;
const BOULDERS_MARGIN: f32 = 240.0;

// Four rows for the slab and four for each crumb, two from each of 42 columns
// (LauncherTransition.glsl).
const SLAB_ROWS: u32 = 4 * (1 + 2 * 42);
// Four rows for the band of the crack and dust and four for each of 14 chips
// (LauncherTransition.ground.glsl).
const GROUND_ROWS: u32 = 4 * (1 + 14);

// Overshoots slightly before settling, like a slab punched up.
fn back_out(x: f64) -> f64 {
    let c = 1.9;
    let xm1 = x - 1.0;
    1.0 + (c + 1.0) * xm1.powi(3) + c * xm1.powi(2)
}

pub struct LauncherTransition {
    pub panel_rect: Rect,
    pub panel_radius: f32,
    stage: LauncherStage,
    // The burst's age (s), from when the slab starts up (-1 before).
    burst: f64,
    slab_colors: [(&'static str, Color); 4],
    ground_colors: [(&'static str, Color); 4],
    panel: PanelCapture,
    slab: ShaderItem,
    ground_band: ShaderItem,
    boulders: Boulders,
}

impl LauncherTransition {
    /// Created when the launcher opens; call `set_active(true)` to play the entrance.
    /// `clock` carries the user's launcherTransitionSpeed and the power mode's frame rate.
    pub fn new(t: &Palette, panel_rect: Rect, panel_radius: f32, clock: EffectClock) -> LauncherTransition {
        let slab_light = super::tone(t.subtext_bright, t, 0.2);
        let slab_mid = mix(mix(t.surface2, t.subtext, 0.42), t.peach, 0.12);
        let slab_dark = super::tone(t.card_hover, t, 0.12);
        let edge = super::tone(t.crust, t, 0.1);
        let slab_colors = [("cLight", slab_light), ("cMid", slab_mid), ("cDark", slab_dark), ("cEdge", edge)];
        let ground_colors = [("cDust", mix(slab_mid, slab_light, 0.55)), ("cDustShade", slab_mid), ("cRock", slab_mid), ("cDark", super::tone(t.bg, t, 0.1))];

        let mut slab = ShaderItem::with_vertex("earth/LauncherTransition.frag", "earth/LauncherTransition.vert");
        slab.grid(1, SLAB_ROWS - 1);
        let mut ground_band = ShaderItem::with_vertex("earth/LauncherTransition.ground.frag", "earth/LauncherTransition.ground.vert");
        ground_band.grid(1, GROUND_ROWS - 1);

        LauncherTransition {
            panel_rect,
            panel_radius,
            stage: LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock),
            burst: -1.0,
            slab_colors,
            ground_colors,
            panel: PanelCapture::default(),
            slab,
            ground_band,
            boulders: Boulders::new(slab_colors),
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
        if let Some(dt) = self.stage.advance(real_dt)
            && self.stage.active
            && self.stage.leave == 0.0
            && self.stage.enter >= BURST_AT
        {
            self.burst = if self.burst < 0.0 { 0.0 } else { self.burst + dt };
        }
    }

    fn render(&mut self, frame: &mut Frame) {
        let st = &self.stage;
        let pr = self.panel_rect;
        let (enter, leave) = (st.enter, st.leave);
        let span = LauncherStage::span;

        let ground = pr.y as f64 + pr.h as f64;
        let depth = pr.h as f64 + 24.0;

        let rise = if leave > 0.0 { span(leave, 0.22, 0.85).powi(2) * depth } else { (1.0 - back_out(span(enter, 0.08, 0.37))) * depth };
        let cracks = if leave > 0.0 { 1.0 } else { span(enter, 0.37, 0.5) };
        let crumble = if leave > 0.0 { 1.0 - span(leave, 0.0, 0.25) } else { span(enter, 0.42, 1.0) };
        let jolt_s = span(enter, 0.37, 0.5);
        let jolt = if leave > 0.0 { 0.0 } else { 4.0 * (jolt_s * PI * 4.0).sin() * (1.0 - jolt_s) };
        let crack_open =
            if leave > 0.0 { span(leave, 0.15, 0.3).min(1.0 - span(leave, 0.88, 1.0)) } else { span(enter, 0.0, 0.1).min(1.0 - span(enter, 0.48, 0.75)) };
        let crack_len = (pr.w as f64 / 2.0 + 40.0) * if leave > 0.0 { 1.0 } else { span(enter, 0.0, 0.14) };
        let lift = span(enter, 0.4, 1.0);
        let fall = span(leave, 0.0, 0.55);
        let dust = if leave > 0.0 { span(leave, 0.22, 1.0) } else { span(enter, 0.08, 1.0) };

        // The panel as a rising slab; otherwise the real panel shows.
        let capturing = st.capturing();
        let source = self.panel.texture(frame.gpu);
        let slab_x = pr.x as f64 - PAD;
        let slab_y = ground.min(pr.y as f64 + rise - PAD);
        let slab_w = pr.w as f64 + 2.0 * PAD;
        let slab_h = ground + 1.0 - slab_y;
        let slab_rect = Rect::new(slab_x as f32, slab_y as f32, slab_w as f32, slab_h as f32);
        self.slab.visible = capturing && source.is_some();
        if let Some(tex) = source {
            self.slab.set_texture("source", tex, true);
        }
        self.slab
            .set_rect(slab_rect.x, slab_rect.y, slab_rect.w, slab_rect.h)
            .set("rows", SLAB_ROWS as f32)
            .set("rect", slab_rect)
            .set("panel", pr)
            .set("radius", self.panel_radius)
            .set("ground", ground as f32)
            .set("offset", (jolt as f32, rise as f32))
            .set("cracks", cracks as f32)
            .set("crumble", crumble as f32);
        for (name, c) in self.slab_colors {
            self.slab.set(name, c);
        }

        // Crack, dust, and rock chips in a band around the ground line.
        let g_rect = Rect::new(pr.x - 260.0, ground as f32 - 170.0, pr.w + 520.0, 250.0);
        self.ground_band.visible = capturing || dust < 1.0;
        self.ground_band
            .set_rect(g_rect.x, g_rect.y, g_rect.w, g_rect.h)
            .set("rows", GROUND_ROWS as f32)
            .set("rect", g_rect)
            .set("origin", (pr.x + pr.w / 2.0, ground as f32))
            .set("crackLen", crack_len as f32)
            .set("crackOpen", crack_open as f32)
            .set("burst", if leave > 0.0 { -1.0 } else { self.burst as f32 })
            .set("dust", dust as f32)
            .set("spread", pr.w / 2.0);
        for (name, c) in self.ground_colors {
            self.ground_band.set(name, c);
        }

        // Boulders hovering around the open launcher.
        let b_rect = Rect::new(pr.x - BOULDERS_MARGIN, pr.y - BOULDERS_MARGIN, pr.w + 2.0 * BOULDERS_MARGIN, pr.h + 2.0 * BOULDERS_MARGIN);
        self.boulders.prepare(&BouldersParams {
            visible: lift > 0.0 && fall < 1.0,
            rect: b_rect,
            time: st.clock.sim_time as f32,
            panel: pr,
            ground: ground as f32,
            lift: lift as f32,
            fall: fall as f32,
        });

        let [far, rocks, motes] = &mut self.boulders.items;
        frame.draw(&mut [&mut self.slab, &mut self.ground_band, far, rocks, motes]);
    }

    fn animating(&self) -> bool {
        !self.stage.exit_done
    }

    fn finished(&self) -> bool {
        self.stage.exit_done
    }
}
