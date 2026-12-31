//! A Slint window of the shell's: how it draws, what it asks of the compositor, and what waits for its next frame.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use i_slint_core::{
    InternalToken,
    cursor::{MouseCursorHandling, MouseCursorInner},
    window::{WindowAdapterInternal, WindowInner},
};
use i_slint_renderer_femtovg::{FemtoVGOpenGLRenderer, FemtoVGOpenGLRendererExt, FemtoVGRendererExt, opengl::OpenGLInterface};
use slint::{
    PhysicalSize, PlatformError, Window,
    platform::{
        WindowAdapter, WindowProperties,
        software_renderer::{PremultipliedRgbaColor, RepaintBufferType, SoftwareRenderer, TargetPixel},
    },
};
use smithay_client_toolkit::shell::wlr_layer::Anchor;

use super::{
    LayerSpec,
    cursor::{self, Cursor},
    give_memory_back, gl, mark_sync,
    spec::{WindowKind, next_kind},
};

thread_local! {
    static ADAPTERS: RefCell<Vec<Rc<LayerWindow>>> = const { RefCell::new(Vec::new()) };
}

/// Makes the window Slint asks for, of the kind it is to be.
pub(super) fn create() -> Rc<LayerWindow> {
    let window = LayerWindow::new(next_kind());
    ADAPTERS.with_borrow_mut(|all| all.push(window.clone()));
    mark_sync();
    window
}

pub(super) fn adapters() -> Vec<Rc<LayerWindow>> {
    ADAPTERS.with_borrow(Clone::clone)
}

pub fn adapter_of(window: &Window) -> Option<Rc<LayerWindow>> {
    ADAPTERS.with_borrow(|all| all.iter().find(|w| std::ptr::eq(&w.window, window)).cloned())
}

pub fn update_spec(window: &Window, change: impl FnOnce(&mut LayerSpec)) {
    if let Some(a) = adapter_of(window) {
        a.update_spec(change);
    }
}

/// Makes the parts a window's state asks for now, and lets go of the others, which Slint leaves for its next frame.
pub fn instantiate(window: &Window) {
    WindowInner::from_pub(window).ensure_tree_instantiated();
}

/// Has `home` give the focus to a part of a window that lasts when what had it is gone, as a
/// dismissed row is: the window's keys would reach nothing.
pub fn keep_focus(window: &Window, home: impl Fn() + 'static) {
    if let Some(a) = adapter_of(window) {
        a.home.replace(Some(Box::new(home)));
    }
}

/// Runs `hook` before each of a window's frames; true asks for another.
pub fn add_frame_hook(window: &Window, hook: impl FnMut() -> bool + 'static) {
    if let Some(a) = adapter_of(window) {
        a.frame_hooks.borrow_mut().push(Box::new(hook));
    }
}

/// Lets go of a window, whose surface goes too.
pub fn release(window: &Window) {
    mark_sync();
    ADAPTERS.with_borrow_mut(|all| {
        all.retain(|w| {
            let keep = !std::ptr::eq(&w.window, window);
            if !keep {
                w.visible.set(false);
            }
            keep
        });
    });
}

pub(super) enum Draw {
    Soft(SoftwareRenderer),
    /// The renderer, what it draws to, and whether it has its GL context.
    Gl(FemtoVGOpenGLRenderer, gl::Slot, Cell<bool>),
}

pub struct LayerWindow {
    pub(super) window: Window,
    pub(super) draw: Draw,
    pub(super) needs_redraw: Cell<bool>,
    /// Whether Slint has something new to draw; else a frame is only for the effects over it.
    pub(super) stale: Cell<bool>,
    pub(super) size: Cell<PhysicalSize>,
    pub(super) visible: Cell<bool>,
    pub(super) kind: WindowKind,
    pub(super) spec_dirty: Cell<bool>,
    /// Focuses what lasts in the window.
    home: RefCell<Option<Box<dyn Fn()>>>,
    preferred: Cell<(f32, f32)>,
    frame_hooks: RefCell<Vec<Box<dyn FnMut() -> bool>>>,
    /// Whether its hooks want another frame.
    hook_animating: Cell<bool>,
    pub(super) cursor: Cell<Cursor>,
}

impl LayerWindow {
    fn new(kind: WindowKind) -> Rc<Self> {
        Rc::new_cyclic(|w: &Weak<Self>| Self {
            window: Window::new(w.clone() as Weak<dyn WindowAdapter>),
            draw: if gl::enabled() {
                Draw::Gl(FemtoVGOpenGLRenderer::new_suspended(), Rc::default(), Cell::new(false))
            } else {
                Draw::Soft(SoftwareRenderer::new_with_repaint_buffer_type(RepaintBufferType::NewBuffer))
            },
            needs_redraw: Cell::new(true),
            stale: Cell::new(true),
            size: Cell::new(PhysicalSize::new(0, 0)),
            visible: Cell::new(false),
            kind,
            spec_dirty: Cell::new(false),
            home: RefCell::default(),
            preferred: Cell::new((0.0, 0.0)),
            frame_hooks: RefCell::new(Vec::new()),
            hook_animating: Cell::new(false),
            cursor: Cell::default(),
        })
    }

