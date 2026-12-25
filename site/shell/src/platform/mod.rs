//! Slint in a page. The page has screens, elements it calls outputs, and each of the shell's windows is a
//! canvas on one, placed as a compositor places a layer surface. They all draw with one WebGL context, on a canvas
//! that never shows, whose picture each then copies to its own.

pub mod clipboard;
mod events;
pub mod gl;
pub mod input_method;
pub mod pictures;
mod screens;

pub use events::*;
pub use screens::{Host, add_screen, host, outputs, paste, scale_of, screen_size, set_host, show_screen, type_text};

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    sync::Mutex,
    time::{Duration, Instant},
};

use i_slint_renderer_femtovg::{FemtoVGOpenGLRenderer, FemtoVGOpenGLRendererExt, FemtoVGRendererExt};
use slint::{
    EventLoopError, PhysicalSize, PlatformError, Window,
    platform::{EventLoopProxy, Platform, WindowAdapter, WindowEvent, WindowProperties},
};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};
use wasm_bindgen::{JsCast, prelude::*};

use screens::Mapped;

/// A wallpaper, for the browser to show.
#[derive(Clone)]
pub struct Paint(pub crate::themes::wallpaper::Source);

#[derive(Clone)]
pub struct LayerSpec {
    pub namespace: String,
    pub layer: Layer,
    pub anchor: Anchor,
    pub size: (u32, u32),
    pub exclusive_zone: i32,
    /// top, right, bottom, left
    pub margin: (i32, i32, i32, i32),
    /// The see-through rim the window draws its shadow in, which the size, margin and zone leave out.
    pub room: (i32, i32, i32, i32),
    pub keyboard: KeyboardInteractivity,
    pub input: bool,
    pub output: Option<String>,
}

impl Default for LayerSpec {
    fn default() -> Self {
        Self {
            namespace: "speshell".into(),
            layer: Layer::Overlay,
            anchor: Anchor::empty(),
            size: (0, 0),
            exclusive_zone: 0,
            margin: (0, 0, 0, 0),
            room: (0, 0, 0, 0),
            keyboard: KeyboardInteractivity::None,
            input: true,
            output: None,
        }
    }
}

enum WindowKind {
    Layer(RefCell<LayerSpec>),
    /// A lock screen, on the output named.
    Lock(String),
}

thread_local! {
    static NEXT_KIND: RefCell<Option<WindowKind>> = const { RefCell::new(None) };
    static ADAPTERS: RefCell<Vec<Rc<LayerWindow>>> = const { RefCell::new(Vec::new()) };
    static SYNC_DIRTY: Cell<bool> = const { Cell::new(true) };
    static LOCKED: Cell<bool> = const { Cell::new(false) };
    static WAKE: RefCell<Option<Wake>> = const { RefCell::new(None) };
}

pub fn give_memory_back() {}

fn mark_sync() {
    SYNC_DIRTY.set(true);
    wake();
}

fn with_kind<T>(kind: WindowKind, create: impl FnOnce() -> T) -> T {
    NEXT_KIND.set(Some(kind));
    let made = create();
    NEXT_KIND.set(None);
    made
}

pub fn with_spec<T>(spec: LayerSpec, create: impl FnOnce() -> T) -> T {
    with_kind(WindowKind::Layer(RefCell::new(spec)), create)
}

pub fn with_lock<T>(output: impl Into<String>, create: impl FnOnce() -> T) -> T {
    with_kind(WindowKind::Lock(output.into()), create)
}

fn adapters() -> Vec<Rc<LayerWindow>> {
    ADAPTERS.with_borrow(Clone::clone)
}

pub fn adapter_of(window: &Window) -> Option<Rc<LayerWindow>> {
    ADAPTERS.with_borrow(|a| a.iter().find(|w| std::ptr::eq(&w.window, window)).cloned())
}

pub fn update_spec(window: &Window, change: impl FnOnce(&mut LayerSpec)) {
    if let Some(a) = adapter_of(window) {
        a.update_spec(change);
    }
}

