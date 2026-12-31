//! Slint on Wayland layer shell, drawn with GL or on the CPU when EGL can't start.

mod activation;
mod capture;
pub mod clipboard;
mod cursor;
mod event_loop;
mod follow;
#[cfg(feature = "diagnostics")]
pub mod frames;
mod gamma;
pub mod gl;
mod idle;
pub mod input_method;
mod listeners;
mod lock;
pub mod proxy;
mod seat;
mod spec;
mod wallpaper;

pub use capture::{Shot, capture, sweep};
pub use event_loop::{
    activation_token, caps_lock, gamma_supported, init, lock_session, lock_supported, on_exit, outputs, scale_of, screen_origin, screen_size, set_dim,
    set_night_light, set_wallpaper, settled, unlock_session,
};
pub use follow::{Follow, follow_pointer};
pub use idle::{IdleWatch, idle_inhibit_supported, idle_inhibited, idle_inhibitor_active, idle_notify_supported, set_idle_inhibited, watch_idle};
pub use listeners::{
    LockEvent, Rect, Shade, on_back, on_caps_lock, on_clicked, on_closed, on_dim_clicked, on_gamma_failed, on_lock, on_outputs_changed, on_placed,
    on_wallpaper_shown,
};
pub use spec::{LayerSpec, with_lock, with_spec};
use spec::{WindowKind, next_kind};
use wallpaper::{Painted, Still};

use std::{
    cell::{Cell, RefCell},
    ffi::CStr,
    fs::File,
    io::{self, Seek, Write},
    os::fd::{AsRawFd, FromRawFd},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use crate::themes::wallpaper::Source;
use i_slint_core::window::WindowInner;
use i_slint_renderer_femtovg::{FemtoVGOpenGLRenderer, FemtoVGOpenGLRendererExt, FemtoVGRendererExt, opengl::OpenGLInterface};
use slint::{
    PhysicalSize, PlatformError, Window,
    platform::{
        Platform, WindowAdapter, WindowEvent, WindowProperties,
        software_renderer::{PremultipliedRgbaColor, RepaintBufferType, SoftwareRenderer, TargetPixel},
    },
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        protocols::wp::idle_inhibit::zv1::client::{zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1, zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1},
        protocols_wlr::{
            gamma_control::v1::client::zwlr_gamma_control_manager_v1::ZwlrGammaControlManagerV1,
            screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{SeatState, keyboard::Modifiers, pointer::ThemedPointer, relative_pointer::RelativePointerState},
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    globals::GlobalList,
    protocol::{wl_buffer::WlBuffer, wl_keyboard, wl_output, wl_seat::WlSeat, wl_shm, wl_shm_pool::WlShmPool, wl_surface::WlSurface},
};
use wayland_protocols::{
    ext::{
        data_control::v1::client::ext_data_control_manager_v1::ExtDataControlManagerV1, idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1,
        session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    },
    wp::{
        fractional_scale::v1::client::{
            wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
            wp_fractional_scale_v1::{self, WpFractionalScaleV1},
        },
        relative_pointer::zv1::client::zwp_relative_pointer_v1::ZwpRelativePointerV1,
        single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
        viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
    },
};
use wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_manager_v2::ZwpInputMethodManagerV2;

thread_local! {
    static ADAPTERS: RefCell<Vec<Rc<LayerWindow>>> = const { RefCell::new(Vec::new()) };
    /// Whether anything `Shell::sync` reconciles changed since it last ran: windows, their
    /// visibility, specs and cursors, outputs, and the session lock.
    static SYNC_DIRTY: Cell<bool> = const { Cell::new(true) };
    static GIVE_BACK: slint::Timer = slint::Timer::default();
}

/// Gives memory back once what leaves much of it unused has settled: starting up, a window
/// closing, a theme's shaders compiling.
pub fn give_memory_back() {
    GIVE_BACK.with(|t| {
        t.start(slint::TimerMode::SingleShot, Duration::from_secs(2), || {
            gl::release_compiler();
            unsafe { libc::malloc_trim(0) };
        })
    });
}

fn mark_sync() {
    SYNC_DIRTY.set(true);
}

fn sync_pending() -> bool {
    SYNC_DIRTY.get()
}

pub fn adapter_of(window: &Window) -> Option<Rc<LayerWindow>> {
    ADAPTERS.with(|a| a.borrow().iter().find(|w| std::ptr::eq(&w.window, window)).cloned())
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

pub fn release(window: &Window) {
    mark_sync();
    ADAPTERS.with(|a| {
        a.borrow_mut().retain(|w| {
            let keep = !std::ptr::eq(&w.window, window);
            if !keep {
                w.visible.set(false);
            }
            keep
        })
    });
}

enum Draw {
    Soft(SoftwareRenderer),
    /// The renderer, what it draws to, and whether it has its GL context.
    Gl(FemtoVGOpenGLRenderer, gl::Slot, Cell<bool>),
}

pub struct LayerWindow {
    window: Window,
    draw: Draw,
    needs_redraw: Cell<bool>,
    /// Whether Slint has something new to draw; else a frame is only for the effects over it.
    stale: Cell<bool>,
    size: Cell<PhysicalSize>,
    visible: Cell<bool>,
    kind: WindowKind,
    spec_dirty: Cell<bool>,
    /// Focuses what lasts in the window.
    home: RefCell<Option<Box<dyn Fn()>>>,
    preferred: Cell<(f32, f32)>,
    frame_hooks: RefCell<Vec<Box<dyn FnMut() -> bool>>>,
    hook_animating: Cell<bool>,
    cursor: Cell<cursor::Cursor>,
}

pub fn add_frame_hook(window: &Window, hook: impl FnMut() -> bool + 'static) {
    if let Some(a) = adapter_of(window) {
        a.frame_hooks.borrow_mut().push(Box::new(hook));
    }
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
            cursor: Cell::new(cursor::Cursor::default()),
        })
    }

    /// Gives a GL renderer its context, for which the driver builds or loads its shaders; false
    /// when it has it.
    fn set_up(&self) -> bool {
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
            let placed = |s: &LayerSpec| (s.anchor, s.size, s.margin, s.output.clone());
            let was = placed(&spec.borrow());
            change(&mut spec.borrow_mut());
            self.spec_dirty.set(true);
            mark_sync();
            let moved = placed(&spec.borrow()) != was;
            if moved && self.visible.get() {
                self.emit_placed();
            }
        }
    }

    fn emit_placed(&self) {
        if let WindowKind::Layer(spec) = &self.kind {
            let namespace = spec.borrow().namespace.clone();
            listeners::emit_placed(&namespace);
        }
    }

    /// Sees that a key about to come has somewhere to go.
    fn find_focus(&self) {
        let lost = WindowInner::from_pub(&self.window).focus_item.borrow().upgrade().is_none();
        if lost && let Some(home) = &*self.home.borrow() {
            home();
        }
    }

    fn surface_size(&self) -> (u32, u32) {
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
            self.emit_placed();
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
            if self.visible.get() {
                self.emit_placed();
            }
        }
    }
    fn internal(&self, _: i_slint_core::InternalToken) -> Option<&dyn i_slint_core::window::WindowAdapterInternal> {
        Some(self)
    }
}

