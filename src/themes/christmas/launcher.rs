//! christmas/LauncherTransition.qml on common/LauncherStage.qml: the launcher opens at
//! once through a skin of frost that thaws away from many points, leaving a rime of frost
//! feathers outside its corners and edges. While it is open a string of fairy lights is
//! hung round it, a run along its top and then swag by swag, outside its edge; the bulbs
//! light up in turn and twinkle, snow falls round it at three depths, and a drift settles
//! on its top edge. Closing, it is wrapped as a present, two flaps of paper folding in
//! from its sides, a gold ribbon crossing it and a bow, and lifts away as the lights drop
//! off and the drift puffs away.
use std::f64::consts::PI;

use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::{Color, Palette, mix};
use crate::themes::fx::stage::{LauncherStage, PanelCapture};
use crate::themes::fx::target::{Effect, Frame, LauncherEffect};

// The stage's timing (s).
const ENTER_TIME: f64 = 0.4;
const EXIT_TIME: f64 = 0.6;
const TAIL_TIME: f64 = 0.05;
// Seconds open when the first run of the string is hung, and over which it all is.
const HANG_START: f32 = 0.45;
const HANG_TIME: f32 = 3.0;
// The decor's strip: rows of vertices for every piece (LauncherTransition.decor.glsl's ROWS).
const ROWS: u32 = 3 * (64 + 40) + 560 + 3 * (128 + 1 + 128 + 28 + 22);

pub struct LauncherTransition {
    pub panel_rect: Rect,
    pub panel_radius: f32,
    stage: LauncherStage,
    // Seconds open, which paces the decorating.
    open: f64,
    // The string: runs along the top, swags round the rest, and bulbs on it, kept as the
    // panel resizes (see held()).
    top_runs: i32,
    swags: i32,
    bulbs: i32,
    /// Which way the package tilts as it lifts: -1 or 1, picked at random as it closes.
    pub tilt: f32,
    decor_colors: Vec<(&'static str, Color)>,
    panel_colors: Vec<(&'static str, Color)>,
    panel: PanelCapture,
    // The snow, the lights, and the drift.
    decor: ShaderItem,
    // The panel through the frost, its rime, and the present.
    present: ShaderItem,
}

impl LauncherTransition {
    /// Created when the launcher opens; call `set_active(true)` to play the entrance.
    /// `clock` carries the user's launcherTransitionSpeed and the power mode's frame rate.
    pub fn new(t: &Palette, panel_rect: Rect, panel_radius: f32, clock: EffectClock) -> LauncherTransition {
        let bulbs = super::bulbs(t);
        let paper_back = mix(t.text, t.rosewater, 0.4);
        let mut decor = ShaderItem::with_vertex("christmas/LauncherTransition.decor.frag", "christmas/LauncherTransition.decor.vert");
        decor.grid(1, ROWS - 1);
        let mut transition = LauncherTransition {
            panel_rect,
            panel_radius,
            stage: LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock),
            open: 0.0,
            top_runs: 0,
            swags: 0,
            bulbs: 0,
            tilt: 1.0,
            decor_colors: vec![
                ("cWire", mix(super::pine_deep(t), t.crust, 0.3)),
                ("cWireLit", super::pine(t)),
                ("cSocket", super::pine_deep(t)),
                ("cSocketLit", super::pine_light(t)),
                ("cBulb0", bulbs[0]),
                ("cBulb1", bulbs[1]),
                ("cBulb2", bulbs[2]),
                ("cBulb3", bulbs[3]),
                ("cBulb4", bulbs[4]),
                ("cGlint", t.text),
                ("cDark", t.crust),
                ("cSnow", super::snow(t)),
                ("cSnowShade", super::snow_shade(t)),
                ("cSnowLit", t.text),
            ],
            panel_colors: vec![
                ("cFrost", mix(super::ice(t), t.bg, 0.3)),
                ("cIce", super::ice(t)),
                ("cFrostLit", t.text),
                ("cPaper", super::berry(t)),
                ("cPaperDeep", super::berry_deep(t)),
                ("cPaperLit", mix(super::berry(t), t.rosewater, 0.22)),
                ("cPaperBack", paper_back),
                ("cPaperBackShade", mix(paper_back, t.overlay, 0.45)),
                ("cGold", super::gold(t)),
                ("cGoldDeep", super::gold_deep(t)),
                ("cGoldLit", mix(super::gold(t), t.text, 0.5)),
                ("cShadow", t.crust),
            ],
            panel: PanelCapture::default(),
            decor,
            present: ShaderItem::new("christmas/LauncherTransition.frag"),
        };
        transition.relayout();
        transition
    }

    // A count of pieces about target px long over length px, kept while each stays within
    // 0.7..1.45 times the target, so the lights don't rearrange as it resizes.
    fn held(n: i32, length: f64, target: f64, least: i32) -> i32 {
        let each = length / n.max(1) as f64;
        if n >= least && each > target * 0.7 && each < target * 1.45 {
            return n;
        }
        least.max((length / target).round() as i32)
    }

    fn relayout(&mut self) {
        let (w, h) = (self.panel_rect.w as f64, self.panel_rect.h as f64);
        let r = (self.panel_radius as f64).min(w / 2.0).min(h / 2.0);
        let pi = std::f64::consts::PI;
        let (top, rest) = (w - 2.0 * r + pi * r, w + 2.0 * h - 6.0 * r + pi * r);
        self.top_runs = Self::held(self.top_runs, top, 170.0, 1);
        self.swags = Self::held(self.swags, rest, 115.0, 2);
        self.bulbs = Self::held(self.bulbs, top + rest, 27.0, 8).min(128);
    }

    // The package lifting away, accelerating, after a little dip as the bow pops.
    fn up(&self) -> f64 {
        LauncherStage::span(self.stage.leave, 0.5, 1.0)
    }

    fn lift_y(&self) -> f64 {
        let up = self.up();
        -360.0 * up * up + 5.0 * (PI * LauncherStage::span(self.stage.leave, 0.42, 0.56)).sin()
    }
}

impl LauncherEffect for LauncherTransition {
    fn set_panel_image(&mut self, pixels: &[u8], width: u32, height: u32) {
        self.panel.set(pixels, width, height);
    }

