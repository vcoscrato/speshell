//! Shared timing, clock faces, and transition runners.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::gpu::{Gpu, Texture};
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::Color;
use crate::themes::fx::particles::Particles;
use crate::themes::fx::target::{Effect, Frame, LauncherEffect};

/// The hands' turns from twelve, the second hand ticking into each second over 0.2 s,
/// and the ambient `clock`, still while not running.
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
        self.effect_clock.map_or(0.0, |c| c.clock)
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

/// Interpolate from the current value to each new target in real time.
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

    pub fn eased(&self, easing: fn(f32) -> f32) -> f32 {
        self.from + (self.to - self.from) * easing(self.t)
    }
}

/// Captures the launcher panel bitmap and uploads it lazily on the GL thread.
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

/// Shared launcher enter/leave/tail timeline.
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

/// Theme-specific body inside `Launcher<T>`, which implements `Effect` and `LauncherEffect`.
pub trait LauncherBody {
    fn set_frame_rate(&mut self, _fps: u32) {}
    fn on_active(&mut self, _active: bool, _stage: &LauncherStage, _rect: Rect) {}
    fn advance(&mut self, real_dt: f64, stage: &mut LauncherStage, _rect: Rect) {
        stage.advance(real_dt);
    }
    fn render(&mut self, frame: &mut Frame, stage: &LauncherStage, panel: Option<&Texture>, rect: Rect, radius: f32);
}

pub struct Launcher<T> {
    pub stage: LauncherStage,
    panel: PanelCapture,
    rect: Rect,
    radius: f32,
    pub body: T,
}

impl<T> Launcher<T> {
    pub fn new(stage: LauncherStage, rect: Rect, radius: f32, body: T) -> Self {
        Self { stage, panel: PanelCapture::default(), rect, radius, body }
    }
}

impl<T: LauncherBody> Effect for Launcher<T> {
    fn set_frame_rate(&mut self, fps: u32) {
        self.stage.clock.frame_rate = fps;
        self.body.set_frame_rate(fps);
    }
    fn advance(&mut self, real_dt: f64) {
        self.body.advance(real_dt, &mut self.stage, self.rect);
    }
    fn render(&mut self, frame: &mut Frame) {
        let panel = self.panel.texture(frame.gpu);
        self.body.render(frame, &self.stage, panel, self.rect, self.radius);
    }
    fn animating(&self) -> bool {
        !self.stage.exit_done
    }
    fn finished(&self) -> bool {
        self.stage.exit_done
    }
}

impl<T: LauncherBody> LauncherEffect for Launcher<T> {
    fn set_panel_image(&mut self, pixels: &[u8], width: u32, height: u32) {
        self.panel.set(pixels, width, height);
    }
    fn set_panel_rect(&mut self, rect: Rect) {
        self.rect = rect;
    }
    fn set_active(&mut self, active: bool) {
        let was = self.stage.active;
        self.stage.set_active(active);
        if active != was {
            self.body.on_active(active, &self.stage, self.rect);
        }
    }
    fn capturing(&self) -> bool {
        self.stage.capturing()
    }
    fn closing_finished(&self) -> bool {
        self.stage.exit_done
    }
}

/// Run `clock` until `duration`, then mark `done`.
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

/// Theme-specific body inside `Wallpaper<T>`, which implements `Effect`.
pub trait WallpaperBody {
    fn set_frame_rate(&mut self, _fps: u32) {}
    fn advance(&mut self, real_dt: f64, stage: &mut WallpaperStage) {
        stage.advance(real_dt);
    }
    fn render(&mut self, frame: &mut Frame, stage: &WallpaperStage);
}

pub struct Wallpaper<T> {
    pub stage: WallpaperStage,
    pub body: T,
}

impl<T> Wallpaper<T> {
    pub fn new(duration: f64, clock: EffectClock, body: T) -> Self {
        Self { stage: WallpaperStage::new(duration, clock), body }
    }
}

impl<T: WallpaperBody> Effect for Wallpaper<T> {
    fn set_frame_rate(&mut self, fps: u32) {
        self.stage.clock.frame_rate = fps;
        self.body.set_frame_rate(fps);
    }
    fn advance(&mut self, real_dt: f64) {
        self.body.advance(real_dt, &mut self.stage);
    }
    fn render(&mut self, frame: &mut Frame) {
        self.body.render(frame, &self.stage);
    }
    fn animating(&self) -> bool {
        !self.stage.done
    }
    fn finished(&self) -> bool {
        self.stage.done
    }
}

/// Wrapper for particle-only `InteractionEffect` implementations: implements `Effect` once.
pub struct ParticlesOnly<S> {
    pub bits: Particles,
    pub state: S,
}

impl<S: Default> ParticlesOnly<S> {
    pub fn new(bits: Particles) -> Self {
        Self { bits, state: S::default() }
    }
}

impl<S> Effect for ParticlesOnly<S> {
    fn advance(&mut self, dt: f64) {
        self.bits.advance(dt);
    }
    fn render(&mut self, frame: &mut Frame) {
        self.bits.render(frame);
    }
    fn animating(&self) -> bool {
        self.bits.live() > 0
    }
    fn set_frame_rate(&mut self, fps: u32) {
        self.bits.set_frame_rate(fps);
    }
}

/// Center of a switch's thumb for interaction effects.
pub fn switch_thumb(area: Rect, on: bool) -> (f64, f64) {
    let x = if on { area.x + area.w - area.h / 2.0 } else { area.x + area.h / 2.0 };
    (x as f64, (area.y + area.h / 2.0) as f64)
}

/// Travel/time accumulator for periodic particle emission.
#[derive(Clone, Copy, Debug, Default)]
pub struct Owed(pub f64);

impl Owed {
    pub fn drain(&mut self, add: f64, cap: f64, step: f64) -> usize {
        self.0 = (self.0 + add).min(cap);
        let mut n = 0;
        while self.0 >= step {
            self.0 -= step;
            n += 1;
        }
        n
    }

    pub fn trigger(&mut self, add: f64, every: f64) -> bool {
        self.0 += add;
        if self.0 >= every {
            self.0 = 0.0;
            true
        } else {
            false
        }
    }
}

/// A clock face drawn by one shader.
pub struct Face {
    pub time: ClockTime,
    pub x: f32,
    pub y: f32,
    pub size: f32,
    item: ShaderItem,
}

impl Face {
    pub fn new(shader: &'static str, colors: impl IntoIterator<Item = (&'static str, Color)>, x: f32, y: f32, size: f32) -> Face {
        Face { time: ClockTime::default(), x, y, size, item: ShaderItem::new(shader).with_colors(colors) }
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
        crate::fx_set!(
            self.item.set_rect(self.x, self.y, self.size, self.size),
            "area" => (self.size, self.size), "hourTurn" => t.hour_turn(), "minuteTurn" => t.minute_turn(),
            "secondTurn" => t.second_turn(), "secondIndex" => t.seconds as f32, "ticking" => t.running(),
            "sinceTick" => t.since_tick(), "time" => t.clock(),
        );
        frame.draw(&mut [&mut self.item]);
    }

    fn animating(&self) -> bool {
        self.time.running()
    }
}