impl i_slint_core::window::WindowAdapterInternal for LayerWindow {
    fn set_mouse_cursor(&self, cursor: i_slint_core::cursor::MouseCursorInner) -> i_slint_core::cursor::MouseCursorHandling {
        let (mapped, handling) = cursor::map(cursor);
        if self.cursor.replace(mapped) != mapped {
            mark_sync();
        }
        handling
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Bgra8 {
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

pub struct SlintPlatform {
    start: Instant,
    proxy: proxy::Proxy,
}

impl SlintPlatform {
    pub fn install() -> (proxy::Proxy, calloop::ping::PingSource) {
        let (proxy, source) = proxy::Proxy::new();
        slint::platform::set_platform(Box::new(SlintPlatform { start: Instant::now(), proxy: proxy.clone() })).expect("Slint platform");
        (proxy, source)
    }
}

impl Platform for SlintPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = LayerWindow::new(next_kind());
        ADAPTERS.with(|a| a.borrow_mut().push(window.clone()));
        mark_sync();
        Ok(window)
    }
    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
    fn run_event_loop(&self) -> Result<(), PlatformError> {
        event_loop::run()
    }
    fn new_event_loop_proxy(&self) -> Option<Box<dyn slint::platform::EventLoopProxy>> {
        Some(Box::new(self.proxy.clone()))
    }
    fn set_clipboard_text(&self, text: &str, clipboard: slint::platform::Clipboard) {
        clipboard::copy(text, clipboard);
    }
    fn clipboard_text(&self, clipboard: slint::platform::Clipboard) -> Option<String> {
        clipboard::paste(clipboard)
    }
}

enum Role {
    /// A layer surface, and what the compositor was last asked for it.
    Layer(LayerSurface, Terms),
    Lock(lock::LockSurface),
}

impl Role {
    fn wl_surface(&self) -> &WlSurface {
        match self {
            Role::Layer(l, _) => l.wl_surface(),
            Role::Lock(l) => &l.surface,
        }
    }
}

struct Surf {
    adapter: Rc<LayerWindow>,
    mapped: Option<Mapped>,
}

/// A window's surface while it has one.
struct Mapped {
    // Fields drop in this order: the scaler's objects before the surface they act on.
    scaler: Option<Scaler>,
    role: Role,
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
    fn surface(&self) -> Option<&WlSurface> {
        self.mapped.as_ref().map(|m| m.role.wl_surface())
    }