pub fn release(window: &Window) {
    if let Some(a) = adapter_of(window) {
        a.visible.set(false);
        a.unmap();
        ADAPTERS.with_borrow_mut(|all| all.retain(|w| !Rc::ptr_eq(w, &a)));
    }
    mark_sync();
}

pub fn add_frame_hook(window: &Window, hook: impl FnMut() -> bool + 'static) {
    if let Some(a) = adapter_of(window) {
        a.frame_hooks.borrow_mut().push(Box::new(hook));
    }
}

pub struct LayerWindow {
    window: Window,
    renderer: FemtoVGOpenGLRenderer,
    /// Whether the renderer has its context.
    ready: Cell<bool>,
    needs_redraw: Cell<bool>,
    /// Whether Slint has something new to draw; else a frame is only for the effects over it.
    stale: Cell<bool>,
    /// Whether its last frame asked for another.
    animating: Cell<bool>,
    size: Cell<PhysicalSize>,
    visible: Cell<bool>,
    kind: WindowKind,
    spec_dirty: Cell<bool>,
    preferred: Cell<(f32, f32)>,
    frame_hooks: RefCell<Vec<Box<dyn FnMut() -> bool>>>,
    cursor: Cell<&'static str>,
    mapped: RefCell<Option<Mapped>>,
}

impl LayerWindow {
    fn new(kind: WindowKind) -> Rc<Self> {
        Rc::new_cyclic(|w: &Weak<Self>| Self {
            window: Window::new(w.clone() as Weak<dyn WindowAdapter>),
            renderer: FemtoVGOpenGLRenderer::new_suspended(),
            ready: Cell::new(false),
            needs_redraw: Cell::new(true),
            stale: Cell::new(true),
            animating: Cell::new(false),
            size: Cell::new(PhysicalSize::new(0, 0)),
            visible: Cell::new(false),
            kind,
            spec_dirty: Cell::new(false),
            preferred: Cell::new((0.0, 0.0)),
            frame_hooks: RefCell::new(Vec::new()),
            cursor: Cell::new("default"),
            mapped: RefCell::new(None),
        })
    }

