//! Slider and switch thumbs share input state, a hover glow, motion helpers, and SimpleKnob.
use crate::themes::fx::{
    Rect,
    clock::EffectClock,
    shader::{Packed, Shader, Source, params},
    stage::Animated,
    target::Frame,
};

/// The control a knob sits on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hand {
    pub size: f32,
    pub travel: f32,
    pub checked: bool,
    pub hovered: bool,
    pub pressed: bool,
    /// Where the pointer is, from its left.
    pub pointer: f32,
    /// The switch around it, from the thumb's top left; none on a slider.
    pub switch_area: Option<Rect>,
}

impl Hand {
    pub fn slides(&self) -> bool {
        self.switch_area.is_none()
    }
}

/// A theme's slider or switch thumb.
pub trait KnobEffect {
    fn set(&mut self, hand: &Hand);
    fn advance(&mut self, dt: f64);
    fn animating(&self) -> bool;
    fn set_frame_rate(&mut self, _fps: u32) {}
    /// The scene's time for it.
    fn time(&self) -> f32 {
        0.0
    }
    /// Where it draws, from the thumb's top left.
    fn bounds(&self) -> Rect;
    /// Draws it with the thumb's top left at `at`.
    fn render(&mut self, frame: &Frame, at: (f32, f32));
}

/// `glow` runs to 1 over 150 ms while pressed or hovered and back after; while `animated`,
/// glowing and checked, an EffectClock gives `time`, 0 otherwise.
struct KnobStage {
    hand: Hand,
    glow: Animated,
    animated: bool,
    clock: Option<EffectClock>,
    frame_rate: u32,
}

impl KnobStage {
    fn new(hand: &Hand, animated: bool) -> KnobStage {
        let glow = if hand.pressed || hand.hovered { 1.0 } else { 0.0 };
        let mut stage = KnobStage { hand: *hand, glow: Animated::new(glow, 0.15), animated, clock: None, frame_rate: 0 };
        stage.follow_clock();
        stage
    }

    fn set(&mut self, hand: &Hand) {
        self.hand = *hand;
        self.glow.set(if hand.pressed || hand.hovered { 1.0 } else { 0.0 });
        self.follow_clock();
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.frame_rate = fps;
        if let Some(c) = &mut self.clock {
            c.frame_rate = fps;
        }
    }

    fn follow_clock(&mut self) {
        let active = self.animated && self.glow.value > 0.0 && self.hand.checked;
        if active != self.clock.is_some() {
            self.clock = active.then(|| EffectClock::new(self.frame_rate, 1.0));
        }
    }

    fn advance(&mut self, dt: f64) {
        self.glow.advance(dt);
        self.follow_clock();
        if let Some(c) = &mut self.clock {
            c.advance(dt);
        }
    }

    fn time(&self) -> f32 {
        self.clock.map_or(0.0, |c| c.clock as f32)
    }

    fn animating(&self) -> bool {
        self.glow.running() || self.clock.is_some()
    }
}

/// A unit-mass spring advancing in 16 ms steps until speed and distance fall below 0.01.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f32,
    to: f32,
    velocity: f32,
    spring: f32,
    damping: f32,
    carry: f64,
}

impl Spring {
    pub fn new(value: f32, spring: f32, damping: f32) -> Spring {
        Spring { value, to: value, velocity: 0.0, spring, damping, carry: 0.0 }
    }

    pub fn set(&mut self, to: f32) {
        self.to = to;
    }

    pub fn advance(&mut self, dt: f64) {
        if !self.running() {
            self.carry = 0.0;
            return;
        }
        self.carry += dt.min(0.1);
        while self.carry >= 0.016 {
            self.carry -= 0.016;
            self.velocity += self.spring * (self.to - self.value) - self.damping * self.velocity;
            self.value += self.velocity * 0.016;
            if self.velocity.abs() < 0.01 && (self.to - self.value).abs() < 0.01 {
                (self.velocity, self.value, self.carry) = (0.0, self.to, 0.0);
                break;
            }
        }
    }

    pub fn running(&self) -> bool {
        self.value != self.to || self.velocity != 0.0
    }
}

/// Move toward the target at `velocity` units per second.
#[derive(Clone, Copy, Debug)]
pub struct Smoothed {
    pub value: f32,
    to: f32,
    velocity: f32,
}

impl Smoothed {
    pub fn new(value: f32, velocity: f32) -> Smoothed {
        Smoothed { value, to: value, velocity }
    }

    pub fn set(&mut self, to: f32) {
        self.to = to;
    }

    pub fn snap(&mut self, to: f32) {
        self.to = to;
        self.value = to;
    }

    pub fn advance(&mut self, dt: f64) {
        let step = self.velocity * dt as f32;
        let diff = self.to - self.value;
        self.value = if diff.abs() <= step { self.to } else { self.value + step * diff.signum() };
    }

    pub fn running(&self) -> bool {
        self.value != self.to
    }
}

/// Easing.OutBack, overshooting by s = 1.70158.
pub fn out_back(t: f32) -> f32 {
    let s = 1.70158;
    let t = t - 1.0;
    t * t * ((s + 1.0) * t + s) + 1.0
}