    fn layer(&self) -> Option<&LayerSurface> {
        if let Some(Mapped { role: Role::Layer(layer, _), .. }) = &self.mapped { Some(layer) } else { None }
    }

    fn lock(&self) -> Option<&lock::LockSurface> {
        if let Some(Mapped { role: Role::Lock(lock), .. }) = &self.mapped { Some(lock) } else { None }
    }

    fn unmap(&mut self) {
        crate::themes::fx::host::let_go(&self.adapter);
        // What GL draws to goes before the surface.
        if let Draw::Gl(_, slot, _) = &self.adapter.draw {
            drop(slot.borrow_mut().take());
        }
        self.mapped = None;
        give_memory_back();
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
    fn respec(&mut self, spec: &LayerSpec, compositor: &CompositorState) {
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
    fn configure(&mut self, size: (u32, u32)) {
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
}

impl Drop for Surf {
    fn drop(&mut self) {
        self.unmap();
    }
}

struct Scaler {
    viewport: WpViewport,
    fractional: Option<WpFractionalScaleV1>,
}

impl Drop for Scaler {
    fn drop(&mut self) {
        self.viewport.destroy();
        if let Some(f) = &self.fractional {
            f.destroy();
        }
    }
}

fn scaler(viewporter: Option<&WpViewporter>, fractional: Option<&WpFractionalScaleManagerV1>, surface: &WlSurface, qh: &QueueHandle<Shell>) -> Option<Scaler> {
    Some(Scaler {
        viewport: viewporter?.get_viewport(surface, qh, Noop),
        fractional: fractional.map(|f| f.get_fractional_scale(surface, qh, ScaleOf(surface.clone()))),
    })
}

fn scale_surface(scaler: Option<&Scaler>, surface: &WlSurface, (w, h): (u32, u32), scale: f64) {
    match scaler {
        Some(scaler) => scaler.viewport.set_destination(w as i32, h as i32),
        None => surface.set_buffer_scale((scale.round() as i32).max(1)),
    }
}

fn physical((w, h): (u32, u32), scale: f64) -> (u32, u32) {
    let p = slint::LogicalSize::new(w as f32, h as f32).to_physical(scale as f32);
    (p.width, p.height)
}

fn output_scale(outputs: &OutputState, output: &wl_output::WlOutput, viewport: bool) -> f64 {
    let Some(info) = outputs.info(output) else { return 1.0 };
    match (info.modes.iter().find(|m| m.current), info.logical_size) {
        (Some(m), Some((lw, lh))) if viewport && lw > 0 && lh > 0 => (m.dimensions.0.max(m.dimensions.1) as f64 / lw.max(lh) as f64 * 120.0).round() / 120.0,
        _ => info.scale_factor.max(1) as f64,
    }
}

pub struct ScaleOf(WlSurface);
impl smithay_client_toolkit::dispatch2::Dispatch2<WpFractionalScaleV1, Shell> for ScaleOf {
    fn event(&self, shell: &mut Shell, _: &WpFractionalScaleV1, event: wp_fractional_scale_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            shell.rescale(&self.0, scale as f64 / 120.0);
        }
    }
}

/// How long the shade over the windows takes to come and go.
const DIM_FADE: Duration = Duration::from_millis(200);

struct Dim {
    layer: LayerSurface,
    viewport: WpViewport,
    buffer: Option<WlBuffer>,
    /// The color it goes from and to, and since when.
    from: [f32; 4],
    to: [f32; 4],
    since: Instant,
    /// Whether it goes once it is clear. The pointer passes through it from the start.
    leaving: bool,
    size: (u32, u32),
    output: Option<String>,
    holes: Vec<Rect>,
}

impl Dim {
    /// How far it is on its way, from 0 to 1.
    fn progress(&self) -> f32 {
        if self.from == self.to || crate::themes::fx::host::frame_rate().is_none() {
            return 1.0;
        }
        (self.since.elapsed().as_secs_f32() / DIM_FADE.as_secs_f32()).min(1.0)
    }

    fn color(&self) -> [f32; 4] {
        let left = (1.0 - self.progress()).powi(2);
        std::array::from_fn(|i| self.to[i] + (self.from[i] - self.to[i]) * left)
    }

    fn turn(&mut self, to: [f32; 4]) {
        if to != self.to {
            (self.from, self.to, self.since) = (self.color(), to, Instant::now());
        }
    }
}

impl Drop for Dim {
    fn drop(&mut self) {
        self.viewport.destroy();
        if let Some(buffer) = self.buffer.take() {
            buffer.destroy();
        }
    }
}

pub struct Noop;
macro_rules! noop {
    ($($t:ty),*) => {$(
        impl smithay_client_toolkit::dispatch2::Dispatch2<$t, Shell> for Noop {
            fn event(&self, _: &mut Shell, _: &$t, _: <$t as Proxy>::Event, _: &Connection, _: &QueueHandle<Shell>) {}
        }
    )*};
}
noop!(
    WpSinglePixelBufferManagerV1,
    WpViewporter,
    WpViewport,
    WlBuffer,
    WlShmPool,
    WpFractionalScaleManagerV1,
    ExtDataControlManagerV1,
    ExtSessionLockManagerV1,
    ExtIdleNotifierV1,
    ZwpIdleInhibitManagerV1,
    ZwpIdleInhibitorV1,
    ZwlrGammaControlManagerV1,
    ZwlrScreencopyManagerV1,
    ZwpInputMethodManagerV2
);

pub struct Shell {
    pub conn: Connection,
    pub qh: QueueHandle<Shell>,
    registry_state: RegistryState,
    output_state: OutputState,
    seat_state: SeatState,
    pub compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    single_pixel: Option<WpSinglePixelBufferManagerV1>,
    viewporter: Option<WpViewporter>,
    fractional: Option<WpFractionalScaleManagerV1>,
    lock: lock::SessionLock,
    captures: capture::Captures,
    idle: idle::Idle,
    gamma: gamma::Gamma,
    activation: Option<smithay_client_toolkit::activation::ActivationState>,
    surfaces: Vec<Surf>,
    dim: Option<Dim>,
    wallpaper: Option<Source>,
    wallpaper_generation: u64,
    stills: Vec<Still>,
    still_sender: calloop::channel::Sender<Painted>,
    pub(super) outputs_changed: bool,
    pointer: Option<(WlSeat, ThemedPointer<()>)>,
    /// Tells how far the pointer goes, wherever the window under it is.
    relative: RelativePointerState,
    relative_pointer: Option<ZwpRelativePointerV1>,
    /// The surface under the pointer, and the cursor set since the pointer came there.
    pointer_focus: Option<(WlSurface, Option<cursor::Cursor>)>,
    keyboard: Option<(WlSeat, wl_keyboard::WlKeyboard)>,
    keyboard_focus: Option<WlSurface>,
    modifiers: Modifiers,
    /// The last input's serial, which the compositor wants with an activation token request.
    serial: u32,
    loop_handle: calloop::LoopHandle<'static, Shell>,
}

impl Shell {
    pub fn new(conn: Connection, globals: &GlobalList, qh: QueueHandle<Shell>, loop_handle: calloop::LoopHandle<'static, Shell>) -> Self {
        if gl::wanted()
            && let Err(e) = gl::init(conn.backend().display_ptr() as *mut std::ffi::c_void)
        {
            eprintln!("speshell: EGL: {e}; drawing on the CPU");
        }
        let seat_state = SeatState::new(globals, &qh);
        let seat = seat_state.seats().next();
        clipboard::init(&conn, globals, &qh, seat.as_ref());
        input_method::init(&conn, globals, &qh, seat.as_ref());
        idle::init(&conn, globals, &qh, seat.as_ref());
        let (still_sender, still_channel) = calloop::channel::channel::<Painted>();
        loop_handle
            .insert_source(still_channel, |event, _, shell: &mut Shell| {
                if let calloop::channel::Event::Msg((name, w, h, generation, file)) = event {
                    shell.paint_still(&name, w, h, generation, file);
                }
            })
            .expect("still channel");
        Self {
            wallpaper: None,
            wallpaper_generation: 0,
            stills: Vec::new(),
            still_sender,
            outputs_changed: false,
            registry_state: RegistryState::new(globals),
            output_state: OutputState::new(globals, &qh),
            seat_state,
            compositor: CompositorState::bind(globals, &qh).expect("wl_compositor"),
            layer_shell: LayerShell::bind(globals, &qh).expect("wlr layer shell"),
            shm: Shm::bind(globals, &qh).expect("wl_shm"),
            single_pixel: globals.bind(&qh, 1..=1, Noop).ok(),
            viewporter: globals.bind(&qh, 1..=1, Noop).ok(),
            fractional: globals.bind(&qh, 1..=1, Noop).ok(),
            lock: lock::SessionLock::new(globals, &qh),
            captures: capture::Captures::new(globals, &qh),
            idle: idle::Idle::new(globals, &qh),
            gamma: gamma::Gamma::new(globals, &qh),
            activation: smithay_client_toolkit::activation::ActivationState::bind(globals, &qh).ok(),
            surfaces: Vec::new(),
            dim: None,
            pointer: None,
            relative: RelativePointerState::bind(globals, &qh),
            relative_pointer: None,
            pointer_focus: None,
            keyboard: None,
            keyboard_focus: None,
            modifiers: Modifiers::default(),
            serial: 0,
            conn,
            qh,
            loop_handle,
        }
    }

    fn outputs(&self) -> Vec<event_loop::Output> {
        let output = |o| {
            let info = self.output_state.info(&o)?;
            let scale = output_scale(&self.output_state, &o, self.viewporter.is_some());
            Some(event_loop::Output { name: info.name?, at: info.logical_position.unwrap_or_default(), size: info.logical_size?, scale })
        };
        self.output_state.outputs().filter_map(output).collect()
    }

    pub fn take_outputs_changed(&mut self) -> bool {
        std::mem::take(&mut self.outputs_changed)
    }

    /// Gives surface `i` the role `role` makes on a new Wayland surface, at `output`'s scale.
    fn map_surf(&mut self, i: usize, output: Option<&wl_output::WlOutput>, name: Option<String>, role: impl FnOnce(&Self, WlSurface) -> Role) {
        let scale = output.map_or(1.0, |o| output_scale(&self.output_state, o, self.viewporter.is_some()));
        let surface = self.compositor.create_surface(&self.qh);
        let scaler = scaler(self.viewporter.as_ref(), self.fractional.as_ref(), &surface, &self.qh);
        let role = role(self, surface);
        let s = &mut self.surfaces[i];
        s.mapped = Some(Mapped { scaler, role, pool: None, output: name, scale, size: None, asked: Vec::new(), resized: false, frame_pending: false });
        s.adapter.spec_dirty.set(false);
    }

    /// Unmaps surface `i`, taking the pointer and keyboard from its window.
    fn unmap_surf(&mut self, i: usize) {
        let s = &self.surfaces[i];
        let Some(surface) = s.surface().cloned() else { return };
        s.adapter.window.dispatch_event(WindowEvent::PointerExited);
        self.pointer_focus.take_if(|(on, _)| *on == surface);
        if self.keyboard_focus.as_ref() == Some(&surface) {
            self.drop_keyboard_focus();
        }
        self.surfaces[i].unmap();
    }

    fn rescale(&mut self, surface: &WlSurface, scale: f64) {
        if let Some(s) = self.surf_mut(surface)
            && let Some(m) = &mut s.mapped
            && m.scale != scale
        {
            m.scale = scale;
            s.fit();
            s.adapter.request_redraw();
        }
        self.rescale_wallpaper(surface, scale);
    }

    /// Maps, unmaps and reconfigures surfaces to match their windows; nothing to do unless
    /// something it reconciles changed since it last ran.
    pub fn sync(&mut self) {
        if !SYNC_DIRTY.replace(false) {
            return;
        }
        ADAPTERS.with(|a| {
            for adapter in a.borrow().iter() {
                if !self.surfaces.iter().any(|s| Rc::ptr_eq(&s.adapter, adapter)) {
                    self.surfaces.push(Surf { adapter: adapter.clone(), mapped: None });
                }
            }
        });
        // A surface given up here can free an output another one waits for, a pass later.
        let mut unmapped = false;
        for i in 0..self.surfaces.len() {
            let adapter = self.surfaces[i].adapter.clone();
            let want = adapter.visible.get();
            let spec = match &adapter.kind {
                WindowKind::Lock(output) => {
                    if want && self.surfaces[i].mapped.is_none() {
                        self.map_lock(i, output);
                    } else if (!want || !self.lock.has_lock()) && self.surfaces[i].mapped.is_some() {
                        self.unmap_surf(i);
                        unmapped = true;
                    }
                    continue;
                }
                WindowKind::Layer(spec) => spec,
            };
            // Each borrow of the spec ends before `unmap_surf`, whose events can reach
            // handlers that update it.
            let moved = self.surfaces[i].mapped.as_ref().is_some_and(|m| m.output != spec.borrow().output);
            if want && moved {
                self.unmap_surf(i);
                unmapped = true;
            }
            if want && self.surfaces[i].mapped.is_none() {
                let spec = spec.borrow();
                let Some(output) = output_wanted(&self.output_state, spec.output.as_deref()) else { continue };
                self.map_surf(i, output.as_ref(), spec.output.clone(), |shell, surface| {
                    let layer = shell.layer_shell.create_layer_surface(&shell.qh, surface, spec.layer, Some(spec.namespace.clone()), output.as_ref());
                    let terms = Terms::new(&spec, adapter.surface_size());
                    terms.ask(&layer, None, &shell.compositor);
                    layer.commit();
                    Role::Layer(layer, terms)
                });
            } else if !want && self.surfaces[i].mapped.is_some() {
                self.unmap_surf(i);
                unmapped = true;
            } else if adapter.spec_dirty.get() {
                self.surfaces[i].respec(&spec.borrow(), &self.compositor);
            }
        }
        let count = self.surfaces.len();
        ADAPTERS.with(|a| self.surfaces.retain(|s| a.borrow().iter().any(|w| Rc::ptr_eq(w, &s.adapter))));
        if unmapped || self.surfaces.len() != count {
            mark_sync();
        }
        self.sync_idle_inhibitor();
        self.apply_cursor();
    }

    pub fn render(&mut self) {
        let qh = self.qh.clone();
        for s in &mut self.surfaces {
            // What is about to be drawn may want another size, which Slint would tell a frame late.
            if let WindowKind::Layer(spec) = &s.adapter.clone().kind
                && s.mapped.as_ref().is_some_and(|m| m.size.is_some() && !m.frame_pending)
                && s.adapter.needs_redraw.get()
                && s.adapter.stale.get()
            {
                let window = WindowInner::from_pub(&s.adapter.window);
                window.ensure_tree_instantiated();
                window.update_window_properties();
                if s.adapter.spec_dirty.get() && s.adapter.visible.get() {
                    // One for another output first moves there.
                    if s.mapped.as_ref().is_some_and(|m| m.output != spec.borrow().output) {
                        continue;
                    }
                    s.respec(&spec.borrow(), &self.compositor);
                }
            }
            let Some(m) = &mut s.mapped else { continue };
            if m.size.is_none() || (m.frame_pending && !m.resized) || !s.adapter.needs_redraw.get() {
                continue;
            }
            let PhysicalSize { width: w, height: h } = s.adapter.size.get();
            if w == 0 || h == 0 {
                continue;
            }
            let hooked = s.adapter.frame_hooks.try_borrow_mut().is_ok_and(|mut hooks| hooks.iter_mut().fold(false, |any, h| h() | any));
            s.adapter.hook_animating.set(hooked);
            s.adapter.needs_redraw.set(false);
            m.resized = false;
            if !s.adapter.visible.get() {
                continue;
            }
            let surface = m.role.wl_surface().clone();
            let request_frame = |pending: &mut bool| {
                surface.frame(&qh, FrameCallbackData(surface.clone()));
                *pending = true;
            };
            let wants_frame = hooked || s.adapter.window.has_active_animations();
            match &s.adapter.draw {
                Draw::Gl(r, slot, _) => {
                    s.adapter.set_up();
                    if slot.borrow().is_none() {
                        *slot.borrow_mut() = gl::Target::new(&surface, w, h);
                        if slot.borrow().is_none() {
                            continue;
                        }
                    }
                    if let Role::Lock(ls) = &mut m.role {
                        ls.ack_pending();
                    }
                    if wants_frame {
                        request_frame(&mut m.frame_pending);
                    }
                    #[cfg(feature = "diagnostics")]
                    let start = std::time::Instant::now();
                    let stale = s.adapter.stale.replace(false) || s.adapter.window.has_active_animations();
                    let over = !stale && slot.borrow().as_ref().is_some_and(|t| crate::themes::fx::host::draw_over(&s.adapter, t));
                    if !over && r.render().is_err() {
                        s.adapter.stale.set(true);
                        m.frame_pending = false;
                        surface.commit();
                        continue;
                    }
                    #[cfg(feature = "diagnostics")]
                    frames::record(&s.adapter.kind, start.elapsed(), (w, h));
                    if !m.frame_pending && s.adapter.window.has_active_animations() {
                        request_frame(&mut m.frame_pending);
                        surface.commit();
                    }
                }
                Draw::Soft(soft) => {
                    let pool = m.pool.get_or_insert_with(|| SlotPool::new((w * h * 4 * 2) as usize, &self.shm).expect("shm pool"));
                    let Ok((buffer, canvas)) = pool.create_buffer(w as i32, h as i32, w as i32 * 4, wl_shm::Format::Argb8888) else { continue };
                    let pixels: &mut [Bgra8] = unsafe { std::slice::from_raw_parts_mut(canvas.as_mut_ptr() as *mut Bgra8, canvas.len() / 4) };
                    #[cfg(feature = "diagnostics")]
                    let start = std::time::Instant::now();
                    soft.render(pixels, w as usize);
                    #[cfg(feature = "diagnostics")]
                    frames::record(&s.adapter.kind, start.elapsed(), (w, h));
                    surface.damage_buffer(0, 0, w as i32, h as i32);
                    if buffer.attach_to(&surface).is_ok() {
                        if wants_frame {
                            request_frame(&mut m.frame_pending);
                        }
                        if let Role::Lock(ls) = &mut m.role {
                            ls.ack_pending();
                        }
                        surface.commit();
                    }
                }
            }
        }
    }

    /// Once no window that shows still waits for its size, sets up one of those made for later, so
    /// that it then opens at once; false when all are.
    pub fn warm_up(&self) -> bool {
        !self.surfaces.iter().any(|s| s.mapped.as_ref().is_some_and(|m| m.size.is_none())) && self.surfaces.iter().any(|s| s.adapter.set_up())
    }

    pub fn animating(&self) -> bool {
        self.surfaces.iter().any(|s| s.mapped.is_some() && (s.adapter.window.has_active_animations() || s.adapter.hook_animating.get()))
    }

    pub fn set_dim(&mut self, dim: Option<Shade>) {
        match (dim, &mut self.dim) {
            (Some((rgba, output, holes)), Some(dim)) if dim.output == output => {
                dim.turn(rgba);
                (dim.holes, dim.leaving) = (holes, false);
                self.paint_dim();
            }
            (Some((rgba, output, holes)), _) => {
                let (Some(_), Some(viewporter)) = (&self.single_pixel, &self.viewporter) else { return };
                let Some(on) = output_wanted(&self.output_state, output.as_deref()) else {
                    self.dim = None;
                    return;
                };
                let layer = self.full_screen(Layer::Overlay, "speshell-dim", on.as_ref());
                let viewport = viewporter.get_viewport(layer.wl_surface(), &self.qh, Noop);
                layer.commit();
                self.dim =
                    Some(Dim { layer, viewport, buffer: None, from: [0.0; 4], to: rgba, since: Instant::now(), leaving: false, size: (0, 0), output, holes });
            }
            (None, Some(dim)) => {
                dim.turn([0.0; 4]);
                dim.leaving = true;
                self.paint_dim();
            }
            (None, None) => {}
        }
    }

    /// A surface over the whole of an output, bars' space too, that takes no keys; yet to be committed.
    fn full_screen(&self, layer: Layer, namespace: &str, output: Option<&wl_output::WlOutput>) -> LayerSurface {
        let surface = self.compositor.create_surface(&self.qh);
        let layer = self.layer_shell.create_layer_surface(&self.qh, surface, layer, Some(namespace.to_owned()), output);
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer
    }

    fn paint_dim(&mut self) {
        self.dim.take_if(|dim| dim.leaving && (dim.progress() >= 1.0 || dim.buffer.is_none()));
        let (Some(dim), Some(spb)) = (&mut self.dim, &self.single_pixel) else { return };
        if dim.size.0 == 0 || dim.size.1 == 0 {
            return;
        }
        let rgba = dim.color();
        let c = |v: f32| (v.clamp(0.0, 1.0) as f64 * u32::MAX as f64) as u32;
        let buffer = spb.create_u32_rgba_buffer(c(rgba[0]), c(rgba[1]), c(rgba[2]), c(rgba[3]), &self.qh, Noop);
        let surface = dim.layer.wl_surface();
        let whole = (0, 0, dim.size.0 as i32, dim.size.1 as i32);
        let input = region(&self.compositor, &[whole]);
        if let Some(input) = &input {
            for (x, y, w, h) in if dim.leaving { std::slice::from_ref(&whole) } else { &dim.holes } {
                input.subtract(*x, *y, *w, *h);
            }
        }
        surface.set_input_region(input.as_ref().map(Region::wl_region));
        surface.attach(Some(&buffer), 0, 0);
        dim.viewport.set_destination(dim.size.0 as i32, dim.size.1 as i32);
        surface.damage_buffer(0, 0, 1, 1);
        if dim.progress() < 1.0 {
            surface.frame(&self.qh, FrameCallbackData(surface.clone()));
        }
        dim.layer.commit();
        if let Some(old) = dim.buffer.replace(buffer) {
            old.destroy();
        }
    }

    fn surf_mut(&mut self, surface: &WlSurface) -> Option<&mut Surf> {
        self.surfaces.iter_mut().find(|s| s.surface() == Some(surface))
    }

    fn window_for(&self, surface: &WlSurface) -> Option<Rc<LayerWindow>> {
        self.surfaces.iter().find(|s| s.surface() == Some(surface)).map(|s| s.adapter.clone())
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        clipboard::clear();
        input_method::clear();
        idle::clear();
    }
}

fn output_named(outputs: &OutputState, name: &str) -> Option<wl_output::WlOutput> {
    outputs.outputs().find(|o| outputs.info(o).is_some_and(|i| i.name.as_deref() == Some(name)))
}

/// The output named, or Some(None) to leave it to the compositor when none is; None while the one named isn't there.
fn output_wanted(outputs: &OutputState, name: Option<&str>) -> Option<Option<wl_output::WlOutput>> {
    name.map_or(Some(None), |name| output_named(outputs, name).map(Some))
}

/// What a layer surface asks of the compositor.
struct Terms {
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
    fn new(spec: &LayerSpec, size: (u32, u32)) -> Self {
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
    fn ask(&self, layer: &LayerSurface, last: Option<&Self>, compositor: &CompositorState) {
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

impl CompositorHandler for Shell {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, factor: i32) {
        if self.pointer.as_ref().is_some_and(|(_, p)| p.surface() == surface) {
            if let Some((_, shown)) = &mut self.pointer_focus {
                *shown = None;
            }
            return self.apply_cursor();
        }
        if self.fractional.is_none() || self.viewporter.is_none() {
            self.rescale(surface, factor as f64);
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, _: u32) {
        if let Some(s) = self.surf_mut(surface) {
            if let Some(m) = &mut s.mapped {
                m.frame_pending = false;
            }
            s.adapter.needs_redraw.set(true);
        } else if self.dim.as_ref().is_some_and(|d| d.layer.wl_surface() == surface) {
            self.paint_dim();
        }
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for Shell {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.add_still(output.clone());
        self.gamma.add_output(&output, qh);
        self.outputs_changed = true;
        mark_sync();
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.sync_stills();
        self.outputs_changed = true;
        mark_sync();
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        mark_sync();
        self.stills.retain(|s| s.output != output);
        self.gamma.remove_output(&output);
        self.outputs_changed = true;
        for i in 0..self.surfaces.len() {
            if self.surfaces[i].lock().is_some_and(|l| l.output == output) {
                self.unmap_surf(i);
                let _ = self.surfaces[i].adapter.window.hide();
            }
        }
    }
}

impl LayerShellHandler for Shell {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        mark_sync();
        let closed = self.surfaces.iter().position(|s| s.layer() == Some(layer)).map(|i| {
            self.unmap_surf(i);
            let _ = self.surfaces[i].adapter.window.hide();
            self.surfaces[i].adapter.clone()
        });
        if let Some(adapter) = closed {
            listeners::emit_closed(&adapter.window);
        }
        self.stills.retain(|s| &s.layer != layer);
        self.close_stand_in(layer);
        if self.dim.as_ref().is_some_and(|d| &d.layer == layer) {
            self.dim = None;
            listeners::emit_dim_clicked();
        }
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, c: LayerSurfaceConfigure, _: u32) {
        if let Some(dim) = &mut self.dim
            && &dim.layer == layer
        {
            dim.size = c.new_size;
            self.paint_dim();
            return;
        }
        if self.configure_stand_in(layer) || self.configure_wallpaper(layer, c.new_size) {
            return;
        }
        let Some(s) = self.surfaces.iter_mut().find(|s| s.layer() == Some(layer)) else { return };
        let (pw, ph) = s.adapter.surface_size();
        let w = if c.new_size.0 > 0 { c.new_size.0 } else { pw.max(1) };
        let h = if c.new_size.1 > 0 { c.new_size.1 } else { ph.max(1) };
        s.configure((w, h));
    }
}

impl ShmHandler for Shell {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Shell {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_registry!(Shell);
smithay_client_toolkit::delegate_dispatch2!(Shell);

/// `bytes` in memory for the compositor to read or map, by descriptor.
fn memfd(name: &CStr, bytes: &[u8]) -> io::Result<File> {
    // SAFETY: a NUL-terminated name and valid flags.
    let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: memfd_create returned a new descriptor that nothing else owns.
    let mut file = unsafe { File::from_raw_fd(fd) };
    file.write_all(bytes)?;
    file.rewind()?;
    // The compositor's mapping must never lose pages under it (SIGBUS) nor see the file
    // grow. Writes stay allowed: it maps shm pools writable.
    // SAFETY: fcntl on a descriptor this function owns.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
}

pub fn region(compositor: &CompositorState, rects: &[(i32, i32, i32, i32)]) -> Option<Region> {
    let region = Region::new(compositor).ok()?;
    for &(x, y, w, h) in rects {
        region.add(x, y, w, h);
    }
    Some(region)
}
