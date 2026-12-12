//! relampago/LauncherTransition.qml on common/LauncherStage.qml: the launcher races in
//! from the left, stretched by its speed in a streak of candy-red paint with a bolt decal,
//! brakes hard with skid marks and sparks, and squashes to a stop in tire smoke and a comic
//! starburst as lightning strikes it twice. While open, speed lines trail off behind it in
//! gusts, electricity crackles along its border, and bolts strike it now and then. Closing,
//! it squats, stretches, and tears away to the right on two trails of fire.
use std::f64::consts::PI;

use super::bits::{self, BARE_STRIKE, GLINT, SMOKE, SPARK, STAR};
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::{Color, Palette};
use crate::themes::fx::particles::{Particles, Spawn};
use crate::themes::fx::stage::{LauncherStage, PanelCapture};
use crate::themes::fx::target::{Effect, Frame, LauncherEffect};
use crate::themes::fx::{js_round, random};

// Choreography (seconds).
const ARRIVE_TIME: f64 = 0.5;
const SETTLE_TIME: f64 = 0.3;
const ENTER_TIME: f64 = ARRIVE_TIME + SETTLE_TIME;
const EXIT_TIME: f64 = 0.42;
const TAIL_TIME: f64 = 0.18;
const ARRIVE_END: f64 = ARRIVE_TIME / (ARRIVE_TIME + SETTLE_TIME);

