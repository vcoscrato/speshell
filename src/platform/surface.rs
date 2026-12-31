//! The windows' surfaces: what each asks of the compositor, the size and scale it is given, and its frames.

use std::rc::Rc;
#[cfg(feature = "diagnostics")]
use std::time::Instant;

use i_slint_core::window::WindowInner;
use i_slint_renderer_femtovg::FemtoVGOpenGLRenderer;
use slint::{
    PhysicalSize,
    platform::{WindowAdapter, WindowEvent, software_renderer::SoftwareRenderer},
};
use smithay_client_toolkit::{
    compositor::{CompositorState, FrameCallbackData, Region},
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface},
    },
    shm::{Shm, slot::SlotPool},
};
use wayland_client::{
    QueueHandle,
    protocol::{wl_shm, wl_surface::WlSurface},
};

#[cfg(feature = "diagnostics")]
use super::frames;
use super::{
    LayerSpec, Rect, Shell, give_memory_back, gl,
    lock::LockSurface,
    region,
    scale::{Scaler, scale_surface},
    spec::WindowKind,
    window::{Bgra8, Draw, LayerWindow},
};
use crate::themes::fx::host;

pub(super) enum Role {
    /// A layer surface, and what the compositor was last asked for it.
    Layer(LayerSurface, Terms),
    Lock(LockSurface),
}

impl Role {
    fn wl_surface(&self) -> &WlSurface {
        match self {
            Role::Layer(l, _) => l.wl_surface(),
            Role::Lock(l) => &l.surface,
        }
    }

    /// Answers a lock screen's last configure, as its next commit needs.
    fn ack(&mut self) {
        if let Role::Lock(lock) = self {
            lock.ack_pending();
        }
    }
}

/// A window, and its surface while it has one.
pub(super) struct Surf {
    pub(super) adapter: Rc<LayerWindow>,
    pub(super) mapped: Option<Mapped>,
}

/// A window's surface.
pub(super) struct Mapped {
    // Fields drop in this order: the scaler's objects before the surface they act on.
    scaler: Option<Scaler>,
    pub(super) role: Role,
    pool: Option<SlotPool>,
    output: Option<String>,
    scale: f64,
    /// The logical size, once the compositor configured one.
    size: Option<(u32, u32)>,
    /// The sizes the window took since by itself, which the compositor has yet to answer.
    asked: Vec<(u32, u32)>,
    /// Whether a size the window took waits for the frame it goes along with.
    resized: bool,
    frame_pending: bool,
}

impl Surf {
    /// Gives the window a surface in `role`, on the output named, at its scale.
    pub(super) fn map(&mut self, role: Role, scaler: Option<Scaler>, output: Option<String>, scale: f64) {
        self.mapped = Some(Mapped { scaler, role, pool: None, output, scale, size: None, asked: Vec::new(), resized: false, frame_pending: false });
        self.adapter.spec_dirty.set(false);
    }

    pub(super) fn surface(&self) -> Option<&WlSurface> {
        self.mapped.as_ref().map(|m| m.role.wl_surface())
    }

    pub(super) fn layer(&self) -> Option<&LayerSurface> {
        if let Some(Mapped { role: Role::Layer(layer, _), .. }) = &self.mapped { Some(layer) } else { None }
    }

    pub(super) fn lock(&self) -> Option<&LockSurface> {
        if let Some(Mapped { role: Role::Lock(lock), .. }) = &self.mapped { Some(lock) } else { None }
    }

    pub(super) fn unmap(&mut self) {
        host::let_go(&self.adapter);
        // What GL draws to goes before the surface.
        if let Draw::Gl(_, slot, _) = &self.adapter.draw {
            drop(slot.borrow_mut().take());
        }
        self.mapped = None;
        give_memory_back();
    }

    /// Whether it has its surface on another output than `spec` wants.
    pub(super) fn elsewhere(&self, spec: &LayerSpec) -> bool {
        self.mapped.as_ref().is_some_and(|m| m.output != spec.output)
    }

    /// Whether its surface still waits for a size.
    pub(super) fn unsized_yet(&self) -> bool {
        self.mapped.as_ref().is_some_and(|m| m.size.is_none())
    }

    pub(super) fn rescale(&mut self, scale: f64) {
        if let Some(m) = &mut self.mapped
            && m.scale != scale
        {
            m.scale = scale;
            self.fit();
            self.adapter.request_redraw();
        }
    }

    /// The compositor is ready for the frame after the last.
    pub(super) fn frame_due(&mut self) {
        if let Some(m) = &mut self.mapped {
            m.frame_pending = false;
        }
        self.adapter.needs_redraw.set(true);
    }

