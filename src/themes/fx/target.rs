//! An effect and the frame it draws into, on a texture or over a Slint window.
use glow::HasContext;

use crate::themes::fx::{
    Look, Rect,
    gpu::{Gpu, Surface, Texture},
    shader::{Packed, Param, Params, Scene, Shader, Source, Sprite},
};

/// An effect advances its state before drawing the next frame.
pub trait Effect {
    /// Steps by `dt` seconds of real time (the effect's EffectClock scales and caps it).
    fn advance(&mut self, dt: f64);
    /// Draws the current state.
    fn render(&mut self, frame: &Frame);
    /// True while another frame would differ from the last.
    fn animating(&self) -> bool;
    /// The frames per second it ticks at (0: with every frame the display shows).
    fn set_frame_rate(&mut self, _fps: u32) {}
    /// True once the effect has ended; drop it.
    fn finished(&self) -> bool {
        false
    }
}

/// A launcher transition driven by the launcher host.
pub trait LauncherEffect: Effect {
    /// The launcher panel as drawn, premultiplied RGBA8 rows (any scale).
    /// Call again while `capturing()` when it changes.
    fn set_panel_image(&mut self, pixels: &[u8], width: u32, height: u32);
    fn set_panel_rect(&mut self, rect: Rect);
    /// False once the launcher closes; true again if it reopens during the exit.
    fn set_active(&mut self, active: bool);
    /// While true, the host hides its own panel: the transition draws it.
    fn capturing(&self) -> bool;
}

/// Brief effects over a control. Points and rectangles are in logical window pixels.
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

