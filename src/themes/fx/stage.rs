//! The common stages effects share, from common/: ClockTime and Face (clock faces),
//! BackdropStage, the knob's hover/press glow (KnobStage), LauncherStage's timing,
//! and WallpaperStage's timing.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::gpu::{Gpu, Texture};
use crate::themes::fx::item::ShaderItem;
use crate::themes::fx::palette::{Color, Palette};
use crate::themes::fx::target::{ClockEffect, Effect, Frame};

/// common/ClockTime.qml: the hands' turns from twelve, the second hand ticking into each
/// second over a fifth of a second, and the ambient `clock`, still while not running.
#[derive(Clone, Debug)]
pub struct ClockTime {
    pub hours: i32,
    pub minutes: i32,
    pub seconds: i32,
    running: bool,
    effect_clock: Option<EffectClock>,
    frame_rate: u32,
    ticked_at: f64,
}

impl Default for ClockTime {
    fn default() -> Self {
        let clock = EffectClock::default();
        ClockTime { hours: 0, minutes: 0, seconds: 0, running: true, effect_clock: Some(clock), frame_rate: clock.frame_rate, ticked_at: -1.0 }
    }
}

impl ClockTime {
    pub fn set_time(&mut self, hours: i32, minutes: i32, seconds: i32) {
        self.hours = hours;
        self.minutes = minutes;
        if seconds != self.seconds {
            self.seconds = seconds;
            self.ticked_at = if self.running { self.time() } else { -1.0 };
        }
    }

    pub fn set_running(&mut self, running: bool) {
        if running != self.running {
            self.running = running;
            self.ticked_at = -1.0;
            // The EffectClock's Loader: a new clock from 0 when it runs again.
            self.effect_clock = running.then(|| EffectClock::new(self.frame_rate, 1.0));
        }
    }

    pub fn set_frame_rate(&mut self, fps: u32) {
        self.frame_rate = fps;
        if let Some(c) = &mut self.effect_clock {
            c.frame_rate = fps;
        }
    }

    pub fn running(&self) -> bool {
        self.running
    }

    pub fn advance(&mut self, dt: f64) {
        if let Some(c) = &mut self.effect_clock {
            c.advance(dt);
        }
    }

    fn time(&self) -> f64 {
        self.effect_clock.map(|c| c.clock).unwrap_or(0.0)
    }

    pub fn clock(&self) -> f32 {
        self.time() as f32
    }

    fn tick(&self) -> f32 {
        let t = if self.ticked_at < 0.0 { 1.0 } else { ((self.time() - self.ticked_at) / 0.2).min(1.0) as f32 };
        1.0 - (1.0 - t).powi(3)
    }

    pub fn hour_turn(&self) -> f32 {
        ((self.hours % 12) as f32 + self.minutes as f32 / 60.0 + self.seconds as f32 / 3600.0) / 12.0
    }

    pub fn minute_turn(&self) -> f32 {
        (self.minutes as f32 + self.seconds as f32 / 60.0) / 60.0
    }

    pub fn second_turn(&self) -> f32 {
        (self.seconds as f32 - 1.0 + self.tick()) / 60.0
    }

    pub fn since_tick(&self) -> f32 {
        if self.ticked_at < 0.0 { 1000.0 } else { (self.time() - self.ticked_at) as f32 }
    }
}

/// A QML `Behavior { NumberAnimation { duration } }`: on a new target, runs linearly from
/// where it is to there over the duration, in real time; `eased` reads it through an easing.
#[derive(Clone, Copy, Debug)]
pub struct Animated {
    pub value: f32,
    from: f32,
    to: f32,
    t: f32,
    duration: f32,
}

impl Animated {
    pub fn new(value: f32, duration: f32) -> Animated {
        Animated { value, from: value, to: value, t: 1.0, duration }
    }

    pub fn set(&mut self, to: f32) {
        if to != self.to {
            self.from = self.value;
            self.to = to;
            self.t = 0.0;
        }
    }

    pub fn advance(&mut self, dt: f64) {
        if self.t < 1.0 {
            self.t = (self.t + dt as f32 / self.duration).min(1.0);
            self.value = self.from + (self.to - self.from) * self.t;
        }
    }