    /// Asks for a frame for an effect `over` what Slint drew, or within it, while the window
    /// shows; false when it doesn't.
    pub fn ask_frame(&self, over: bool) -> bool {
        if self.visible.get() {
            self.stale.set(self.stale.get() || !over);
            self.needs_redraw.set(true);
            wake();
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

    fn set_up(&self) {
        if !self.ready.replace(true) {
            self.renderer.set_opengl_context(gl::canvas()).expect("FemtoVG");
        }
    }

    /// Whether the window is on a screen the visitor sees.
    fn on_show(&self) -> bool {
        self.mapped.borrow().as_ref().is_some_and(|m| m.screen.shown.get())
    }

    fn render(&self) {
        let PhysicalSize { width: w, height: h } = self.size.get();
        if w == 0 || h == 0 {
            return;
        }
        let hooked = self.frame_hooks.try_borrow_mut().is_ok_and(|mut hooks| hooks.iter_mut().fold(false, |any, h| h() | any));
        self.needs_redraw.set(false);
        if !self.visible.get() {
            return;
        }
        self.set_up();
        gl::fit(w, h);
        let stale = self.stale.replace(false) || self.window.has_active_animations();
        let over = !stale && adapter_of(&self.window).is_some_and(|a| crate::themes::fx::host::draw_over(&a, &gl::Target));
        if !over && self.renderer.render().is_err() {
            self.stale.set(true);
            return;
        }
        self.animating.set(hooked || self.window.has_active_animations());
        if let Some(m) = &*self.mapped.borrow() {
            gl::copy_to(&m.picture, w, h);
        }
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
        &self.renderer
    }
    fn request_redraw(&self) {
        self.stale.set(true);
        self.needs_redraw.set(true);
        wake();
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
        if self.preferred.replace(new) != new {
            self.spec_dirty.set(true);
            mark_sync();
        }
    }
    fn internal(&self, _: i_slint_core::InternalToken) -> Option<&dyn i_slint_core::window::WindowAdapterInternal> {
        Some(self)
    }
}

impl i_slint_core::window::WindowAdapterInternal for LayerWindow {
    fn set_mouse_cursor(&self, cursor: i_slint_core::cursor::MouseCursorInner) -> i_slint_core::cursor::MouseCursorHandling {
        use i_slint_core::{
            cursor::{MouseCursorHandling, MouseCursorInner},
            items::BuiltInMouseCursor as C,
        };
        let name = match cursor {
            MouseCursorInner::BuiltIn(C::None) => "none",
            MouseCursorInner::BuiltIn(C::Pointer) => "pointer",
            MouseCursorInner::BuiltIn(C::Text) => "text",
            MouseCursorInner::BuiltIn(C::Move) => "move",
            MouseCursorInner::BuiltIn(C::Grab) => "grab",
            MouseCursorInner::BuiltIn(C::Grabbing) => "grabbing",
            MouseCursorInner::BuiltIn(C::ColResize) => "col-resize",
            MouseCursorInner::BuiltIn(C::RowResize) => "row-resize",
            MouseCursorInner::BuiltIn(C::EwResize) => "ew-resize",
            MouseCursorInner::BuiltIn(C::NsResize) => "ns-resize",
            MouseCursorInner::BuiltIn(C::NotAllowed) => "not-allowed",
            _ => "default",
        };
        if self.cursor.replace(name) != name
            && let Some(m) = &*self.mapped.borrow()
        {
            let _ = m.hit.style().set_property("cursor", name);
        }
        MouseCursorHandling::Platform
    }
}

struct Page {
    start: Instant,
}

/// What other parts of Slint post, run on the next turn.
#[derive(Clone)]
struct Post;

static POSTED: Mutex<Vec<Box<dyn FnOnce() + Send>>> = Mutex::new(Vec::new());

impl EventLoopProxy for Post {
    fn quit_event_loop(&self) -> Result<(), EventLoopError> {
        Ok(())
    }
    fn invoke_from_event_loop(&self, event: Box<dyn FnOnce() + Send>) -> Result<(), EventLoopError> {
        POSTED.lock().expect("one thread").push(event);
        wake();
        Ok(())
    }
}

impl Platform for Page {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = LayerWindow::new(NEXT_KIND.take().unwrap_or_else(|| WindowKind::Layer(RefCell::default())));
        ADAPTERS.with_borrow_mut(|a| a.push(window.clone()));
        mark_sync();
        Ok(window)
    }
    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(Post))
    }
    fn set_clipboard_text(&self, text: &str, clipboard: slint::platform::Clipboard) {
        clipboard::copy(text, clipboard);
    }
    fn clipboard_text(&self, _: slint::platform::Clipboard) -> Option<String> {
        clipboard::text()
    }
}

/// The page's own loop: a turn now, a turn when the next timer is due, and frames while something moves.
struct Wake {
    turn: Closure<dyn FnMut()>,
    frame: Closure<dyn FnMut()>,
    turning: Cell<bool>,
    framing: Cell<bool>,
    timer: Cell<Option<i32>>,
}

fn window() -> web_sys::Window {
    web_sys::window().expect("a page")
}

pub fn init() {
    slint::platform::set_platform(Box::new(Page { start: Instant::now() })).expect("Slint platform");
    let next = Closure::new(|| {
        WAKE.with_borrow(|w| w.as_ref().expect("started").turning.set(false));
        turn(false);
    });
    let frame = Closure::new(|| {
        WAKE.with_borrow(|w| w.as_ref().expect("started").framing.set(false));
        turn(true);
    });
    WAKE.set(Some(Wake { turn: next, frame, turning: Cell::new(false), framing: Cell::new(false), timer: Cell::new(None) }));
}

