//! cosmos/LauncherTransition.qml: a star flares where the panel will be and the panel
//! opens out of it behind a bright ring, planets spiralling out to their orbits; while
//! open an orrery turns round the panel, a comet swinging by now and then; closing
//! collapses the panel back into the star.
use std::f32::consts::PI;

use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::{Color, Palette, alpha, mix};
use crate::themes::fx::stage::PanelCapture;
use crate::themes::fx::target::{Effect, Frame, LauncherEffect};

// Choreography (s).
const FLARE_TIME: f32 = 0.16;
const OPEN_TIME: f32 = 0.6;
const CLOSE_TIME: f32 = 0.42;
const TAIL_TIME: f32 = 0.24;
// Orbit periods (s) of the five planets.
const PERIODS: [f32; 5] = [8.0, 10.5, 13.5, 16.5, 26.0];
// The plane as the shader sees it (RATIO, TILT), its innermost and outermost orbits.
const RATIO: f32 = 0.46;
const TILT: f32 = -0.08;
const INNER_ORBIT: f32 = 1.2;
const OUTER_ORBIT: f32 = 2.27;
// The comet's passes.
const COMET_CYCLE: f32 = 40.0;
const COMET_PACE: f32 = 4.0;
const COMET_LEAD: f32 = COMET_CYCLE / 2.0 - 1.3 * COMET_PACE;