    pub fn running(&self) -> bool {
        self.t < 1.0
    }

    /// Its value with `easing` over the run, as `easing.type` sets it.
    pub fn eased(&self, easing: fn(f32) -> f32) -> f32 {
        self.from + (self.to - self.from) * easing(self.t)
    }
}

/// LauncherStage's capture of the panel (its ShaderEffectSource of `panel`): the host's
/// picture of the panel, premultiplied RGBA8 rows, in a texture brought up to date when
/// the transition draws.
#[derive(Default)]
pub struct PanelCapture {
    pixels: Vec<u8>,
    width: u32,
    height: u32,
    dirty: bool,
    texture: Option<Texture>,
}

impl PanelCapture {
    pub fn set(&mut self, pixels: &[u8], width: u32, height: u32) {
        if (width, height) == (self.width, self.height) {
            self.pixels.copy_from_slice(pixels);
        } else {
            self.pixels = pixels.to_vec();
            (self.width, self.height) = (width, height);
            self.texture = None;
        }
        self.dirty = true;
    }

    /// The panel's texture; None before the host's first picture.
    pub fn texture(&mut self, gpu: &Gpu) -> Option<&Texture> {
        if self.dirty {
            self.dirty = false;
            match &self.texture {
                Some(t) => gpu.write_texture(t, &self.pixels),
                None => self.texture = Some(gpu.texture_rgba(&self.pixels, self.width, self.height)),
            }
        }
        self.texture.as_ref()
    }
}

/// common/LauncherStage.qml's timing: while active, `enter` runs 0..1 over `enter_time`
/// once a reopen mid-exit has run `leave` back to 0; once not, `leave` runs 0..1 over
/// `exit_time`, and `tail_time` after it ends, with nothing `lingering`, it is finished.
#[derive(Clone, Copy, Debug)]
pub struct LauncherStage {
    pub enter_time: f64,
    pub exit_time: f64,
    pub tail_time: f64,
    pub lingering: bool,
    pub active: bool,
    pub enter: f64,
    pub leave: f64,
    pub clock: EffectClock,
    tail_start: f64,
    pub exit_done: bool,
}

impl LauncherStage {
    pub fn new(enter_time: f64, exit_time: f64, tail_time: f64, clock: EffectClock) -> LauncherStage {
        LauncherStage { enter_time, exit_time, tail_time, lingering: false, active: false, enter: 0.0, leave: 0.0, clock, tail_start: 0.0, exit_done: false }
    }

    pub fn set_active(&mut self, active: bool) {
        if active != self.active {
            self.active = active;
            self.exit_done = false;
        }
    }

    pub fn capturing(&self) -> bool {
        self.enter < 1.0 || self.leave > 0.0
    }

    /// Steps; returns the effect's dt for its own `advanced(dt)`, or None when it did not
    /// tick or just finished (nothing may run after closingFinished).
    pub fn advance(&mut self, real_dt: f64) -> Option<f64> {
        let dt = self.clock.advance(real_dt);
        if dt <= 0.0 || self.exit_done {
            return None;
        }
        if self.active {
            if self.leave > 0.0 {
                self.leave = (self.leave - dt / self.exit_time).max(0.0);
            } else {
                self.enter = (self.enter + dt / self.enter_time).min(1.0);
            }
        } else if self.leave < 1.0 {
            self.leave = (self.leave + dt / self.exit_time).min(1.0);
            self.tail_start = self.clock.clock;
        } else if self.clock.clock - self.tail_start >= self.tail_time && !self.lingering {
            self.exit_done = true;
            return None;
        }
        Some(dt)
    }

    pub fn ease(x: f64) -> f64 {
        1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
    }

    pub fn span(x: f64, a: f64, b: f64) -> f64 {
        ((x - a) / (b - a)).clamp(0.0, 1.0)
    }
}

/// common/WallpaperStage.qml's timing: runs `clock` until `duration`, then marks `done`.
#[derive(Clone, Copy, Debug)]
pub struct WallpaperStage {
    pub duration: f64,
    pub done: bool,
    pub clock: EffectClock,
}