    /// Fits the window to its configured size and scale.
    fn fit(&mut self) {
        let Some(Mapped { size: Some((w, h)), scale, scaler, role, pool, .. }) = &mut self.mapped else { return };
        let window = &self.adapter.window;
        if window.scale_factor() != *scale as f32 {
            window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: *scale as f32 });
        }
        let logical = slint::LogicalSize::new(*w as f32, *h as f32);
        *pool = None;
        self.adapter.size.set(logical.to_physical(*scale as f32));
        window.dispatch_event(WindowEvent::Resized { size: logical });
        scale_surface(scaler.as_ref(), role.wl_surface(), (*w, *h), *scale);
    }

    /// Takes the window's changed spec to the compositor. A new size goes along with the first
    /// frame that has it: the compositor moves and resizes a surface at once, so in between it
    /// would show the old picture in the new place.
    pub(super) fn respec(&mut self, spec: &LayerSpec, compositor: &CompositorState) {
        self.adapter.spec_dirty.set(false);
        let asked = self.adapter.surface_size();
        let Some(Mapped { role: Role::Layer(layer, terms), size, .. }) = &mut self.mapped else { return };
        let last = std::mem::replace(terms, Terms::new(spec, asked));
        terms.ask(layer, Some(&last), compositor);
        // A side of 0 is the compositor's to give.
        let next = size.map(|(w, h)| (if asked.0 == 0 { w } else { asked.0 }, if asked.1 == 0 { h } else { asked.1 }));
        if next == *size {
            return layer.commit();
        }
        if let Some(m) = &mut self.mapped {
            (m.size, m.resized) = (next, true);
            m.asked.extend(next);
        }
        self.fit();
        self.adapter.request_redraw();
    }

    /// Takes a configure's logical size; its GL target comes with the next frame, at the
    /// physical size.
    pub(super) fn configure(&mut self, size: (u32, u32)) {
        let Some(m) = &mut self.mapped else { return };
        // The answer to a size the window took, which it may have left again by now.
        if let Some(i) = m.asked.iter().position(|asked| *asked == size) {
            m.asked.drain(..=i);
            return;
        }
        if m.size.replace(size) != Some(size) {
            self.fit();
        }
        self.adapter.request_redraw();
    }

    /// Has the window say what size its next frame is to have, which Slint would tell a frame
    /// late. False when it first has to move to another output.
    fn resize_ahead(&mut self, compositor: &CompositorState) -> bool {
        let adapter = self.adapter.clone();
        let WindowKind::Layer(spec) = &adapter.kind else { return true };
        let waits = self.mapped.as_ref().is_none_or(|m| m.size.is_none() || m.frame_pending);
        if waits || !adapter.needs_redraw.get() || !adapter.stale.get() {
            return true;
        }
        let window = WindowInner::from_pub(&adapter.window);
        window.ensure_tree_instantiated();
        window.update_window_properties();
        if adapter.spec_dirty.get() && adapter.visible.get() {
            if self.elsewhere(&spec.borrow()) {
                return false;
            }
            self.respec(&spec.borrow(), compositor);
        }
        true
    }

    /// Draws the window's next frame, if it is due.
    pub(super) fn render(&mut self, compositor: &CompositorState, shm: &Shm, qh: &QueueHandle<Shell>) {
        if !self.resize_ahead(compositor) {
            return;
        }
        let (Some(m), adapter) = (&mut self.mapped, &self.adapter) else { return };
        let size = adapter.size.get();
        if m.size.is_none() || (m.frame_pending && !m.resized) || !adapter.needs_redraw.get() || size.width == 0 || size.height == 0 {
            return;
        }
        let hooked = adapter.run_hooks();
        adapter.needs_redraw.set(false);
        m.resized = false;
        if !adapter.visible.get() {
            return;
        }
        let goes_on = hooked || adapter.window.has_active_animations();
        match &adapter.draw {
            Draw::Gl(renderer, slot, _) => m.draw_with_gl(adapter, renderer, slot, goes_on, qh),
            Draw::Soft(renderer) => m.draw_in_memory(adapter, renderer, goes_on, shm, qh),
        }
    }
}

impl Mapped {
    /// Has the compositor tell, once it has the frame about to be committed, when it is ready for another.
    fn ask_frame(&mut self, qh: &QueueHandle<Shell>) {
        let surface = self.role.wl_surface();
        surface.frame(qh, FrameCallbackData(surface.clone()));
        self.frame_pending = true;
    }

    /// Draws a frame, after which another comes if it `goes_on`. Swapping the buffers commits it.
    fn draw_with_gl(&mut self, adapter: &Rc<LayerWindow>, renderer: &FemtoVGOpenGLRenderer, slot: &gl::Slot, goes_on: bool, qh: &QueueHandle<Shell>) {
        let PhysicalSize { width, height } = adapter.size.get();
        adapter.set_up();
        if slot.borrow().is_none() {
            let Some(target) = gl::Target::new(self.role.wl_surface(), width, height) else { return };
            slot.replace(Some(target));
        }
        self.role.ack();
        if goes_on {
            self.ask_frame(qh);
        }
        #[cfg(feature = "diagnostics")]
        let start = Instant::now();
        let stale = adapter.stale.replace(false) || adapter.window.has_active_animations();
        let over = !stale && slot.borrow().as_ref().is_some_and(|target| host::draw_over(adapter, target));
        if !over && renderer.render().is_err() {
            adapter.stale.set(true);
            self.frame_pending = false;
            self.role.wl_surface().commit();
            return;
        }
        #[cfg(feature = "diagnostics")]
        frames::record(&adapter.kind, start.elapsed(), (width, height));
        // Drawing it may have started an animation.
        if !self.frame_pending && adapter.window.has_active_animations() {
            self.ask_frame(qh);
            self.role.wl_surface().commit();
        }
    }

