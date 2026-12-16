//! Slider and switch thumbs share input state, a hover glow, motion helpers, and SimpleKnob.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::Color;
use crate::themes::fx::stage::Animated;
use crate::themes::fx::target::Frame;

/// The control a knob sits on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hand {
    pub size: f32,
    pub travel: f32,
    pub checked: bool,
    pub hovered: bool,
    pub pressed: bool,
    pub pointer: (f32, f32),
    pub switch_area: Option<Rect>,
}

/// A theme's slider or switch thumb.
pub trait KnobEffect {
    fn set(&mut self, hand: &Hand);
    fn advance(&mut self, dt: f64);
    fn animating(&self) -> bool;
    fn set_frame_rate(&mut self, fps: u32);
    fn bounds(&self) -> Rect;
    fn render(&mut self, frame: &mut Frame, at: (f32, f32));
}

/// `glow` runs to 1 over 150 ms while pressed or hovered and back after; while `animated`,
/// glowing and checked, an EffectClock gives `time`, 0 otherwise.
pub struct KnobStage {
    pub hand: Hand,
    pub glow: Animated,
    animated: bool,
    clock: Option<EffectClock>,
    frame_rate: u32,
}

impl KnobStage {
    pub fn new(hand: &Hand, animated: bool) -> KnobStage {
        let glow = if hand.pressed || hand.hovered { 1.0 } else { 0.0 };
        let mut stage = KnobStage { hand: *hand, glow: Animated::new(glow, 0.15), animated, clock: None, frame_rate: 0 };
        stage.follow_clock();
        stage
    }

    pub fn set(&mut self, hand: &Hand) {
        self.hand = *hand;
        self.glow.set(if hand.pressed || hand.hovered { 1.0 } else { 0.0 });
        self.follow_clock();
    }

    pub fn set_frame_rate(&mut self, fps: u32) {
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

    pub fn advance(&mut self, dt: f64) {
        self.glow.advance(dt);
        self.follow_clock();
        if let Some(c) = &mut self.clock {
            c.advance(dt);
        }
    }

    pub fn time(&self) -> f32 {
        self.clock.map_or(0.0, |c| c.clock as f32)
    }

    pub fn animating(&self) -> bool {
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

/// Optional motion trail for `SimpleKnob` (drives a single normalized uniform in -1..1).
pub enum KnobTrail {
    None,
    Spring { spring: Spring, uniform: &'static str, scale: f32 },
    Linear { trail: Animated, uniform: &'static str, scale: f32 },
}

impl KnobTrail {
    pub fn spring(travel: f32, k: f32, damping: f32, uniform: &'static str, scale: f32) -> Self {
        Self::Spring { spring: Spring::new(travel, k, damping), uniform, scale }
    }
    pub fn linear(travel: f32, duration: f32, uniform: &'static str, scale: f32) -> Self {
        Self::Linear { trail: Animated::new(travel, duration), uniform, scale }
    }
    fn set(&mut self, to: f32) {
        match self {
            Self::None => {}
            Self::Spring { spring, .. } => spring.set(to),
            Self::Linear { trail, .. } => trail.set(to),
        }
    }
    fn advance(&mut self, dt: f64) {
        match self {
            Self::None => {}
            Self::Spring { spring, .. } => spring.advance(dt),
            Self::Linear { trail, .. } => trail.advance(dt),
        }
    }
    fn running(&self) -> bool {
        match self {
            Self::None => false,
            Self::Spring { spring, .. } => spring.running(),
            Self::Linear { trail, .. } => trail.running(),
        }
    }
    fn apply(&self, item: &mut ShaderItem, travel: f32) {
        let (val, uniform, scale) = match self {
            Self::None => return,
            Self::Spring { spring, uniform, scale } => (spring.value, *uniform, *scale),
            Self::Linear { trail, uniform, scale } => (trail.value, *uniform, *scale),
        };
        item.set(uniform, ((travel - val) / scale).clamp(-1.0, 1.0));
    }
}

pub type KnobLayout = fn(&Hand) -> (Rect, Option<(f32, f32)>, Option<f32>);

/// Data-driven knob shared by themes whose thumb is a single shader over a `KnobStage`
/// with optional animated `dim` and travel trail.
pub struct SimpleKnob {
    stage: KnobStage,
    dim: Option<Animated>,
    trail: KnobTrail,
    roll: f32,
    layout: KnobLayout,
    item: ShaderItem,
}

impl SimpleKnob {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        shader: &'static str,
        colors: impl IntoIterator<Item = (&'static str, Color)>,
        hand: &Hand,
        animated: bool,
        dim_duration: Option<f32>,
        trail: KnobTrail,
        roll: f32,
        layout: KnobLayout,
    ) -> Self {
        Self {
            stage: KnobStage::new(hand, animated),
            dim: dim_duration.map(|d| Animated::new(if hand.checked { 0.0 } else { 1.0 }, d)),
            trail,
            roll,
            layout,
            item: ShaderItem::new(shader).with_colors(colors),
        }
    }
}

impl KnobEffect for SimpleKnob {
    fn set(&mut self, hand: &Hand) {
        self.stage.set(hand);
        if let Some(dim) = &mut self.dim {
            dim.set(if hand.checked { 0.0 } else { 1.0 });
        }
        self.trail.set(hand.travel);
    }

    fn advance(&mut self, dt: f64) {
        self.stage.advance(dt);
        if let Some(dim) = &mut self.dim {
            dim.advance(dt);
        }
        self.trail.advance(dt);
    }

    fn animating(&self) -> bool {
        self.stage.animating() || self.dim.is_some_and(|d| d.running()) || self.trail.running()
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.stage.set_frame_rate(fps);
    }

    fn bounds(&self) -> Rect {
        (self.layout)(&self.stage.hand).0
    }

    fn render(&mut self, frame: &mut Frame, at: (f32, f32)) {
        let h = self.stage.hand;
        let (b, center, back) = (self.layout)(&h);
        let dim = self.dim.map_or(if h.checked { 0.0 } else { 1.0 }, |d| d.value);
        self.item.set_rect(at.0 + b.x, at.1 + b.y, b.w, b.h);
        crate::fx_set!(self.item, "area" => (b.w, b.h), "size" => h.size, "glow" => self.stage.glow.value, "dim" => dim, "time" => self.stage.time());
        if self.roll > 0.0 {
            self.item.set("turn", h.travel / (h.size * self.roll).max(1.0));
        }
        if let Some(c) = center {
            self.item.set("center", c);
        }
        if let Some(r) = back {
            self.item.set("back", r);
        }
        self.trail.apply(&mut self.item, h.travel);
        frame.draw(&mut [&mut self.item]);
    }
}