    /// Gives a GL renderer its context, for which the driver builds or loads its shaders; false
    /// when it has it.
    pub(super) fn set_up(&self) -> bool {
        let Draw::Gl(renderer, slot, ready) = &self.draw else { return false };
        if ready.replace(true) {
            return false;
        }
        let context = gl::Context::new(slot.clone()).expect("EGL");
        context.ensure_current().expect("EGL current");
        renderer.set_opengl_context(context).expect("FemtoVG");
        give_memory_back();
        true
    }

    /// Asks for a frame for an effect `over` what Slint drew, or within it, while the window
    /// shows; false when it doesn't.
    pub fn ask_frame(&self, over: bool) -> bool {
        if self.visible.get() {
            self.stale.set(self.stale.get() || !over);
            self.needs_redraw.set(true);
        }
        self.visible.get()
    }

    pub fn update_spec(&self, change: impl FnOnce(&mut LayerSpec)) {
        if let WindowKind::Layer(spec) = &self.kind {
            change(&mut spec.borrow_mut());
            self.spec_dirty.set(true);
            mark_sync();
        }
    }

    /// Runs the hooks before a frame; whether one wants another.
    pub(super) fn run_hooks(&self) -> bool {
        let hooked = self.frame_hooks.try_borrow_mut().is_ok_and(|mut hooks| hooks.iter_mut().fold(false, |any, h| h() | any));
        self.hook_animating.set(hooked);
        hooked
    }

    pub(super) fn animating(&self) -> bool {
        self.window.has_active_animations() || self.hook_animating.get()
    }

    /// Sees that a key about to come has somewhere to go.
    pub(super) fn find_focus(&self) {
        let lost = WindowInner::from_pub(&self.window).focus_item.borrow().upgrade().is_none();
        if lost && let Some(home) = &*self.home.borrow() {
            home();
        }
    }

    pub(super) fn surface_size(&self) -> (u32, u32) {
        let WindowKind::Layer(spec) = &self.kind else { return (0, 0) };
        let spec = spec.borrow();
        let (pw, ph) = self.preferred.get();
        let (top, right, bottom, left) = spec.room;
        let side = |asked: u32, room: i32, stretched: bool, preferred: f32| match asked {
            0 if stretched => 0,
            0 => (preferred.ceil() as u32).max(1),
            asked => asked + room as u32,
        };
        (
            side(spec.size.0, left + right, spec.anchor.contains(Anchor::LEFT | Anchor::RIGHT), pw),
            side(spec.size.1, top + bottom, spec.anchor.contains(Anchor::TOP | Anchor::BOTTOM), ph),
        )
    }
}

impl WindowAdapter for LayerWindow {
    fn window(&self) -> &Window {
        &self.window
    }
    fn size(&self) -> PhysicalSize {
        self.size.get()
    }
    fn renderer(&self) -> &dyn slint::platform::Renderer {
        match &self.draw {
            Draw::Soft(r) => r,
            Draw::Gl(r, ..) => r,
        }
    }
    fn request_redraw(&self) {
        self.stale.set(true);
        self.needs_redraw.set(true);
    }
    fn set_visible(&self, visible: bool) -> Result<(), PlatformError> {
        if self.visible.replace(visible) != visible {
            mark_sync();
        }
        Ok(())
    }
    fn update_window_properties(&self, properties: WindowProperties<'_>) {
        if !matches!(self.kind, WindowKind::Layer(_)) {
            return;
        }
        let preferred = properties.layout_constraints().preferred;
        let new = (preferred.width, preferred.height);
        if new != self.preferred.get() {
            self.preferred.set(new);
            self.spec_dirty.set(true);
            mark_sync();
        }
    }
    fn internal(&self, _: InternalToken) -> Option<&dyn WindowAdapterInternal> {
        Some(self)
    }
}

impl WindowAdapterInternal for LayerWindow {
    fn set_mouse_cursor(&self, cursor: MouseCursorInner) -> MouseCursorHandling {
        let (mapped, handling) = cursor::map(cursor);
        if self.cursor.replace(mapped) != mapped {
            mark_sync();
        }
        handling
    }
}

/// A pixel as shared memory has it.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct Bgra8 {
    b: u8,
    g: u8,
    r: u8,
    a: u8,
}

impl TargetPixel for Bgra8 {
    fn blend(&mut self, c: PremultipliedRgbaColor) {
        let a = (255 - c.alpha) as u16;
        self.r = (self.r as u16 * a / 255) as u8 + c.red;
        self.g = (self.g as u16 * a / 255) as u8 + c.green;
        self.b = (self.b as u16 * a / 255) as u8 + c.blue;
        self.a = (self.a as u16 * a / 255) as u8 + c.alpha;
    }
    fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Bgra8 { r, g, b, a: 255 }
    }
    fn background() -> Self {
        Bgra8::default()
    }
}