/// Has the loop turn soon.
pub fn wake() {
    WAKE.with_borrow(|w| {
        if let Some(w) = w
            && !w.turning.replace(true)
        {
            let _ = window().set_timeout_with_callback(w.turn.as_ref().unchecked_ref());
        }
    });
}

fn turn(painting: bool) {
    slint::platform::update_timers_and_animations();
    for _ in 0..8 {
        let posted = std::mem::take(&mut *POSTED.lock().expect("one thread"));
        for f in posted {
            f();
        }
        for (_, f) in take_asked() {
            f();
        }
        if screens::take_changed() {
            emit_outputs_changed();
        }
        sync();
        if !asked() && !SYNC_DIRTY.get() && POSTED.lock().expect("one thread").is_empty() {
            break;
        }
    }
    if painting {
        for a in adapters() {
            if a.animating.replace(false) {
                a.needs_redraw.set(true);
            }
            if a.needs_redraw.get() && a.on_show() {
                a.render();
            }
        }
        // What drawing changed: a window that hid, or one of another size.
        sync();
    }
    let moving = adapters().iter().any(|a| (a.needs_redraw.get() || a.animating.get()) && a.on_show());
    WAKE.with_borrow(|w| {
        let w = w.as_ref().expect("started");
        if moving && !w.framing.replace(true) {
            let _ = window().request_animation_frame(w.frame.as_ref().unchecked_ref());
        }
        if let Some(old) = w.timer.take() {
            window().clear_timeout_with_handle(old);
        }
        if let Some(next) = slint::platform::duration_until_next_timer_update() {
            let wait = next.as_millis().min(60_000) as i32;
            w.timer.set(window().set_timeout_with_callback_and_timeout_and_arguments_0(w.turn.as_ref().unchecked_ref(), wait).ok());
        }
    });
}

/// Maps, unmaps and places windows as they ask.
fn sync() {
    if !SYNC_DIRTY.replace(false) {
        return;
    }
    for a in adapters() {
        let want = a.visible.get();
        let output = match &a.kind {
            WindowKind::Lock(_) if !LOCKED.get() => None,
            WindowKind::Lock(output) => Some(output.clone()),
            WindowKind::Layer(spec) => spec.borrow().output.clone().or_else(|| outputs().into_iter().next()),
        };
        let screen = output.filter(|_| want).and_then(|name| screens::named(&name));
        let moved = a.mapped.borrow().as_ref().is_some_and(|m| screen.as_ref().is_none_or(|s| !Rc::ptr_eq(s, &m.screen)));
        if moved {
            a.unmap();
        }
        if let Some(screen) = screen
            && a.mapped.borrow().is_none()
        {
            a.map(screen);
            a.spec_dirty.set(true);
        }
    }
    // Who takes room from a screen comes before who is placed in what is left.
    let reserved = screens::reserve();
    for a in adapters() {
        if a.mapped.borrow().is_some() && (a.spec_dirty.replace(false) || reserved) {
            a.place();
        }
    }
    screens::focus();
}

pub fn lock_session() {
    ask(None, || {
        LOCKED.set(true);
        mark_sync();
        slint::Timer::single_shot(Duration::ZERO, || emit_lock(&LockEvent::Locked));
    });
}

pub fn unlock_session() {
    ask(None, || {
        LOCKED.set(false);
        mark_sync();
        slint::Timer::single_shot(Duration::ZERO, || emit_lock(&LockEvent::Unlocked));
    });
}

fn resize(a: &LayerWindow, (w, h): (f32, f32), scale: f32) {
    if a.window.scale_factor() != scale {
        a.window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: scale });
    }
    let size = slint::LogicalSize::new(w, h);
    let physical = size.to_physical(scale);
    if a.size.replace(physical) != physical {
        a.window.dispatch_event(WindowEvent::Resized { size });
        a.request_redraw();
    }
}