    /// Draws and commits a frame, after which another comes if it `goes_on`.
    fn draw_in_memory(&mut self, adapter: &LayerWindow, renderer: &SoftwareRenderer, goes_on: bool, shm: &Shm, qh: &QueueHandle<Shell>) {
        let PhysicalSize { width, height } = adapter.size.get();
        let (w, h) = (width as i32, height as i32);
        let pool = self.pool.get_or_insert_with(|| SlotPool::new((width * height * 4 * 2) as usize, shm).expect("shm pool"));
        let Ok((buffer, canvas)) = pool.create_buffer(w, h, w * 4, wl_shm::Format::Argb8888) else { return };
        // SAFETY: a pixel is four bytes, whose values and place in memory are all fine.
        let pixels: &mut [Bgra8] = unsafe { std::slice::from_raw_parts_mut(canvas.as_mut_ptr().cast(), canvas.len() / 4) };
        #[cfg(feature = "diagnostics")]
        let start = Instant::now();
        renderer.render(pixels, width as usize);
        #[cfg(feature = "diagnostics")]
        frames::record(&adapter.kind, start.elapsed(), (width, height));
        self.role.wl_surface().damage_buffer(0, 0, w, h);
        if buffer.attach_to(self.role.wl_surface()).is_ok() {
            if goes_on {
                self.ask_frame(qh);
            }
            self.role.ack();
            self.role.wl_surface().commit();
        }
    }
}

impl Drop for Surf {
    fn drop(&mut self) {
        self.unmap();
    }
}

/// What a layer surface asks of the compositor.
pub(super) struct Terms {
    layer: Layer,
    anchor: Anchor,
    size: (u32, u32),
    exclusive_zone: i32,
    margin: (i32, i32, i32, i32),
    keyboard: KeyboardInteractivity,
    /// The part that takes the pointer; None for all of it.
    input: Option<Vec<Rect>>,
}

impl Terms {
    pub(super) fn new(spec: &LayerSpec, size: (u32, u32)) -> Self {
        let (margin, (top, right, bottom, left)) = (spec.margin, spec.room);
        // The compositor counts the margin in the zone, so what the rim takes off one goes to the other.
        let rim = if spec.anchor.contains(Anchor::TOP | Anchor::BOTTOM) {
            left
        } else if spec.anchor.contains(Anchor::TOP) {
            top
        } else {
            bottom
        };
        // A side the compositor gives the length of has no rim across it: past any screen will do.
        let within = |length: u32, rims: i32| if length == 0 { 1 << 16 } else { length as i32 - rims };
        Self {
            layer: spec.layer,
            anchor: spec.anchor,
            size,
            exclusive_zone: if spec.exclusive_zone > 0 { spec.exclusive_zone + rim } else { spec.exclusive_zone },
            margin: (margin.0 - top, margin.1 - right, margin.2 - bottom, margin.3 - left),
            keyboard: spec.keyboard,
            input: if !spec.input {
                Some(Vec::new())
            } else if spec.room != (0, 0, 0, 0) {
                Some(vec![(left, top, within(size.0, left + right), within(size.1, top + bottom))])
            } else {
                None
            },
        }
    }

    /// Asks for what is new since `last`. Hyprland takes even the same keyboard terms as a reason to look
    /// for the focus again, and lets go of the mouse's buttons as it does.
    pub(super) fn ask(&self, layer: &LayerSurface, last: Option<&Self>, compositor: &CompositorState) {
        if last.is_none_or(|l| l.layer != self.layer) {
            layer.set_layer(self.layer);
        }
        if last.is_none_or(|l| l.anchor != self.anchor) {
            layer.set_anchor(self.anchor);
        }
        if last.is_none_or(|l| l.size != self.size) {
            layer.set_size(self.size.0, self.size.1);
        }
        if last.is_none_or(|l| l.exclusive_zone != self.exclusive_zone) {
            layer.set_exclusive_zone(self.exclusive_zone);
        }
        if last.is_none_or(|l| l.margin != self.margin) {
            let (top, right, bottom, left) = self.margin;
            layer.set_margin(top, right, bottom, left);
        }
        if last.is_none_or(|l| l.keyboard != self.keyboard) {
            layer.set_keyboard_interactivity(self.keyboard);
        }
        if last.is_none_or(|l| l.input != self.input) {
            let input = self.input.as_ref().and_then(|rects| region(compositor, rects));
            layer.wl_surface().set_input_region(input.as_ref().map(Region::wl_region));
        }
    }
}
