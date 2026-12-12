//! The knob of Speshell's sliders and switches: what a theme's Knob.qml is told
//! (`Hand`), what every knob does (`KnobEffect`), common/KnobStage.qml's glow and clock, and the
//! animations the knobs' Behaviors run.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::Rect;
use crate::themes::fx::stage::Animated;
use crate::themes::fx::target::Frame;

/// The control a knob sits on, as Speshell binds a Knob's properties.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hand {
    /// The side of the thumb's square, logical px.
    pub size: f32,
    /// The thumb's place along its track, px: it moves only under the user's hand.
    pub travel: f32,
    /// A switch's state; always true on a slider.
    pub checked: bool,
    pub hovered: bool,
    pub pressed: bool,
    /// Where the pointer is over the control, in the square's coordinates.
    pub pointer: (f32, f32),
    /// A switch's whole body in the square's coordinates; None on a slider.
    pub switch_area: Option<Rect>,
}

/// A theme's knob: Rust state following its Knob.qml, drawn with ShaderItems.
pub trait KnobEffect {
    /// The control changed, as the Knob's bindings follow it.
    fn set(&mut self, hand: &Hand);
    /// Steps its animations by `dt` s of real time.
    fn advance(&mut self, dt: f64);
    /// True while another frame would differ from the last.
    fn animating(&self) -> bool;
    /// The frames per second its EffectClock ticks at (0: every frame).
    fn set_frame_rate(&mut self, fps: u32);
    /// What it draws over, in the square's coordinates (it may reach outside the square).
    fn bounds(&self) -> Rect;
    /// Draws it with its square's top-left at `at` on the frame.
    fn render(&mut self, frame: &mut Frame, at: (f32, f32));
}

/// common/KnobStage.qml: `glow` runs to 1 over 150 ms while the knob is pressed or hovered
/// and back after; while `animated`, glowing and checked, an EffectClock gives `time`, 0
/// otherwise (the clock goes with the glow, and the next starts from 0).
pub struct KnobStage {
    pub hand: Hand,
    pub glow: Animated,
    animated: bool,
    clock: Option<EffectClock>,
    frame_rate: u32,
}

impl KnobStage {
    /// A stage for `hand` at rest: its glow where the hand puts it.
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

    // The clock's Loader: active while animated, glowing, and checked.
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

    /// The square's side.
    pub fn size(&self) -> f32 {
        self.hand.size
    }

    pub fn time(&self) -> f32 {
        self.clock.map_or(0.0, |c| c.clock as f32)
    }

    pub fn animating(&self) -> bool {
        self.glow.running() || self.clock.is_some()
    }
}

/// A QML `Behavior { SpringAnimation { spring; damping } }` at mass 1, as Qt steps it: in
/// whole 16 ms steps, the rest carried over, until speed and distance are under 0.01.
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
        self.carry += dt;
        while self.carry >= 0.016 {
            self.carry -= 0.016;
            let diff = self.to - self.value;
            self.velocity += self.spring * diff - self.damping * self.velocity;
            self.value += self.velocity * 0.016;
            if self.velocity.abs() < 0.01 && (self.to - self.value).abs() < 0.01 {
                self.velocity = 0.0;
                self.value = self.to;
                break;
            }
        }
    }

    pub fn running(&self) -> bool {
        self.value != self.to || self.velocity != 0.0
    }
}

/// A QML `Behavior { SmoothedAnimation { velocity } }`: towards its target at `velocity`
/// units a second.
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

    /// Where it heads; it is there at once when `snap`.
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

/// Qt's Easing.OutBack, overshooting by s = 1.70158.
pub fn out_back(t: f32) -> f32 {
    let s = 1.70158;
    let t = t - 1.0;
    t * t * ((s + 1.0) * t + s) + 1.0
}