impl<E: Effect + ?Sized> Effect for Box<E> {
    fn advance(&mut self, dt: f64) {
        (**self).advance(dt);
    }
    fn render(&mut self, frame: &Frame) {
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

impl<E: Effect> Effect for Option<E> {
    fn advance(&mut self, dt: f64) {
        if let Some(e) = self {
            e.advance(dt);
        }
    }
    fn render(&mut self, frame: &Frame) {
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

/// A frame being drawn, in logical px: a texture's, or a Slint window's over what Slint drew.
/// Each draw goes over the last.
pub struct Frame<'a> {
    pub gpu: &'a Gpu,
    pub size: (f32, f32),
    pub scale: f32,
    surface: Surface,
    /// Whether the surface's first row is its bottom one, as a window's is.
    flipped: bool,
    straight: bool,
}

impl<'a> Frame<'a> {
    pub fn new(gpu: &'a Gpu, target: &Texture, size: (f32, f32), scale: f32) -> Self {
        Frame { gpu, size, scale, surface: target.surface(), flipped: false, straight: false }
    }

    pub(super) fn overlay(gpu: &'a Gpu, window: Surface, size: (f32, f32), scale: f32) -> Self {
        Frame { gpu, size, scale, surface: window, flipped: true, straight: false }
    }

    pub fn cleared(self) -> Self {
        self.surface.bind(&self.gpu.gl);
        unsafe {
            self.gpu.gl.clear_color(0.0, 0.0, 0.0, 0.0);
            self.gpu.gl.clear(glow::COLOR_BUFFER_BIT);
        }
        self
    }

    /// All of what this draws into.
    pub fn whole(&self) -> Rect {
        Rect::new(0.0, 0.0, self.size.0, self.size.1)
    }

    /// Draws in straight alpha, as Slint takes images: each draw writes its color divided by its
    /// alpha, so each pixel must be one draw's over the cleared texture.
    pub fn straight(self) -> Self {
        Self { straight: true, ..self }
    }

    /// A cleared layer to draw into (a float table, a low-resolution field) for later draws to
    /// sample. `size` is its logical size, in which those into it are placed.
    pub fn layer(&self, layer: &Texture, size: (f32, f32)) -> Frame<'a> {
        Frame::new(self.gpu, layer, size, self.scale).cleared()
    }

    /// Fills a table with what a shader works out for each of its texels.
    pub fn fill<S: Shader<Base = ()>>(&self, table: &Texture, shader: S) {
        let layer = self.layer(table, (table.width as f32, table.height as f32));
        layer.replace(shader.at(layer.whole()));
    }

    /// Sets what the draws that follow share.
    pub fn scene(&self, look: &Look, time: f32, panel: Rect, radius: f32) {
        let mut packed = Packed::default();
        let theme = look.palette.for_effects();
        Scene { theme, panel, size: self.size, radius, time, scale: self.scale }.pack(&mut packed);
        (look.theme.colors().mix)(&theme).iter().for_each(|color| color.pack(&mut packed));
        self.gpu.send(glow::UNIFORM_BUFFER, 0, &packed.words);
    }

    pub fn draw<S: Shader>(&self, sprite: Sprite<S>) {
        self.draw_as(sprite, 4, 1, true);
    }

    /// Draws a shader many times, each over the last: with one call for a `[many]` shader.
    pub fn draw_all<S: Shader>(&self, sprites: impl IntoIterator<Item = Sprite<S>>) {
        if !S::SOURCE.many {
            sprites.into_iter().for_each(|s| self.draw(s));
            return;
        }
        let (mut packed, mut count) = (Packed::default(), 0);
        for s in sprites.into_iter().filter(Sprite::shows) {
            packed.draw(s.rect, s.rotation, s.opacity, &s.base, &s.own);
            count += 1;
        }
        self.submit(S::SOURCE, &packed, 4, count, true);
    }

    /// Draws a shader that places its own vertices: `count` strips of `vertices`.
    pub fn draw_mesh<S: Shader>(&self, sprite: Sprite<S>, vertices: i32, count: i32) {
        self.draw_as(sprite, vertices, count, true);
    }

    /// Draws in place of what is there.
    pub fn replace<S: Shader>(&self, sprite: Sprite<S>) {
        self.draw_as(sprite, 4, 1, false);
    }

    fn draw_as<S: Shader>(&self, s: Sprite<S>, vertices: i32, count: i32, blend: bool) {
        if s.shows() {
            let mut packed = Packed::default();
            packed.draw(s.rect, s.rotation, s.opacity, &s.base, &s.own);
            self.submit(S::SOURCE, &packed, vertices, count, blend);
        }
    }

    pub(super) fn submit(&self, source: &'static Source, packed: &Packed, vertices: i32, count: i32, blend: bool) {
        let gpu = self.gpu;
        let Some(program) = (count > 0).then(|| gpu.program(source)).flatten() else { return };
        self.surface.bind(&gpu.gl);
        // The prelude's bindings.
        if source.many {
            gpu.send(glow::SHADER_STORAGE_BUFFER, 0, &packed.words);
        } else {
            gpu.send(glow::UNIFORM_BUFFER, 1, &packed.words);
        }
        let (w, h) = self.size;
        let view = if self.flipped { [2.0 / w, -2.0 / h, -1.0, 1.0] } else { [2.0 / w, 2.0 / h, -1.0, -1.0] };
        let gl = &gpu.gl;
        unsafe {
            for (unit, s) in (0..).zip(&packed.samplers) {
                gl.active_texture(glow::TEXTURE0 + unit);
                gl.bind_texture(glow::TEXTURE_2D, Some(s.texture));
                gl.bind_sampler(unit, Some(gpu.sampler(s.filter)));
            }
            gl.use_program(Some(program));
            // The prelude's locations.
            gl.uniform_4_f32_slice(Some(&glow::NativeUniformLocation(0)), &view);
            gl.uniform_1_i32(Some(&glow::NativeUniformLocation(1)), i32::from(self.straight));
            gl.bind_vertex_array(Some(gpu.vertices));
            for state in [glow::CULL_FACE, glow::SCISSOR_TEST, glow::STENCIL_TEST, glow::DEPTH_TEST] {
                gl.disable(state);
            }
            if blend {
                gl.enable(glow::BLEND);
                gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            } else {
                gl.disable(glow::BLEND);
            }
            gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, vertices, count);
        }
    }
}