impl WallpaperStage {
    pub fn new(duration: f64, clock: EffectClock) -> WallpaperStage {
        WallpaperStage { duration, done: false, clock }
    }

    /// Steps; returns the effect's dt for `advanced(dt)`, or None when it did not tick
    /// or just finished (nothing may run after finished()).
    pub fn advance(&mut self, real_dt: f64) -> Option<f64> {
        let dt = self.clock.advance(real_dt);
        if dt <= 0.0 || self.done {
            return None;
        }
        if self.clock.clock >= self.duration {
            self.done = true;
            return None;
        }
        Some(dt)
    }
}

/// common/Face.qml: a clock face drawn by one shader, the time as the uniforms a face's
/// shader reads (`area`, each hand's turns, `ticking`, `sinceTick`, `time`), its colors
/// and shader set by the theme's face.
pub struct Face {
    pub time: ClockTime,
    /// Where the face's square sits on the target (logical px).
    pub x: f32,
    pub y: f32,
    pub size: f32,
    colors: Vec<(&'static str, Color)>,
    /// The face's own uniforms from the time, as a face binds properties of its own to
    /// Face's (Relâmpago's `secondIndex`).
    pub uniforms: fn(&ClockTime, &mut ShaderItem),
    item: ShaderItem,
}

impl Face {
    pub fn new(shader: &str, colors: Vec<(&'static str, Color)>, x: f32, y: f32, size: f32) -> Face {
        Face { time: ClockTime::default(), x, y, size, colors, uniforms: |_, _| {}, item: ShaderItem::new(shader) }
    }
}

impl ClockEffect for Face {
    /// Hours (0..23), minutes, and seconds, as Speshell sets them once a second.
    fn set_time(&mut self, hours: i32, minutes: i32, seconds: i32) {
        self.time.set_time(hours, minutes, seconds);
    }

    /// False in power saver: hours and minutes only, still.
    fn set_running(&mut self, running: bool) {
        self.time.set_running(running);
    }
}

impl Effect for Face {
    fn set_frame_rate(&mut self, fps: u32) {
        self.time.set_frame_rate(fps);
    }

    fn advance(&mut self, dt: f64) {
        self.time.advance(dt);
    }

    fn render(&mut self, frame: &mut Frame) {
        let t = &self.time;
        self.item
            .set_rect(self.x, self.y, self.size, self.size)
            .set("area", (self.size, self.size))
            .set("hourTurn", t.hour_turn())
            .set("minuteTurn", t.minute_turn())
            .set("secondTurn", t.second_turn())
            .set("ticking", if t.running() { 1.0 } else { 0.0 })
            .set("sinceTick", t.since_tick())
            .set("time", t.clock());
        for (name, c) in &self.colors {
            self.item.set(name, *c);
        }
        (self.uniforms)(&self.time, &mut self.item);
        frame.draw(&mut [&mut self.item]);
    }

    fn animating(&self) -> bool {
        self.time.running()
    }
}

/// common/BackdropStage.qml: a backdrop drawn once behind the bar, its dropdowns, and
/// the launcher, `size` and `cBase` as uniforms, its other colors and shader set by the
/// theme's backdrop. It never animates, so a host renders it once and keeps the pixels.
pub struct BackdropStage {
    pub width: f32,
    pub height: f32,
    base: Color,
    colors: Vec<(&'static str, Color)>,
    item: ShaderItem,
}

impl BackdropStage {
    pub fn new(shader: &str, palette: &Palette, colors: Vec<(&'static str, Color)>, width: f32, height: f32) -> BackdropStage {
        BackdropStage { width, height, base: palette.bg, colors, item: ShaderItem::new(shader) }
    }
}

impl Effect for BackdropStage {
    fn advance(&mut self, _dt: f64) {}

    fn render(&mut self, frame: &mut Frame) {
        self.item.set_rect(0.0, 0.0, self.width, self.height).set("size", (self.width, self.height)).set("cBase", self.base);
        for (name, c) in &self.colors {
            self.item.set(name, *c);
        }
        frame.draw(&mut [&mut self.item]);
    }

    fn animating(&self) -> bool {
        false
    }
}
