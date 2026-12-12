//! air/LauncherTransition.qml on common/LauncherStage.qml: a whirlpool of wind draws in
//! to the launcher, which unwinds out of the vortex into place. While open, a breeze
//! parts around it and circles it, carrying leaves and dust. Closing winds the panel back
//! into the vortex as the wind turns outward and blows away.
use std::f64::consts::PI;

use crate::themes::air::debris::{Debris, DebrisParams};
use crate::themes::air::wind::{Wind, WindParams};
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::{Color, Palette};
use crate::themes::fx::stage::{LauncherStage, PanelCapture};
use crate::themes::fx::target::{Effect, Frame, LauncherEffect};

// The stage's timing (s).
const ENTER_TIME: f64 = 0.95;
const EXIT_TIME: f64 = 0.5;
const TAIL_TIME: f64 = 0.12;
const SPIN: f64 = 1.0;

pub struct LauncherTransition {
    pub panel_rect: Rect,
    stage: LauncherStage,
    c_ring: Color,
    panel: PanelCapture,
    arriving: Wind,
    breeze: Wind,
    debris: Debris,
    departing: Wind,
    wound: ShaderItem,
}

impl LauncherTransition {
    /// Created when the launcher opens; call `set_active(true)` to play the entrance.
    /// `clock` carries the user's launcherTransitionSpeed and the power mode's frame rate.
    pub fn new(t: &Palette, panel_rect: Rect, clock: EffectClock) -> LauncherTransition {
        LauncherTransition {
            panel_rect,
            stage: LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock),
            c_ring: t.rosewater,
            panel: PanelCapture::default(),
            arriving: Wind::new(t),
            breeze: Wind::new(t),
            debris: Debris::new(t),
            departing: Wind::new(t),
            wound: ShaderItem::new("air/LauncherTransition.frag"),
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
        let wind = (1.0 - ease(span(enter, 0.3, 1.0))).max(ease(span(leave, 0.0, 0.8)));

        let full = Rect::new(0.0, 0.0, frame.size.0, frame.size.1);
        let center = (cx as f32, cy as f32);

        // Arriving wind: a whirlpool of air drawing in from far out to the launcher.
        let arr_op = span(enter, 0.0, 0.15) * (1.0 - span(enter, 0.7, 1.0));
        self.arriving.prepare(
            frame,
            &WindParams {
                rect: full,
                visible: arr_op > 0.0 && leave == 0.0,
                opacity: arr_op as f32,
                time: sim_time as f32,
                center,
                axes: (reach as f32, reach as f32),
                source: -24.0,
                vortex: (-3.0 * SPIN) as f32,
                spacing: 0.1,
                dash: 2.0,
                travel: (3.0 * ease(enter) + 0.3 * sim_time) as f32,
                duty: 0.5,
                density: 0.45,
                line_width: 3.0,
                sheet: 0.2,
                inner: 0.75,
                outer: 3.2,
                mist: 0.6,
                turbulence: 30.0,
                ..WindParams::default()
            },
        );

        // Breeze while open: wind parting around the launcher and circling it, slowly
        // veering and gusting.
        let ax = pr.w as f64 * 0.725;
        let ay = pr.h as f64 * 0.725;
        let breeze_outer = 1.8;
        let ext_w = ax * breeze_outer + 20.0;
        let ext_h = ay * breeze_outer + 20.0;
        let breeze_op = span(enter, 0.7, 1.0) * (1.0 - span(leave, 0.0, 0.3));
        self.breeze.prepare(
            frame,
            &WindParams {
                rect: Rect::new((cx - ext_w) as f32, (cy - ext_h) as f32, (2.0 * ext_w) as f32, (2.0 * ext_h) as f32),
                visible: breeze_op > 0.0,
                opacity: breeze_op as f32,
                time: sim_time as f32,
                center,
                axes: (ax as f32, ay as f32),
                wind: 1.0,
                wind_angle: (0.6 + 0.05 * sim_time + 0.4 * (0.25 * sim_time).sin()) as f32,
                obstacle: 1.0,
                vortex: -SPIN as f32,
                spacing: 0.08,
                dash: 2.6,
                travel: (sim_time * 0.22 + 0.1 * (sim_time * 0.8).sin()) as f32,
                duty: 0.4,
                density: 0.3,
                line_width: 2.8,
                sheet: 0.16,
                inner: 1.0,
                outer: breeze_outer as f32,
                mist: 0.7,
                turbulence: 35.0,
                mask: pr,
                ..WindParams::default()
            },
        );

        // Leaves and dust: whirled in with the wind, carried around while open, and flung
        // off as the launcher closes.
        let debris_op = span(enter, 0.0, 0.15) * (1.0 - span(leave, 0.5, 1.0));
        self.debris.prepare(&DebrisParams {
            visible: debris_op > 0.0,
            opacity: debris_op as f32,
            time: sim_time as f32,
            center: (cx, cy),
            leaves: 7.0,
            dust: 10.0,
            r0: reach * 1.1 * (1.0 + 1.6 * (1.0 - ease(span(enter, 0.0, 0.9))) + 2.2 * ease(leave)),
            spin: SPIN as f32,
            head: (sim_time * 0.9 + 2.5 * ease(enter) + 3.0 * ease(leave)) as f32,
            leaf_size: 15.0,
            turbulence: 14.0,
            mask: pr,
            mask_radius: 10.0,
        });

        // Departing wind: the whirlpool turns outward and blows away.
        let dep_op = span(leave, 0.0, 0.15) * (1.0 - span(leave, 0.6, 1.0));
        self.departing.prepare(
            frame,
            &WindParams {
                rect: full,
                visible: dep_op > 0.0,
                opacity: dep_op as f32,
                time: sim_time as f32,
                center,
                axes: (reach as f32, reach as f32),
                source: 24.0,
                vortex: (-3.0 * SPIN) as f32,
                spacing: 0.1,
                dash: 2.0,
                travel: (3.0 * ease(leave) + 0.3 * sim_time) as f32,
                duty: 0.5,
                density: 0.45,
                line_width: 3.0,
                sheet: 0.2,
                inner: (0.5 + 1.2 * leave) as f32,
                outer: 3.2,
                mist: (0.6 * (PI * leave).sin()) as f32,
                turbulence: 30.0,
                ..WindParams::default()
            },
        );

        // The panel, wound into the vortex; otherwise the real panel shows.
        let capturing = st.capturing();
        let source = self.panel.texture(frame.gpu);
        let area = Rect::new((cx - reach) as f32, (cy - reach) as f32, (2.0 * reach) as f32, (2.0 * reach) as f32);
        let w = &mut self.wound;
        w.visible = capturing && source.is_some();
        if let Some(tex) = source {
            w.set_texture("source", tex, true);
        }
        w.set_rect(area.x, area.y, area.w, area.h)
            .set("area", area)
            .set("rect", pr)
            .set("center", center)
            .set("wind", wind as f32)
            .set("spin", SPIN as f32)
            .set("reach", reach as f32)
            .set("cRing", self.c_ring);

        frame.draw(&mut [&mut self.arriving.item, &mut self.breeze.item, &mut self.debris.item, &mut self.departing.item, &mut self.wound]);
    }

    fn animating(&self) -> bool {
        !self.stage.exit_done
    }

    fn finished(&self) -> bool {
        self.stage.exit_done
    }
}