    fn set_panel_rect(&mut self, rect: Rect) {
        if rect != self.panel_rect {
            self.panel_rect = rect;
            self.relayout();
        }
    }

    fn set_active(&mut self, active: bool) {
        if active != self.stage.active && !active && self.stage.leave == 0.0 {
            self.tilt = if crate::themes::fx::random() < 0.5 { -1.0 } else { 1.0 };
        }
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
        // advanced(dt): the stage has stepped enter and leave.
        if let Some(dt) = self.stage.advance(real_dt)
            && self.stage.active
            && self.stage.leave == 0.0
        {
            self.open += dt;
        }
    }

    fn render(&mut self, frame: &mut Frame) {
        let st = &self.stage;
        let pr = self.panel_rect;
        let leave = st.leave;
        let (up, lift_y) = (self.up(), self.lift_y() as f32);

        // The snow, the lights, and the drift, on a strip of rows of vertices.
        let (x, y) = (pr.x - 180.0, pr.y - 200.0);
        let d = &mut self.decor;
        d.visible = self.open > 0.3 && leave < 1.0;
        d.set_rect(x, y, pr.w + 360.0, pr.h + 380.0)
            .set("origin", (x, y))
            .set("rect", pr)
            .set("radius", self.panel_radius)
            .set("time", st.clock.sim_time as f32)
            .set("open", self.open as f32)
            .set("leave", leave as f32)
            .set("exitTime", st.exit_time as f32)
            .set("topRuns", self.top_runs as f32)
            .set("swags", self.swags as f32)
            .set("bulbs", self.bulbs as f32)
            .set("hangStart", HANG_START)
            .set("hangGap", HANG_TIME / (self.top_runs + self.swags).max(1) as f32);
        for (name, c) in &self.decor_colors {
            d.set(name, *c);
        }

        // The panel through the frost, its rime, and the present, room left round it for
        // the package as it lifts away.
        let wrapped = leave > 0.0;
        let span = LauncherStage::span;
        let pad = if wrapped { pr.w * 0.5 + 10.0 } else { 24.0 };
        let pad_top = if wrapped { pr.h * 0.3 + 40.0 - lift_y } else { 24.0 };
        let (x, y) = (pr.x - pad, pr.y - pad_top);
        let (w, h) = (pr.w + 2.0 * pad, pr.h + pad_top + if wrapped { pr.h * 0.3 + 20.0 } else { 24.0 });
        let rime = (span(self.open, 0.1, 0.6) * (1.0 - span(leave, 0.0, 0.22))) as f32;
        let capturing = st.capturing();
        let source = self.panel.texture(frame.gpu);
        let p = &mut self.present;
        p.visible = source.is_some() && (capturing || rime > 0.0);
        if let Some(tex) = source {
            p.set_texture("source", tex, true);
        }
        p.set_rect(x, y, w, h)
            .set("origin", (x, y))
            .set("resolution", (w, h))
            .set("rect", pr)
            .set("radius", self.panel_radius)
            .set("capture", if capturing { 1.0 } else { 0.0 })
            .set("thaw", st.enter as f32)
            .set("rime", rime)
            .set("leave", leave as f32)
            .set("lift", [0.0, lift_y, (1.0 - 0.25 * up.powf(1.5)) as f32, self.tilt * 0.13 * up.powf(1.3) as f32])
            .set("fade", (1.0 - span(leave, 0.82, 1.0)) as f32);
        for (name, c) in &self.panel_colors {
            p.set(name, *c);
        }

        // Above the lights only while it is wrapped and lifts away.
        if wrapped {
            frame.draw(&mut [&mut self.decor, &mut self.present]);
        } else {
            frame.draw(&mut [&mut self.present, &mut self.decor]);
        }
    }

    fn animating(&self) -> bool {
        !self.stage.exit_done
    }

    fn finished(&self) -> bool {
        self.stage.exit_done
    }
}