pub struct LauncherTransition {
    pub panel_rect: Rect,
    pub panel_radius: f32,
    stage: LauncherStage,
    stage_width: f64,
    has_stage_width: bool,
    // The drive, sampled each tick.
    drive_x: f64,
    speed: f64,
    lean: f64,
    stretch: f64,
    stretch_vel: f64,
    travel: f64,
    skid_age: f64,
    fire_age: f64,
    spark_owed: f64,
    primed: bool,
    next_strike: f64,
    // QVector4D stores float components: where (px), s since landing (< 0 before), seed.
    hit_a: [f32; 4],
    hit_b: [f32; 4],
    hit_turn: bool,
    was_stopped: bool,
    was_leaving: bool,
    track_colors: [(&'static str, Color); 6],
    panel_colors: [(&'static str, Color); 5],
    panel: PanelCapture,
    track: ShaderItem,
    behind: Particles,
    panel_item: ShaderItem,
    bits: Particles,
}

impl LauncherTransition {
    /// Created when the launcher opens; call `set_active(true)` to play the entrance.
    /// `clock` carries the user's launcherTransitionSpeed and the power mode's frame rate.
    pub fn new(t: &Palette, panel_rect: Rect, panel_radius: f32, clock: EffectClock) -> LauncherTransition {
        let far_left = panel_rect.x as f64 + panel_rect.w as f64 + 140.0;
        let core = super::core(t);
        let glow = super::glow(t);
        let edge = super::edge(t);
        let paint = super::paint(t);
        let rubber = super::rubber(t);
        LauncherTransition {
            panel_rect,
            panel_radius,
            stage: LauncherStage::new(ENTER_TIME, EXIT_TIME, TAIL_TIME, clock),
            stage_width: (panel_rect.x * 2.0 + panel_rect.w) as f64,
            has_stage_width: false,
            drive_x: -far_left,
            speed: 0.0,
            lean: 0.0,
            stretch: 0.0,
            stretch_vel: 0.0,
            travel: 0.0,
            skid_age: -1.0,
            fire_age: -1.0,
            spark_owed: 0.0,
            primed: false,
            next_strike: 1.6,
            hit_a: [0.0, 0.0, 9.0, 0.0],
            hit_b: [0.0, 0.0, 9.0, 0.0],
            hit_turn: false,
            was_stopped: false,
            was_leaving: false,
            track_colors: [("cLine", t.text), ("cCore", core), ("cGlow", glow), ("cEdge", edge), ("cPaint", paint), ("cRubber", rubber)],
            panel_colors: [("cPaint", paint), ("cGlow", glow), ("cEdge", edge), ("cCore", core), ("cRubber", rubber)],
            panel: PanelCapture::default(),
            track: ShaderItem::new("relampago/LauncherTransition.track.frag"),
            behind: bits::bits(t, clock),
            panel_item: ShaderItem::new("relampago/LauncherTransition.frag"),
            bits: bits::bits(t, clock),
        }
    }

    fn far_left(&self) -> f64 {
        self.panel_rect.x as f64 + self.panel_rect.w as f64 + 140.0
    }

    fn far_right(&self) -> f64 {
        self.stage_width - self.panel_rect.x as f64 + 140.0
    }

    fn floor_y(&self) -> f64 {
        self.panel_rect.y as f64 + self.panel_rect.h as f64
    }

    fn rear(&self) -> f64 {
        self.panel_rect.x as f64 + self.drive_x + self.panel_rect.w as f64 * 0.2
    }

    fn position(&self) -> f64 {
        if self.stage.leave > 0.0 {
            return self.far_right() * self.stage.leave.powf(2.4);
        }
        if self.stage.enter < ARRIVE_END {
            return -self.far_left() * (1.0 - self.stage.enter / ARRIVE_END).powf(3.2);
        }
        let s = (self.stage.enter - ARRIVE_END) / (1.0 - ARRIVE_END);
        16.0 * (PI * (s * 1.15).min(1.0)).sin() * (1.0 - s)
    }

    /// Skidded to its mark: smoke from the tires, sparks off the front, and lightning.
    fn stopped(&mut self) {
        self.skid_age = 0.0;
        self.stretch_vel -= 4.5;
        let (x0, w, h) = (self.panel_rect.x as f64, self.panel_rect.w as f64, self.panel_rect.h as f64);
        let floor_y = self.floor_y();
        let rnd = Particles::rnd;
        for i in 0..6 {
            let p = Spawn {
                x: x0 + w * rnd(-0.08, 0.06),
                y: floor_y + rnd(8.0, 18.0),
                vx: rnd(-220.0, -80.0),
                vy: rnd(-45.0, -10.0),
                drag: 1.8,
                life: rnd(1.0, 1.4),
                size: js_round(rnd(70.0, 120.0)),
                delay: i as f64 * 0.035,
                ..Spawn::default()
            };
            self.bits.emit(SMOKE, p);
        }
        for i in 0..4 {
            let p = Spawn {
                x: x0 + w * rnd(0.9, 1.04),
                y: floor_y + rnd(8.0, 16.0),
                vx: rnd(50.0, 140.0),
                vy: rnd(-40.0, -10.0),
                drag: 1.8,
                life: rnd(0.8, 1.1),
                size: js_round(rnd(50.0, 84.0)),
                delay: 0.05 + i as f64 * 0.04,
                ..Spawn::default()
            };
            self.bits.emit(SMOKE, p);
        }
        for _ in 0..10 {
            let p = Spawn {
                x: x0 + w * rnd(0.78, 0.95),
                y: floor_y + 6.0,
                vx: rnd(60.0, 320.0),
                vy: rnd(-260.0, -60.0),
                gravity: Some(800.0),
                life: rnd(0.35, 0.6),
                size: js_round(rnd(18.0, 28.0)),
                orient: true,
                ..Spawn::default()
            };
            self.bits.emit(SPARK, p);
        }
        // A comic impact off its front, behind it, and a glint on its paint.
        let p =
            Spawn { x: x0 + w + 6.0, y: floor_y - h * 0.35, life: 0.32, size: js_round(200.0f64.min(h * 0.55)), angle: rnd(0.0, 360.0), ..Spawn::default() };
        self.behind.emit(STAR, p);
        let p = Spawn { x: x0 + 18.0, y: self.panel_rect.y as f64 + 6.0, life: 0.45, size: 30.0, delay: 0.12, ..Spawn::default() };
        self.bits.emit(GLINT, p);
        // Lightning strikes it twice as it stops.
        let left = random() < 0.5;
        self.strike_border(0.04, if left { -0.08 } else { 0.55 }, if left { 0.45 } else { 1.08 });
        self.strike_border(rnd(0.18, 0.26), if left { 0.55 } else { -0.08 }, if left { 1.08 } else { 0.45 });
    }

    /// A bolt striking down from the sky onto a random point along the panel's top,
    /// or a top corner, after `delay` s.
    fn strike_border(&mut self, delay: f64, from: f64, to: f64) {
        let (rx, ry, rw) = (self.panel_rect.x as f64, self.panel_rect.y as f64, self.panel_rect.w as f64);
        let k = self.panel_radius as f64 * 0.29;
        let rnd = Particles::rnd;
        let f = rnd(from, to);
        let x = rx + (rw * f).clamp(k, rw - k);
        let y = ry + if f < 0.0 || f > 1.0 { k } else { 0.0 };
        let angle = (if f < 0.0 {
            -30.0
        } else if f > 1.0 {
            30.0
        } else {
            0.0
        }) + rnd(-18.0, 18.0);
        let life = rnd(0.5, 0.62);
        self.bits.emit(BARE_STRIKE, Spawn { x, y, life, size: js_round(rnd(520.0, 720.0)), angle, delay, ..Spawn::default() });
        // It lands a few hundredths of a second into its life.
        let land = delay + life * 0.07;
        let hit = [x as f32, y as f32, (-land) as f32, random() as f32];
        if self.hit_turn {
            self.hit_b = hit;
        } else {
            self.hit_a = hit;
        }
        self.hit_turn = !self.hit_turn;
        let out = angle * PI / 180.0;
        for _ in 0..4 {
            let a = out - PI / 2.0 + rnd(-1.1, 1.1);
            let v = rnd(120.0, 260.0);
            let p = Spawn {
                x,
                y,
                vx: a.cos() * v,
                vy: a.sin() * v,
                gravity: Some(700.0),
                life: rnd(0.3, 0.5),
                size: js_round(rnd(16.0, 24.0)),
                orient: true,
                delay: land,
                ..Spawn::default()
            };
            self.bits.emit(SPARK, p);
        }
    }

    /// Tore away: a burnout, smoke and sparks flung back off the rear.
    fn launched(&mut self) {
        self.fire_age = 0.0;
        self.stretch_vel -= 3.0;
        self.skid_age = self.skid_age.max(0.8);
        let rear = self.rear();
        let floor_y = self.floor_y();
        let rnd = Particles::rnd;
        for i in 0..6 {
            let p = Spawn {
                x: rear + rnd(-30.0, 10.0),
                y: floor_y + rnd(0.0, 12.0),
                vx: rnd(-140.0, -40.0),
                vy: rnd(-60.0, -10.0),
                drag: 1.8,
                life: rnd(0.5, 0.7),
                size: js_round(rnd(56.0, 90.0)),
                delay: i as f64 * 0.02,
                ..Spawn::default()
            };
            self.bits.emit(SMOKE, p);
        }
        for _ in 0..8 {
            let p = Spawn {
                x: rear,
                y: floor_y + 8.0,
                vx: rnd(-340.0, -100.0),
                vy: rnd(-220.0, -40.0),
                gravity: Some(800.0),
                life: rnd(0.3, 0.5),
                size: js_round(rnd(18.0, 26.0)),
                orient: true,
                ..Spawn::default()
            };
            self.bits.emit(SPARK, p);
        }
    }
}

impl LauncherEffect for LauncherTransition {
    fn set_panel_image(&mut self, pixels: &[u8], width: u32, height: u32) {
        self.panel.set(pixels, width, height);
    }

    fn set_panel_rect(&mut self, rect: Rect) {
        self.panel_rect = rect;
        if !self.has_stage_width {
            self.stage_width = (rect.x * 2.0 + rect.w) as f64;
        }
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
        self.behind.set_frame_rate(fps);
        self.bits.set_frame_rate(fps);
    }

    fn advance(&mut self, real_dt: f64) {
        let Some(dt) = self.stage.advance(real_dt) else { return };

        let x = self.position();
        if !self.primed {
            self.primed = true;
            self.drive_x = x;
        }
        let v = (x - self.drive_x) / dt;
        let accel = (v - self.speed) / dt;
        self.drive_x = x;
        self.speed = v;

        // Leans into braking and back from acceleration, settling by the end.
        let span = LauncherStage::span;
        let want = (-accel * 0.0009).clamp(-14.0, 14.0) * (1.0 - span(self.stage.enter, 0.85, 1.0) * if self.stage.leave > 0.0 { 0.0 } else { 1.0 });
        self.lean += (want - self.lean) * (dt * 18.0).min(1.0);
        if self.stage.enter >= 1.0 && self.stage.leave == 0.0 {
            self.lean = 0.0;
        }
        let stretch_to = (v.abs() / 9000.0).min(0.2);
        self.stretch_vel += (380.0 * (stretch_to - self.stretch) - 13.0 * self.stretch_vel) * dt;
        self.stretch = (self.stretch + self.stretch_vel * dt).clamp(-0.2, 0.25);
        self.travel += dt * (650.0 + v.abs() * 0.5);

        if self.skid_age >= 0.0 {
            self.skid_age += dt;
        }
        if self.fire_age >= 0.0 {
            self.fire_age += dt;
        }
        if self.hit_a[2] < 1.0 {
            self.hit_a[2] = (self.hit_a[2] as f64 + dt) as f32;
        }
        if self.hit_b[2] < 1.0 {
            self.hit_b[2] = (self.hit_b[2] as f64 + dt) as f32;
        }

        // Sparks off the rear while braking hard.
        if self.stage.leave == 0.0 && self.stage.enter < ARRIVE_END && x > -320.0 {
            self.spark_owed += v.abs() * dt;
            let rear = self.rear();
            let floor_y = self.floor_y();
            let rnd = Particles::rnd;
            while self.spark_owed > 26.0 {
                self.spark_owed -= 26.0;
                let p = Spawn {
                    x: rear,
                    y: floor_y + rnd(4.0, 14.0),
                    vx: rnd(-260.0, -60.0),
                    vy: rnd(-200.0, -40.0),
                    gravity: Some(700.0),
                    life: rnd(0.3, 0.5),
                    size: js_round(rnd(16.0, 24.0)),
                    orient: true,
                    ..Spawn::default()
                };
                self.bits.emit(SPARK, p);
            }
        }

        // Now and then while open, lightning strikes it.
        if self.stage.active && self.stage.enter >= 1.0 && self.stage.leave == 0.0 {
            self.next_strike -= dt;
            if self.next_strike <= 0.0 {
                self.next_strike = Particles::rnd(2.2, 4.2);
                self.strike_border(0.0, -0.08, 1.08);
            }
        }

        if !self.was_stopped && self.stage.enter >= ARRIVE_END * 0.94 && self.stage.leave == 0.0 {
            self.stopped();
        }
        if !self.was_leaving && self.stage.leave > 0.0 && !self.stage.active {
            self.launched();
        }
        self.was_stopped = self.stage.enter >= ARRIVE_END * 0.94;
        self.was_leaving = self.stage.leave > 0.0;

        // The particles' own clocks tick after the stage's.
        self.behind.advance(real_dt);
        self.bits.advance(real_dt);
    }

    fn render(&mut self, frame: &mut Frame) {
        self.stage_width = frame.size.0 as f64;
        self.has_stage_width = true;

        let pr = self.panel_rect;
        let (enter, leave, sim_time) = (self.stage.enter, self.stage.leave, self.stage.clock.sim_time);
        let span = LauncherStage::span;
        let rear = self.rear();
        let floor_y = self.floor_y();

        // 1. Around the panel: speed lines, crackle, strikes, skid marks, and fire.
        let lines = span(enter, 0.0, 0.12) * (1.0 - span(leave, 0.5, 1.0));
        let calm = if leave > 0.0 { 1.0 - span(leave, 0.0, 0.3) } else { span(enter, ARRIVE_END, 1.0) };
        let standing = leave == 0.0 && calm >= 1.0;
        let from_x = (pr.x as f64 - 700.0).max(0.0);
        let (tx, ty, tw, th) = if standing {
            (from_x as f32, pr.y - 50.0, (pr.x as f64 + pr.w as f64 + 50.0 - from_x) as f32, pr.h + 100.0)
        } else {
            (0.0, 0.0, frame.size.0, frame.size.1)
        };
        let spread = 1.0 + (self.speed.abs() / 900.0).min(2.5);
        let arcs = span(enter, ARRIVE_END, 1.0) * (1.0 - span(leave, 0.0, 0.15));
        let skid = if self.skid_age < 0.0 { if self.drive_x > -300.0 && leave == 0.0 { 1.0 } else { 0.0 } } else { (1.0 - self.skid_age / 1.4).max(0.0) };
        let fire = if self.fire_age < 0.0 { 0.0 } else { (1.0 - (self.fire_age - 0.18) / 0.42).clamp(0.0, 1.0) };
        self.track.visible = lines > 0.0 || skid > 0.0 || fire > 0.0 || self.hit_a[2] < 0.75 || self.hit_b[2] < 0.75;
        self.track
            .set_rect(tx, ty, tw, th)
            .set("offset", (tx, ty))
            .set("resolution", (tw, th))
            .set("screenWidth", frame.size.0)
            .set("time", sim_time as f32)
            .set("rect", Rect::new((pr.x as f64 + self.drive_x) as f32, pr.y, pr.w, pr.h))
            .set("radius", self.panel_radius)
            .set("lines", lines as f32)
            .set("calm", calm as f32)
            .set("spread", spread as f32)
            .set("travel", (self.travel % 1e6) as f32)
            .set("arcs", arcs as f32)
            .set("skid", skid as f32)
            .set("skidSpan", ((pr.x as f64 - 260.0) as f32, rear as f32))
            .set("fire", fire as f32)
            .set("fireSpan", ((pr.x as f64 + pr.w as f64 * 0.2) as f32, rear as f32))
            .set("trackY", floor_y as f32)
            .set("hitA", self.hit_a)
            .set("hitB", self.hit_b);
        for (name, c) in &self.track_colors {
            self.track.set(name, *c);
        }
        frame.draw(&mut [&mut self.track]);

        // 2. Under the racing panel: the starburst it stops in.
        let capturing = self.stage.capturing();
        if capturing {
            self.behind.render(frame);
        }

        // 3. The panel, racing; otherwise the real panel shows.
        let source = self.panel.texture(frame.gpu);
        let py = (pr.y as f64 - 24.0 - pr.h as f64 * 0.25) as f32;
        let ph = (pr.h as f64 * 1.25 + 48.0) as f32;
        let pw = frame.size.0;
        let stretch = self.stretch * if leave > 0.0 { 1.0 } else { 1.0 - span(enter, 0.85, 1.0) };
        self.panel_item.visible = capturing && source.is_some();
        if let Some(tex) = source {
            self.panel_item.set_texture("source", tex, true);
        }
        self.panel_item
            .set_rect(0.0, py, pw, ph)
            .set("origin", (0.0f32, py))
            .set("resolution", (pw, ph))
            .set("rect", pr)
            .set("offset", self.drive_x as f32)
            .set("smear", (self.speed.abs() * 0.05).min(420.0) as f32)
            .set("dir", if self.speed >= 0.0 { 1.0f32 } else { -1.0f32 })
            .set("lean", self.lean as f32)
            .set("stretch", stretch as f32)
            .set("heat", (self.speed.abs() / 1600.0).min(1.0) as f32);
        for (name, c) in &self.panel_colors {
            self.panel_item.set(name, *c);
        }
        frame.draw(&mut [&mut self.panel_item]);

        // 4. Particles over the panel: sparks, tire smoke, lightning strikes, and glint.
        self.bits.render(frame);
    }

    fn animating(&self) -> bool {
        !self.stage.exit_done
    }

    fn finished(&self) -> bool {
        self.stage.exit_done
    }
}