struct Colors {
    hot: Color,
    warm: Color,
    gold: Color,
    violet: Color,
    orrery: [(&'static str, Color); 14],
    comet_dust: Color,
    sky: Color,
}

impl Colors {
    fn new(t: &Palette) -> Colors {
        let gold = t.yellow;
        let warm = t.accent;
        Colors {
            hot: super::hot(t),
            warm,
            gold,
            violet: t.pink,
            orrery: [
                ("c0", mix(t.overlay, t.text, 0.35)),
                ("c1", mix(gold, t.text, 0.25)),
                ("c2", t.blue),
                ("c3", mix(t.error, t.peach, 0.25)),
                ("c4", warm),
                ("cLand", mix(t.teal, t.success, 0.5)),
                ("cBand", mix(gold, t.text, 0.15)),
                ("cRing", alpha(mix(gold, t.text, 0.35), 0.9)),
                ("cMoon", mix(t.text, t.overlay, 0.3)),
                ("cShade", t.mantle),
                ("cOrbit", alpha(t.text, 0.26)),
                ("cGlow", alpha(warm, 0.3)),
                ("cGlint", t.text),
                ("cDust", mix(t.text, gold, 0.3)),
            ],
            comet_dust: mix(t.text, gold, 0.25),
            sky: t.sky,
        }
    }
}

pub struct LauncherTransition {
    pub panel_rect: Rect,
    pub panel_radius: f32,
    active: bool,
    pub clock: EffectClock,
    colors: Colors,

    // 0..1 entrance progress; the exit runs it backwards, so a reopen mid-exit turns around.
    open: f32,
    flare: f32,
    flaring: bool,
    tail: f32,
    exit_done: bool,
    angles: [f32; 5],
    moon_angle: f32,
    // Orbits follow a smoothed panel, so they glide as the result list resizes it.
    cx: f32,
    cy: f32,
    half_width: f32,
    half_height: f32,
    comet: (f32, f32),
    comet_depth: f32,
    comet_show: f32,
    comet_tail: [f32; 16],
    comet_reach: f32,

    panel: PanelCapture,
    orrery: ShaderItem,
    comet_item: ShaderItem,
    portal: ShaderItem,
    glint: ShaderItem,
}

impl LauncherTransition {
    /// Created when the launcher opens; call `set_active(true)` to play the entrance.
    /// `clock` carries the user's launcherTransitionSpeed and the power mode's frame rate.
    pub fn new(palette: &Palette, panel_rect: Rect, panel_radius: f32, clock: EffectClock) -> LauncherTransition {
        LauncherTransition {
            panel_rect,
            panel_radius,
            active: false,
            clock,
            colors: Colors::new(palette),
            open: 0.0,
            flare: 0.0,
            flaring: true,
            tail: 0.0,
            exit_done: false,
            angles: [0.3, 2.5, 4.4, 1.4, 3.3],
            moon_angle: 0.0,
            cx: 0.0,
            cy: 0.0,
            half_width: 0.0,
            half_height: 0.0,
            comet: (0.0, 0.0),
            comet_depth: 0.0,
            comet_show: 0.0,
            comet_tail: [0.0; 16],
            comet_reach: 0.0,
            panel: PanelCapture::default(),
            orrery: ShaderItem::new("cosmos/LauncherTransition.frag"),
            comet_item: ShaderItem::new("cosmos/LauncherTransition.comet.frag"),
            portal: ShaderItem::new("cosmos/Portal.frag"),
            glint: ShaderItem::new("cosmos/Glint.frag"),
        }
    }

    fn lift(&self) -> f32 {
        (self.half_height + 12.0 + self.half_width * TILT.sin().abs() - RATIO * self.half_width * (INNER_ORBIT * INNER_ORBIT - 1.0).sqrt()).max(0.0)
    }
    fn eased(&self) -> f32 {
        1.0 - (1.0 - self.open).powi(3)
    }
    fn spread(&self) -> f32 {
        1.0 - (1.0 - ((self.open - 0.12) / 0.88).max(0.0)).powi(3)
    }
    fn scale(&self) -> f32 {
        self.half_width * (0.12 + 0.88 * self.spread())
    }
    fn center(&self) -> (f32, f32) {
        (self.cx, self.cy + self.lift() * self.spread())
    }
    fn fade(&self) -> f32 {
        (self.open * 2.0).min(1.0)
    }
    fn reveal_max(&self) -> f32 {
        self.panel_rect.w.hypot(self.panel_rect.h) / 2.0 + 6.0
    }
    fn origin(&self) -> (f32, f32) {
        self.panel_rect.center()
    }

    fn follow(&mut self, dt: f32) {
        let (mx, my) = self.panel_rect.center();
        let k = if self.half_width == 0.0 { 1.0 } else { 1.0 - (-dt * 10.0).exp() };
        self.cx += (mx - self.cx) * k;
        self.cy += (my - self.cy) * k;
        self.half_width += (self.panel_rect.w / 2.0 - self.half_width) * k;
        self.half_height += (self.panel_rect.h / 2.0 - self.half_height) * k;
    }

    // Kepler-ish: tighter orbits turn faster, so planets swirl in and out.
    fn orbit(&mut self, dt: f32) {
        let boost = (0.12 + 0.88 * self.spread()).powf(-1.5).min(10.0);
        let w = 2.0 * PI * dt * boost;
        for (a, p) in self.angles.iter_mut().zip(PERIODS) {
            *a += w / p;
        }
        self.moon_angle += 2.0 * PI * dt / 3.2;
    }

    // The comet's place in the plane at time t (x across, y toward the viewer, px): a
    // parabola timed by Barker's equation, every other pass from the other side.
    fn comet_in_plane(&self, t: f32) -> (f32, f32) {
        let s = t + COMET_LEAD;
        let m = ((s % COMET_CYCLE) - COMET_CYCLE / 2.0) / COMET_PACE;
        let w = 1.5 * m;
        let y = (w + (w * w + 1.0).sqrt()).cbrt();
        let d = y - 1.0 / y;
        let r = 1.5 * self.scale() * (1.0 + d * d);
        let a = PI / 2.0 + 0.5 + 2.0 * d.atan();
        let side = if (s / COMET_CYCLE).floor() % 2.0 == 0.0 { 1.0 } else { -1.0 };
        (side * r * a.cos(), r * a.sin())
    }

    fn on_screen(&self, v: (f32, f32)) -> (f32, f32) {
        let (c, s) = (TILT.cos(), TILT.sin());
        let y = v.1 * RATIO;
        let center = self.center();
        (center.0 + c * v.0 - s * y, center.1 + s * v.0 + c * y)
    }

    fn move_comet(&mut self) {
        let time = self.clock.clock as f32;
        let v = self.comet_in_plane(time);
        let head = self.on_screen(v);
        self.comet = head;
        let r = v.0.hypot(v.1);
        self.comet_depth = v.1 / r;
        let near = 1.5 * self.scale() / r;
        // The dust tail: grains shed over the last second, each behind the head along its
        // path and blown out from the panel's light since, the older the farther.
        let length = 70.0 + 90.0 * near.min(1.0);
        let mut reach: f32 = 0.0;
        for i in 1..=8 {
            let f = i as f32 / 8.0;
            let was = self.on_screen(self.comet_in_plane(time - 0.9 * f));
            let (ax, ay) = (was.0 - self.cx, was.1 - self.cy);
            let al = ax.hypot(ay).max(1e-3);
            let x = 0.4 * (was.0 - head.0) + length * f * ax / al;
            let y = 0.4 * (was.1 - head.1) + length * f * ay / al;
            self.comet_tail[(i - 1) * 2] = x;
            self.comet_tail[(i - 1) * 2 + 1] = y;
            reach = reach.max(x.hypot(y));
        }
        self.comet_reach = reach;
        let m = (((time + COMET_LEAD) % COMET_CYCLE) - COMET_CYCLE / 2.0).abs() / COMET_PACE;
        self.comet_show = self.fade() * (time / 2.5).min(1.0) * (4.2 - m).clamp(0.0, 1.0);
    }

    fn glint_k(&self) -> f32 {
        if self.active {
            if self.flaring { self.flare } else { (1.0 - self.open * 2.5).max(0.0) }
        } else if self.open > 0.0 {
            ((0.35 - self.open) / 0.35).max(0.0)
        } else {
            // Closed before it finished flaring, it fades from as bright as it got.
            (if self.flaring { self.flare } else { 1.0 }) * (1.0 - self.tail / TAIL_TIME)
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
        if active == self.active {
            return;
        }
        self.active = active;
        if active {
            // Reopened while the star fades, it flares again from as bright as it is.
            self.flare = if self.open == 0.0 { (if self.flaring { self.flare } else { 1.0 }) * (1.0 - self.tail / TAIL_TIME) } else { 0.0 };
            self.flaring = self.open == 0.0;
            self.tail = 0.0;
            self.exit_done = false;
        }
    }

    fn capturing(&self) -> bool {
        self.open < 1.0 || !self.active
    }

    fn closing_finished(&self) -> bool {
        self.exit_done
    }
}

impl Effect for LauncherTransition {
    fn set_frame_rate(&mut self, fps: u32) {
        self.clock.frame_rate = fps;
    }

    fn advance(&mut self, real_dt: f64) {
        if self.exit_done {
            return;
        }
        let dt = self.clock.advance(real_dt) as f32;
        if dt <= 0.0 {
            return;
        }
        self.follow(dt);
        self.orbit(dt);
        self.move_comet();
        if self.active {
            if self.flaring {
                self.flare = (self.flare + dt / FLARE_TIME).min(1.0);
                self.flaring = self.flare < 1.0;
            } else {
                self.open = (self.open + dt / OPEN_TIME).min(1.0);
            }
        } else if self.open > 0.0 {
            self.open = (self.open - dt / CLOSE_TIME).max(0.0);
        } else if !self.exit_done {
            self.tail = (self.tail + dt).min(TAIL_TIME);
            if self.tail >= TAIL_TIME {
                self.exit_done = true;
            }
        }
    }

    fn render(&mut self, frame: &mut Frame) {
        let time = self.clock.clock as f32;
        let pr = self.panel_rect;
        let origin = self.origin();
        let circle = self.eased() * self.reveal_max();
        let cs = &self.colors;

        // The orrery.
        let reach = OUTER_ORBIT * self.half_width + 70.0;
        let depth = RATIO * reach;
        let lift = self.lift();
        let x = self.cx - reach;
        let y = self.cy - (self.half_height + 40.0).max(depth - lift);
        let (w, h) = (2.0 * reach, self.cy + lift + depth - y);
        let (center, scale, fade, eased) = (self.center(), self.scale(), self.fade(), self.eased());
        let glint_k = self.glint_k();
        let capturing = self.capturing();
        let o = &mut self.orrery;
        o.visible = self.half_width > 0.0 && self.open > 0.0;
        o.set_rect(x, y, w, h)
            .set("rect", Rect::new(x, y, w, h))
            .set("panel", pr)
            .set("radius", self.panel_radius)
            .set("origin", origin)
            .set("circle", circle)
            .set("sun", (self.cx, self.cy))
            .set("center", center)
            .set("scale", scale)
            .set("fade", fade)
            .set("glow", eased)
            .set("time", time)
            .set("angles", [self.angles[0], self.angles[1], self.angles[2], self.angles[3]])
            .set("angle4", self.angles[4])
            .set("moonAngle", self.moon_angle);
        for (name, c) in cs.orrery {
            o.set(name, c);
        }

        // The comet, on its own small item riding along with its head.
        let reach = self.comet_reach * 1.3 + 16.0;
        let (dx, dy) = (self.comet.0 - self.cx, self.comet.1 - self.cy);
        let l = dx.hypot(dy).max(1e-3);
        let c = &mut self.comet_item;
        c.visible = self.comet_show > 0.0;
        let r = Rect::new(self.comet.0 - reach, self.comet.1 - reach, 2.0 * reach, 2.0 * reach);
        let t = &self.comet_tail;
        c.set_rect(r.x, r.y, r.w, r.h)
            .set("rect", r)
            .set("panel", pr)
            .set("radius", self.panel_radius)
            .set("away", (dx / l, dy / l))
            .set("tail01", [t[0], t[1], t[2], t[3]])
            .set("tail23", [t[4], t[5], t[6], t[7]])
            .set("tail45", [t[8], t[9], t[10], t[11]])
            .set("tail67", [t[12], t[13], t[14], t[15]])
            .set("size", 1.7 * (1.0 + 0.3 * self.comet_depth))
            .set("k", self.comet_show)
            .set("time", time)
            .set("cHead", cs.hot)
            .set("cDust", cs.comet_dust)
            .set("cIon", cs.sky);

        // The panel inside the portal, past its edge so the ring tapers off; otherwise the
        // host's own panel shows.
        let panel = self.panel.texture(frame.gpu);
        let margin = 28.0;
        let r = Rect::new(pr.x - margin, pr.y - margin, pr.w + 2.0 * margin, pr.h + 2.0 * margin);
        let p = &mut self.portal;
        p.visible = capturing && panel.is_some();
        if let Some(tex) = panel {
            p.set_texture("source", tex, true);
        }
        p.set_rect(r.x, r.y, r.w, r.h)
            .set("rect", r)
            .set("panel", pr)
            .set("radius", self.panel_radius)
            .set("origin", origin)
            .set("circle", circle)
            .set("outside", 0.0)
            .set("lens", 14.0 * (1.0 - eased))
            .set("ringWidth", 1.0)
            .set("ring", if self.open > 0.0 && self.open < 1.0 { 1.0 } else { 0.0 })
            .set("debris", 0.0)
            .set("cHot", cs.hot)
            .set("cGlow", cs.warm)
            .set("cHaze", cs.violet);

        // The star the panel opens from and collapses into (Glint.qml).
        let k = glint_k;
        let size = 200.0;
        let g = &mut self.glint;
        g.visible = k > 0.001;
        g.set_rect(origin.0 - size / 2.0, origin.1 - size / 2.0, size, size)
            .set("k", k)
            .set("spin", 0.2 + self.open * 0.8)
            .set("cHot", cs.hot)
            .set("cGlow", cs.gold);

        frame.draw(&mut [&mut self.orrery, &mut self.comet_item, &mut self.portal, &mut self.glint]);
    }

    fn animating(&self) -> bool {
        !self.exit_done
    }

    fn finished(&self) -> bool {
        self.exit_done
    }
}
