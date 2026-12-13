//! An effect and the frame it draws into, on a texture or over a Slint window.
use glow::HasContext;

use crate::themes::fx::gpu::{Gpu, Saved, Texture};
use crate::themes::fx::item::{Rect, ShaderItem};

/// An effect: Rust state stepping like its QML original, drawn with ShaderItems.
pub trait Effect {
    /// Steps by `dt` seconds of real time (the effect's EffectClock scales and caps it).
    fn advance(&mut self, dt: f64);
    /// Draws the current state.
    fn render(&mut self, frame: &mut Frame);
    /// True while another frame would differ from the last.
    fn animating(&self) -> bool;
    /// The frames per second it ticks at (0: with every frame the display shows).
    fn set_frame_rate(&mut self, _fps: u32) {}
    /// True once the effect has ended (as closingFinished/finished); drop it.
    fn finished(&self) -> bool {
        false
    }
}

/// A launcher transition, driven as Speshell's launcher host drives LauncherStage.
pub trait LauncherEffect: Effect {
    /// The launcher panel as the CPU shell drew it, premultiplied RGBA8 rows (any scale).
    /// Call again while `capturing()` when it changes.
    fn set_panel_image(&mut self, pixels: &[u8], width: u32, height: u32);
    fn set_panel_rect(&mut self, rect: Rect);
    /// False once the launcher closes; true again if it reopens during the exit.
    fn set_active(&mut self, active: bool);
    /// While true, the host hides its own panel: the transition draws it.
    fn capturing(&self) -> bool;
    /// closingFinished: the exit is done; hide the launcher and drop the transition.
    fn closing_finished(&self) -> bool;
}

/// A theme's interactions (Interactions.qml) over a window: brief effects where the user's
/// hand is on a control. Points and rects are in the window's logical px.
pub trait InteractionEffect: Effect {
    /// A slider's knob, centered at `at`, moved `dx` px under the user's drag or wheel.
    fn slide(&mut self, at: (f32, f32), dx: f32);
    /// The user let go of a slider's knob, centered at `at`.
    fn release(&mut self, at: (f32, f32));
    /// The user picked what fills `area`, clicking at `at` (its middle from the keyboard).
    fn pick(&mut self, area: Rect, at: (f32, f32));
    /// The user turned the switch filling `area` on or off.
    fn toggle(&mut self, area: Rect, on: bool);
}

/// A clock face, driven as common/Face.qml is.
pub trait ClockEffect: Effect {
    fn set_time(&mut self, hours: i32, minutes: i32, seconds: i32);
    fn set_running(&mut self, running: bool);
}

/// A theme's effect, chosen when the shell starts (see fx::Theme).
impl<E: Effect + ?Sized> Effect for Box<E> {
    fn advance(&mut self, dt: f64) {
        (**self).advance(dt);
    }
    fn render(&mut self, frame: &mut Frame) {
        (**self).render(frame);
    }
    fn animating(&self) -> bool {
        (**self).animating()
    }
    fn set_frame_rate(&mut self, fps: u32) {
        (**self).set_frame_rate(fps);
    }
    fn finished(&self) -> bool {
        (**self).finished()
    }
}

/// An effect that may not be there (a transition between its runs) draws nothing.
impl<E: Effect> Effect for Option<E> {
    fn advance(&mut self, dt: f64) {
        if let Some(e) = self {
            e.advance(dt);
        }
    }
    fn render(&mut self, frame: &mut Frame) {
        if let Some(e) = self {
            e.render(frame);
        }
    }
    fn animating(&self) -> bool {
        self.as_ref().is_some_and(|e| e.animating())
    }
    fn set_frame_rate(&mut self, fps: u32) {
        if let Some(e) = self {
            e.set_frame_rate(fps);
        }
    }
    fn finished(&self) -> bool {
        self.as_ref().is_none_or(|e| e.finished())
    }
}

enum Target<'a> {
    Texture(&'a Texture),
    Window(&'a Saved),
}

/// One frame being drawn. The first draw clears a texture, but preserves Slint's window.
pub struct Frame<'a> {
    pub gpu: &'a Gpu,
    target: Target<'a>,
    /// The target's size in logical px, the units items are placed in.
    pub size: (f32, f32),
    pub scale: f32,
    pub(crate) cleared: bool,
    pub draws: u32,
}

impl<'a> Frame<'a> {
    pub fn new(gpu: &'a Gpu, target: &'a Texture, size: (f32, f32), scale: f32) -> Frame<'a> {
        Frame { gpu, target: Target::Texture(target), size, scale, cleared: false, draws: 0 }
    }

    /// Slint has drawn the window. Blend directly over it, including when drawing a snapshot.
    pub(super) fn overlay(gpu: &'a Gpu, window: &'a Saved, size: (f32, f32), scale: f32) -> Self {
        Frame { gpu, target: Target::Window(window), size, scale, cleared: true, draws: 0 }
    }

    fn bind(&self, tex: &Texture) {
        unsafe {
            self.gpu.gl.bind_framebuffer(glow::FRAMEBUFFER, tex.fbo);
            self.gpu.gl.viewport(0, 0, tex.width as i32, tex.height as i32);
        }
    }

    fn clear(&self) {
        unsafe {
            self.gpu.gl.clear_color(0.0, 0.0, 0.0, 0.0);
            self.gpu.gl.clear(glow::COLOR_BUFFER_BIT);
        }
    }

    /// Draws the visible items, in order, premultiplied over what is there.
    pub fn draw(&mut self, items: &mut [&mut ShaderItem]) {
        // A simulation may have drawn into a separate layer since the previous draw.
        match self.target {
            Target::Texture(tex) => self.bind(tex),
            Target::Window(window) => window.bind(self.gpu),
        }
        if !self.cleared {
            self.clear();
            self.cleared = true;
        }
        for item in items.iter_mut() {
            if item.draw(self.gpu, self.size, matches!(self.target, Target::Window(_))) {
                self.draws += 1;
            }
        }
    }

    /// Draws items into a layer (a float table or a low-resolution field) that later
    /// items sample, as a ShaderEffectSource of a ShaderEffect. `size` is the layer's
    /// logical size, in which these items are placed.
    pub fn draw_into(&mut self, layer: &Texture, size: (f32, f32), items: &mut [&mut ShaderItem]) {
        self.bind(layer);
        self.clear();
        for item in items.iter_mut() {
            item.draw(self.gpu, size, false);
        }
    }
}