/// A square of side `size * mult` centered on a `size × size` thumb.
pub fn centered(size: f32, mult: f32) -> Rect {
    let off = size * (0.5 - mult / 2.0);
    Rect::new(off, off, size * mult, size * mult)
}

/// Follows a thumb along its track, behind it while it moves.
pub enum Trail {
    Spring(Spring),
    Linear(Animated),
}

impl Trail {
    fn value(&self) -> f32 {
        match self {
            Self::Spring(s) => s.value,
            Self::Linear(a) => a.value,
        }
    }
    fn set(&mut self, to: f32) {
        match self {
            Self::Spring(s) => s.set(to),
            Self::Linear(a) => a.set(to),
        }
    }
    fn advance(&mut self, dt: f64) {
        match self {
            Self::Spring(s) => s.advance(dt),
            Self::Linear(a) => a.advance(dt),
        }
    }
    fn running(&self) -> bool {
        match self {
            Self::Spring(s) => s.running(),
            Self::Linear(a) => a.running(),
        }
    }
}

params! {
    /// What a `SimpleKnob`'s shader is told, in logical px.
    Thumb {
        /// The thumb's middle, on the frame.
        center: (f32, f32),
        size: f32,
        /// How far it is along its track.
        travel: f32,
        /// How far its trail is behind it.
        lag: f32,
        /// 0 to 1 while pressed or hovered.
        glow: f32,
        /// 1 on a switch that is off.
        dim: f32,
        /// Which way it last went: 1 right, -1 left, and between them while it turns.
        heading: f32,
        /// The switch it is on, on the frame; empty on a slider. A slider's track shows how far it has
        /// come. A switch is only on or off, so what it shows fills all of it alike.
        body: Rect,
    }
}

/// A knob whose thumb is one shader's, told of a `Thumb`.
pub struct SimpleKnob {
    source: &'static Source,
    bounds: fn(&Hand) -> Rect,
    stage: KnobStage,
    dim: Animated,
    heading: Animated,
    trail: Option<Trail>,
}

impl SimpleKnob {
    pub fn new<S: Shader<Base = Thumb>>(hand: &Hand, bounds: fn(&Hand) -> Rect) -> Self {
        Self {
            source: S::SOURCE,
            bounds,
            stage: KnobStage::new(hand, false),
            dim: Animated::new(dim(hand), 0.0),
            heading: Animated::new(1.0, 0.0),
            trail: None,
        }
    }

    /// Runs the scene's time while it glows.
    pub fn animated(mut self) -> Self {
        self.stage = KnobStage::new(&self.stage.hand, true);
        self
    }

    /// Dims over `seconds` instead of at once.
    pub fn dims_over(mut self, seconds: f32) -> Self {
        self.dim = Animated::new(self.dim.value, seconds);
        self
    }

    /// Turns round over `seconds` instead of at once.
    pub fn turns_over(mut self, seconds: f32) -> Self {
        self.heading = Animated::new(self.heading.value, seconds);
        self
    }

    pub fn trailed(mut self, trail: Trail) -> Self {
        self.trail = Some(trail);
        self
    }
}

fn dim(hand: &Hand) -> f32 {
    if hand.checked { 0.0 } else { 1.0 }
}

impl KnobEffect for SimpleKnob {
    fn set(&mut self, hand: &Hand) {
        let moved = hand.travel - self.stage.hand.travel;
        if moved.abs() > 0.4 {
            self.heading.set(moved.signum());
        }
        self.stage.set(hand);
        self.dim.set(dim(hand));
        if let Some(trail) = &mut self.trail {
            trail.set(hand.travel);
        }
    }

    fn advance(&mut self, dt: f64) {
        self.stage.advance(dt);
        self.dim.advance(dt);
        self.heading.advance(dt);
        if let Some(trail) = &mut self.trail {
            trail.advance(dt);
        }
    }

    fn animating(&self) -> bool {
        self.stage.animating() || self.dim.running() || self.heading.running() || self.trail.as_ref().is_some_and(Trail::running)
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.stage.set_frame_rate(fps);
    }

    fn time(&self) -> f32 {
        self.stage.time()
    }

    fn bounds(&self) -> Rect {
        (self.bounds)(&self.stage.hand)
    }

    fn render(&mut self, frame: &Frame, at: (f32, f32)) {
        let (h, b) = (self.stage.hand, self.bounds());
        let thumb = Thumb {
            center: (at.0 + h.size / 2.0, at.1 + h.size / 2.0),
            size: h.size,
            travel: h.travel,
            lag: self.trail.as_ref().map_or(0.0, |t| h.travel - t.value()),
            glow: self.stage.glow.value,
            dim: self.dim.value,
            heading: self.heading.value,
            body: h.switch_area.map_or(Rect::default(), |a| Rect::new(at.0 + a.x, at.1 + a.y, a.w, a.h)),
        };
        let mut packed = Packed::default();
        packed.draw(Rect::new(at.0 + b.x, at.1 + b.y, b.w, b.h), 0.0, 1.0, &thumb, &());
        frame.submit(self.source, &packed, 4, 1, true);
    }
}
