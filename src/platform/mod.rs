//! Slint on Wayland layer shell, drawn with GL, or on the CPU when EGL can't start.
//!
//! Each Slint window is a layer surface that exists only while the window is shown:
//! hiding one destroys its surface and frees its buffers. GL draws into an EGL window per
//! surface; the software renderer into wl_shm buffers. Frames are paced by frame callbacks
//! while an animation runs, and nothing is drawn otherwise. The launcher's dimmed screen
//! is a single-pixel buffer the compositor scales, so it costs neither memory nor drawing.

mod event_loop;
mod seat;
mod wallpaper;
pub use wallpaper::Paint;
use wallpaper::{Painted, Still};
pub mod gl;
pub mod proxy;

pub use event_loop::{
    activation_token, caps_lock, gamma_supported, idle_inhibit_supported, idle_inhibited, idle_inhibitor_active, idle_notify_supported, init, lock_session,
    lock_supported, on_caps_lock, on_closed, on_dim_clicked, on_exit, on_gamma_failed, on_lock, on_outputs_changed, on_wallpaper_shown, outputs, scale_of,
    screen_size, set_dim, set_idle_inhibited, set_night_light, set_wallpaper, unlock_session, unwatch_idle, watch_idle,
};

mod activation;
pub mod clipboard;
pub use clipboard::{SELF_MIME as CLIPBOARD_SELF_MIME, SelectionOffer, data_control_supported, set_clipboard, watch_clipboard};
mod cursor;
mod gamma;
mod idle;
mod lock;
pub use idle::IdleWatchId;
pub use lock::LockEvent;
use lock::{LockError, LockSpec, LockState};

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use slint::{
    PhysicalSize, PlatformError, Window,
    platform::{
        Platform, WindowAdapter, WindowEvent, WindowProperties,
        software_renderer::{PremultipliedRgbaColor, RepaintBufferType, SoftwareRenderer, TargetPixel},
    },
};
use smithay_client_toolkit::reexports::{
    protocols::wp::{
        idle_inhibit::zv1::client::{zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1, zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1},
        primary_selection::zv1::client::zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
    },
    protocols_wlr::{
        data_control::v1::client::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
        gamma_control::v1::client::zwlr_gamma_control_manager_v1::ZwlrGammaControlManagerV1,
    },
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{SeatState, keyboard::Modifiers, pointer::ThemedPointer},
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    globals::GlobalList,
    protocol::{wl_buffer::WlBuffer, wl_data_device_manager::WlDataDeviceManager, wl_keyboard, wl_output, wl_shm, wl_surface::WlSurface},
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
        single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
        viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
    },
};

/// Where and how a window's layer surface sits.
#[derive(Clone)]
pub struct LayerSpec {
    pub namespace: String,
    pub layer: Layer,
    pub anchor: Anchor,
    /// 0 on an axis takes the window's preferred size, unless both anchors stretch it.
    pub size: (u32, u32),
    pub exclusive_zone: i32,
    /// top, right, bottom, left
    pub margin: (i32, i32, i32, i32),
    pub keyboard: KeyboardInteractivity,
    /// False lets the pointer through to what is below.
    pub input: bool,
    /// The output, by name (Hyprland's monitor names); None lets the compositor choose.
    /// Read when the window is shown.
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
            keyboard: KeyboardInteractivity::None,
            input: true,
            output: None,
        }
    }
}

enum WindowSpec {
    Layer(LayerSpec),
    Lock(LockSpec),
}

thread_local! {
    static NEXT_SPEC: RefCell<Option<WindowSpec>> = const { RefCell::new(None) };
    static ADAPTERS: RefCell<Vec<Rc<LayerWindow>>> = const { RefCell::new(Vec::new()) };
}

/// Creates a Slint component whose window goes on a layer surface placed by spec.
pub fn with_spec<T>(spec: LayerSpec, create: impl FnOnce() -> T) -> T {
    NEXT_SPEC.with(|s| *s.borrow_mut() = Some(WindowSpec::Layer(spec)));
    let made = create();
    NEXT_SPEC.with(|s| *s.borrow_mut() = None);
    made
}

/// Creates a Slint component whose window maps as an `ext-session-lock-v1` lock surface
/// on `output` while a session lock is active.
pub fn with_lock<T>(output: impl Into<String>, create: impl FnOnce() -> T) -> T {
    NEXT_SPEC.with(|s| *s.borrow_mut() = Some(WindowSpec::Lock(LockSpec { output: output.into() })));
    let made = create();
    NEXT_SPEC.with(|s| *s.borrow_mut() = None);
    made
}

/// The adapter behind a Slint window.
pub fn adapter_of(window: &Window) -> Option<Rc<LayerWindow>> {
    ADAPTERS.with(|a| a.borrow().iter().find(|w| std::ptr::eq(&w.window, window)).cloned())
}

/// Lets go of every window, so each goes with its surface as the shell drops rather
/// than after it, when the thread ends.
pub fn forget_windows() {
    ADAPTERS.with(|a| a.borrow_mut().clear());
}

/// Forgets the window of a component being dropped; its surface goes at the next sync.
pub fn release(window: &Window) {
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

/// How a window draws: on the CPU into shm, or with GL into its EGL window.
enum Draw {
    Soft(SoftwareRenderer),
    Gl(slint::platform::femtovg_renderer::FemtoVGRenderer, crate::platform::gl::Slot),
}

enum WindowKind {
    Layer(RefCell<LayerSpec>),
    Lock(LockSpec),
}

pub struct LayerWindow {
    window: Window,
    draw: Draw,
    needs_redraw: Cell<bool>,
    size: Cell<PhysicalSize>,
    visible: Cell<bool>,
    kind: WindowKind,
    spec_dirty: Cell<bool>,
    preferred: Cell<(f32, f32)>,
    /// Run before each frame (effects stepping); one true asks for the next display frame.
    frame_hooks: RefCell<Vec<Box<dyn FnMut() -> bool>>>,
    hook_animating: Cell<bool>,
    cursor: Cell<cursor::Cursor>,
    cursor_dirty: Cell<bool>,
}

/// Runs `hook` before each frame of `window`, after the hooks added before it; while one
/// returns true, frames come at the display's rate.
pub fn add_frame_hook(window: &Window, hook: impl FnMut() -> bool + 'static) {
    if let Some(a) = adapter_of(window) {
        a.frame_hooks.borrow_mut().push(Box::new(hook));
    }
}

impl LayerWindow {
    fn new(spec: WindowSpec) -> Rc<Self> {
        let kind = match spec {
            WindowSpec::Layer(s) => WindowKind::Layer(RefCell::new(s)),
            WindowSpec::Lock(s) => WindowKind::Lock(s),
        };
        Rc::new_cyclic(|w: &Weak<Self>| Self {
            window: Window::new(w.clone() as Weak<dyn WindowAdapter>),
            draw: if crate::platform::gl::enabled() {
                let slot: crate::platform::gl::Slot = Rc::new(RefCell::new(None));
                let context = crate::platform::gl::Context::new(slot.clone()).expect("EGL");
                use slint::platform::femtovg_renderer::OpenGLInterface;
                context.ensure_current().expect("EGL current");
                Draw::Gl(slint::platform::femtovg_renderer::FemtoVGRenderer::new(context).expect("FemtoVG"), slot)
            } else {
                Draw::Soft(SoftwareRenderer::new_with_repaint_buffer_type(RepaintBufferType::NewBuffer))
            },
            needs_redraw: Cell::new(true),
            size: Cell::new(PhysicalSize::new(0, 0)),
            visible: Cell::new(false),
            kind,
            spec_dirty: Cell::new(false),
            preferred: Cell::new((0.0, 0.0)),
            frame_hooks: RefCell::new(Vec::new()),
            hook_animating: Cell::new(false),
            cursor: Cell::new(cursor::Cursor::default()),
            cursor_dirty: Cell::new(false),
        })
    }

    pub fn update_spec(&self, change: impl FnOnce(&mut LayerSpec)) {
        if let WindowKind::Layer(spec) = &self.kind {
            change(&mut spec.borrow_mut());
            self.spec_dirty.set(true);
        }
    }

    fn record_frame(&self, took: Duration, size: (u32, u32)) {
        match &self.kind {
            WindowKind::Layer(spec) => record_frame(&spec.borrow().namespace, took, size),
            WindowKind::Lock(spec) => record_frame(&format!("speshell-lock:{}", spec.output), took, size),
        }
    }

    fn surface_size(&self) -> (u32, u32) {
        let WindowKind::Layer(spec) = &self.kind else { return (0, 0) };
        let spec = spec.borrow();
        let (pw, ph) = self.preferred.get();
        let stretch_w = spec.anchor.contains(Anchor::LEFT | Anchor::RIGHT);
        let stretch_h = spec.anchor.contains(Anchor::TOP | Anchor::BOTTOM);
        // 0 on an axis not anchored across is a protocol error: a window that is empty for a
        // moment, as while its rows are made anew, asks for one pixel.
        let w = if spec.size.0 > 0 || stretch_w { spec.size.0 } else { (pw.ceil() as u32).max(1) };
        let h = if spec.size.1 > 0 || stretch_h { spec.size.1 } else { (ph.ceil() as u32).max(1) };
        (w, h)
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
            Draw::Gl(r, _) => r,
        }
    }
    fn request_redraw(&self) {
        self.needs_redraw.set(true);
    }
    fn set_visible(&self, visible: bool) -> Result<(), PlatformError> {
        self.visible.set(visible);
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
            self.cursor_dirty.set(true);
        }
        handling
    }
}

/// wl_shm's ARGB8888, which is BGRA in memory, premultiplied.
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
    proxy: crate::platform::proxy::Proxy,
}

impl SlintPlatform {
    /// Installs the platform; the loop runs what is posted to the proxy it returns when
    /// the ping source fires.
    pub fn install() -> (crate::platform::proxy::Proxy, calloop::ping::PingSource) {
        let (proxy, source) = crate::platform::proxy::Proxy::new();
        slint::platform::set_platform(Box::new(SlintPlatform { start: Instant::now(), proxy: proxy.clone() })).expect("Slint platform");
        (proxy, source)
    }
}

impl Platform for SlintPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let spec = NEXT_SPEC.with(|s| s.borrow_mut().take()).unwrap_or_else(|| WindowSpec::Layer(LayerSpec::default()));
        let window = LayerWindow::new(spec);
        ADAPTERS.with(|a| a.borrow_mut().push(window.clone()));
        Ok(window)
    }
    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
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
    Layer(LayerSurface),
    Lock(lock::LockSurface),
}

impl Role {
    fn wl_surface(&self) -> &WlSurface {
        match self {
            Role::Layer(l) => l.wl_surface(),
            Role::Lock(l) => &l.surface,
        }
    }
    fn as_layer(&self) -> Option<&LayerSurface> {
        match self {
            Role::Layer(l) => Some(l),
            Role::Lock(_) => None,
        }
    }
    fn as_lock(&self) -> Option<&lock::LockSurface> {
        match self {
            Role::Lock(l) => Some(l),
            Role::Layer(_) => None,
        }
    }
    fn as_lock_mut(&mut self) -> Option<&mut lock::LockSurface> {
        match self {
            Role::Lock(l) => Some(l),
            Role::Layer(_) => None,
        }
    }
}

struct Surf {
    adapter: Rc<LayerWindow>,
    role: Option<Role>,
    pool: Option<SlotPool>,
    configured: bool,
    frame_pending: bool,
    /// Logical, as configured; the buffers are this at scale.
    size: (u32, u32),
    scale: f64,
    scaler: Option<Scaler>,
    /// The output the surface was made on.
    output: Option<String>,
}

impl Surf {
    /// Destroys the surface, its GL target first, as that draws on it.
    fn unmap(&mut self) {
        if let Draw::Gl(_, slot) = &self.adapter.draw {
            drop(slot.borrow_mut().take());
        }
        self.scaler = None;
        self.role = None;
        self.pool = None;
        self.configured = false;
        self.frame_pending = false;
    }

    /// Unmaps a window the pointer or the keyboard may be on. The compositor can't speak of
    /// a surface that is gone, so the window hears here that the pointer left and, if it had
    /// the keyboard, that it lost it: Slint would keep the hover, and the modifiers held then
    /// for the next showing.
    fn leave_and_unmap(
        &mut self,
        keyboard_focus: &mut Option<WlSurface>,
        modifiers: &mut Modifiers,
        pointer_focus: &mut Option<WlSurface>,
        applied_cursor: &mut Option<cursor::Cursor>,
    ) {
        let Some(role) = &self.role else { return };
        if pointer_focus.as_ref() == Some(role.wl_surface()) {
            *pointer_focus = None;
            *applied_cursor = None;
        }
        self.adapter.window.dispatch_event(WindowEvent::PointerExited);
        if keyboard_focus.as_ref() == Some(role.wl_surface()) {
            self.adapter.window.dispatch_event(WindowEvent::WindowActiveChanged(false));
            *keyboard_focus = None;
            *modifiers = Modifiers::default();
        }
        self.unmap();
    }

    /// Sizes the window for its logical size at its scale: Slint's scale and size, the
    /// buffers', and the viewport that maps them back to the logical size.
    fn fit(&mut self) {
        let (w, h) = self.size;
        if self.adapter.window.scale_factor() != self.scale as f32 {
            self.adapter.window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: self.scale as f32 });
        }
        let logical = slint::LogicalSize::new(w as f32, h as f32);
        self.pool = None;
        // Rounded as Slint rounds, so the GL window it resizes matches the buffers drawn.
        self.adapter.size.set(logical.to_physical(self.scale as f32));
        self.adapter.window.dispatch_event(WindowEvent::Resized { size: logical });
        scale_surface(self.scaler.as_ref(), self.role.as_ref().map(Role::wl_surface), (w, h), self.scale);
    }
}

/// What scales a surface: a viewport, and the compositor's fractional scale when it has it.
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

impl Drop for Surf {
    fn drop(&mut self) {
        self.unmap();
    }
}

fn scaler(viewporter: Option<&WpViewporter>, fractional: Option<&WpFractionalScaleManagerV1>, surface: &WlSurface, qh: &QueueHandle<Shell>) -> Option<Scaler> {
    Some(Scaler {
        viewport: viewporter?.get_viewport(surface, qh, Noop),
        fractional: fractional.map(|f| f.get_fractional_scale(surface, qh, ScaleOf(surface.clone()))),
    })
}

/// Buffers are drawn at scale: a viewport maps them to the logical size, or, without
/// one, the surface's integer buffer scale does.
fn scale_surface(scaler: Option<&Scaler>, surface: Option<&WlSurface>, (w, h): (u32, u32), scale: f64) {
    match (scaler, surface) {
        (Some(scaler), _) => scaler.viewport.set_destination(w as i32, h as i32),
        (None, Some(surface)) => surface.set_buffer_scale((scale.round() as i32).max(1)),
        _ => {}
    }
}

fn physical((w, h): (u32, u32), scale: f64) -> (u32, u32) {
    let p = slint::LogicalSize::new(w as f32, h as f32).to_physical(scale as f32);
    (p.width, p.height)
}

/// An output's scale, the guess until the compositor says: from its mode and logical size
/// when a viewport can map buffers at that scale, else its integer scale, the only one a
/// surface's buffer scale takes.
fn output_scale(outputs: &OutputState, output: &wl_output::WlOutput, viewport: bool) -> f64 {
    let Some(info) = outputs.info(output) else { return 1.0 };
    match (info.modes.iter().find(|m| m.current), info.logical_size) {
        (Some(m), Some((lw, lh))) if viewport && lw > 0 && lh > 0 => (m.dimensions.0.max(m.dimensions.1) as f64 / lw.max(lh) as f64 * 120.0).round() / 120.0,
        _ => info.scale_factor.max(1) as f64,
    }
}

/// User data of a surface's fractional scale, to hear the scale it should draw at.
pub struct ScaleOf(WlSurface);
impl smithay_client_toolkit::dispatch2::Dispatch2<WpFractionalScaleV1, Shell> for ScaleOf {
    fn event(&self, shell: &mut Shell, _: &WpFractionalScaleV1, event: wp_fractional_scale_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            shell.rescale(&self.0, scale as f64 / 120.0);
        }
    }
}

/// The dimmed screen behind the launcher or a panel, which a click outside them lands on:
/// a layer surface holding one pixel over the whole screen, with a hole the pointer goes
/// through to the bar under a panel, so a click on another button swaps the panel.
struct Dim {
    layer: LayerSurface,
    viewport: WpViewport,
    buffer: Option<WlBuffer>,
    rgba: [f32; 4],
    size: (u32, u32),
    output: Option<String>,
    hole: Option<(i32, i32, i32, i32)>,
}

impl Drop for Dim {
    fn drop(&mut self) {
        self.viewport.destroy();
        if let Some(buffer) = self.buffer.take() {
            buffer.destroy();
        }
    }
}

/// What runs when the compositor closes a window.
pub type OnClosed = Box<dyn FnMut(&Window)>;

/// What the platform tells the app.
#[derive(Default)]
pub struct Hooks {
    pub dim_clicked: Option<Box<dyn FnMut()>>,
    /// The compositor closed a window's surface, and the platform hid the window.
    pub closed: Option<OnClosed>,
    /// Session lock lifecycle events (`ext-session-lock-v1`).
    pub lock: Option<Box<dyn FnMut(LockEvent)>>,
    /// An output, by name, refused the night light's gamma.
    pub gamma_failed: Option<Box<dyn FnMut(String)>>,
    /// The wallpaper last set shows on an output, by name.
    pub wallpaper_shown: Option<Box<dyn FnMut(String)>>,
}

/// A window's frames: its namespace, how many, their total and longest draw, and its size.
type FrameStats = (String, u32, Duration, Duration, (u32, u32));

thread_local! {
    static FRAMES: RefCell<Vec<FrameStats>> = const { RefCell::new(Vec::new()) };
}

fn record_frame(namespace: &str, took: Duration, size: (u32, u32)) {
    FRAMES.with(|f| {
        let mut f = f.borrow_mut();
        match f.iter_mut().find(|e| e.0 == namespace) {
            Some(e) => {
                e.1 += 1;
                e.2 += took;
                e.3 = e.3.max(took);
                e.4 = size;
            }
            None => f.push((namespace.to_string(), 1, took, took, size)),
        }
    });
}

/// Frames drawn per window since the last call: count, mean and longest draw.
pub fn frame_stats() -> String {
    FRAMES.with(|f| {
        f.borrow_mut()
            .drain(..)
            .map(|(ns, n, total, max, (w, h))| {
                format!("{ns} {w}x{h}: {n} frames, mean {:.2} ms, max {:.2} ms", total.as_secs_f64() * 1000.0 / n as f64, max.as_secs_f64() * 1000.0)
            })
            .collect::<Vec<_>>()
            .join("\n")
    })
}

/// User data for protocol objects whose events nobody needs.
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
    WpFractionalScaleManagerV1,
    WlDataDeviceManager,
    ZwpPrimarySelectionDeviceManagerV1,
    ExtDataControlManagerV1,
    ZwlrDataControlManagerV1,
    ExtSessionLockManagerV1,
    ExtIdleNotifierV1,
    ZwpIdleInhibitManagerV1,
    ZwpIdleInhibitorV1,
    ZwlrGammaControlManagerV1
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
    idle: idle::Idle,
    gamma: gamma::Gamma,
    activation: Option<smithay_client_toolkit::activation::ActivationState>,
    surfaces: Vec<Surf>,
    dim: Option<Dim>,
    wallpaper: Option<Paint>,
    /// Counts the wallpapers set, so a picture painted for an earlier one is dropped.
    wallpaper_generation: u64,
    stills: Vec<Still>,
    still_sender: calloop::channel::Sender<Painted>,
    outputs_changed: bool,
    pointer: Option<ThemedPointer<()>>,
    pointer_focus: Option<WlSurface>,
    applied_cursor: Option<cursor::Cursor>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    keyboard_focus: Option<WlSurface>,
    /// The modifiers Slint was last told about.
    modifiers: Modifiers,
    pub hooks: Hooks,
    loop_handle: calloop::LoopHandle<'static, Shell>,
}

impl Shell {
    pub fn new(conn: Connection, globals: &GlobalList, qh: QueueHandle<Shell>, loop_handle: calloop::LoopHandle<'static, Shell>) -> Self {
        if crate::platform::gl::wanted()
            && let Err(e) = crate::platform::gl::init(conn.backend().display_ptr() as *mut std::ffi::c_void)
        {
            eprintln!("speshell: EGL: {e}; drawing on the CPU");
        }
        let seat_state = SeatState::new(globals, &qh);
        clipboard::init(&conn, globals, &qh, seat_state.seats().next().as_ref());
        let (still_sender, still_channel) = calloop::channel::channel::<Painted>();
        loop_handle
            .insert_source(still_channel, |event, _, shell: &mut Shell| {
                if let calloop::channel::Event::Msg((name, w, h, generation, pixels)) = event {
                    shell.paint_still(&name, w, h, generation, pixels);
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
            idle: idle::Idle::new(globals, &qh),
            gamma: gamma::Gamma::new(globals, &qh),
            activation: smithay_client_toolkit::activation::ActivationState::bind(globals, &qh).ok(),
            surfaces: Vec::new(),
            dim: None,
            pointer: None,
            pointer_focus: None,
            applied_cursor: None,
            keyboard: None,
            keyboard_focus: None,
            modifiers: Modifiers::default(),
            hooks: Hooks::default(),
            conn,
            qh,
            loop_handle,
        }
    }

    /// The outputs, by name, with their logical sizes.
    pub fn outputs(&self) -> Vec<(String, (i32, i32))> {
        self.output_state.outputs().filter_map(|o| self.output_state.info(&o)).filter_map(|i| Some((i.name?, i.logical_size?))).collect()
    }

    /// The outputs, by name, with the scale their surfaces draw at.
    pub fn output_scales(&self) -> Vec<(String, f64)> {
        self.output_state
            .outputs()
            .filter_map(|o| Some((self.output_state.info(&o)?.name?, output_scale(&self.output_state, &o, self.viewporter.is_some()))))
            .collect()
    }

    /// Whether outputs came, went or changed since the last call.
    pub fn take_outputs_changed(&mut self) -> bool {
        std::mem::take(&mut self.outputs_changed)
    }

    /// Whether the compositor offers gamma control, for the night light.
    pub fn gamma_supported(&self) -> bool {
        self.gamma.supported()
    }

    /// Warms every output to `kelvin`, or gives them back as they were with None.
    pub fn set_night_light(&mut self, kelvin: Option<u32>) {
        let outputs: Vec<_> = self.output_state.outputs().collect();
        self.gamma.set(kelvin, outputs.into_iter(), &self.qh);
        let _ = self.conn.flush();
    }
}

impl Shell {
    /// Whether the compositor advertises `ext-idle-notify-v1`.
    pub fn idle_notify_supported(&self) -> bool {
        self.idle.notify_supported()
    }

    /// Watches for the seat being idle for `timeout_ms` ms; `on_change(true)` fires on
    /// `idled` and `on_change(false)` on `resumed`. Multiple timeouts may run at once.
    pub fn watch_idle(&mut self, id: IdleWatchId, timeout_ms: u32, on_change: impl FnMut(bool) + 'static) {
        let seat = self.seat_state.seats().next();
        if self.idle.watch(id, timeout_ms, seat, &self.qh, on_change) {
            let _ = self.conn.flush();
        }
    }

    /// Stops an idle watcher and destroys its `ext_idle_notification_v1`.
    pub fn unwatch_idle(&mut self, id: IdleWatchId) {
        if self.idle.unwatch(id) {
            let _ = self.conn.flush();
        }
    }

    /// Whether the compositor advertises `zwp_idle_inhibit_manager_v1`.
    pub fn idle_inhibit_supported(&self) -> bool {
        self.idle.inhibit_supported()
    }

    /// Inhibits compositor idle timeouts (keep awake) using an inhibitor on a mapped shell
    /// surface (preferring a top-layer bar surface), or removes the inhibitor.
    pub fn set_idle_inhibited(&mut self, inhibit: bool) {
        self.idle.set_inhibited(inhibit);
        self.sync_idle_inhibitor();
        let _ = self.conn.flush();
    }

    /// Whether idle inhibition (keep awake) is currently requested.
    pub fn idle_inhibited(&self) -> bool {
        self.idle.inhibited()
    }

    /// Whether an active `zwp_idle_inhibitor_v1` is currently attached to a mapped surface.
    pub fn idle_inhibitor_active(&self) -> bool {
        self.idle.inhibitor_active()
    }

    fn sync_idle_inhibitor(&mut self) {
        if !self.idle.inhibited() {
            self.idle.clear_inhibitor();
            return;
        }
        // Keep the existing inhibitor if its surface is still mapped.
        if let Some(surf) = self.idle.inhibitor_surface() {
            let still_mapped = self.surfaces.iter().any(|s| s.role.as_ref().is_some_and(|r| r.wl_surface() == surf))
                || self.stills.iter().any(|s| s.layer.wl_surface() == surf);
            if still_mapped {
                return;
            }
            self.idle.clear_inhibitor();
        }
        // Prefer a mapped Top-layer surface (a bar, never occluded by regular windows),
        // then any mapped Slint surface, then a wallpaper surface.
        let candidate = self
            .surfaces
            .iter()
            .find(|s| s.role.is_some() && matches!(&s.adapter.kind, WindowKind::Layer(spec) if spec.borrow().layer == Layer::Top))
            .or_else(|| self.surfaces.iter().find(|s| s.role.is_some()))
            .and_then(|s| s.role.as_ref().map(|r| r.wl_surface().clone()))
            .or_else(|| self.stills.first().map(|s| s.layer.wl_surface().clone()));
        self.idle.ensure_inhibitor(candidate, &self.qh);
    }
}

impl Shell {
    /// Whether the compositor advertises `ext-session-lock-v1`.
    pub fn lock_supported(&self) -> bool {
        self.lock.supported()
    }

    /// Current session lock phase.
    pub fn lock_state(&self) -> LockState {
        self.lock.state()
    }

    /// Requests a session lock (`ext_session_lock_manager_v1.lock`).
    /// Create and show one `with_lock` window per output right after calling this so the
    /// compositor can present lock frames before sending `LockEvent::Locked`.
    pub fn lock(&mut self) -> Result<(), LockError> {
        self.lock.lock(&self.qh)
    }

    /// Unlocks the session (`unlock_and_destroy`) and tears down all lock surfaces.
    /// If called while still waiting for `locked`, queues unlock until the compositor replies.
    pub fn unlock(&mut self) -> bool {
        match self.lock.unlock() {
            lock::UnlockAction::None => {
                // Nothing held: the unlock asked for is done all the same.
                if let Some(hook) = self.hooks.lock.as_mut() {
                    hook(LockEvent::Unlocked);
                }
                false
            }
            lock::UnlockAction::Pending => true,
            lock::UnlockAction::Unlocked => {
                // Protocol: `unlock_and_destroy` was sent first; now destroy lock surfaces.
                self.unmap_lock_surfaces();
                let _ = self.conn.flush();
                if let Some(hook) = self.hooks.lock.as_mut() {
                    hook(LockEvent::Unlocked);
                }
                true
            }
        }
    }

    fn unmap_lock_surfaces(&mut self) {
        for s in &mut self.surfaces {
            if matches!(s.adapter.kind, WindowKind::Lock(_)) {
                if let Some(role) = &s.role {
                    self.idle.on_surface_unmapping(role.wl_surface());
                }
                s.leave_and_unmap(&mut self.keyboard_focus, &mut self.modifiers, &mut self.pointer_focus, &mut self.applied_cursor);
                let _ = s.adapter.window.hide();
            }
        }
        ADAPTERS.with(|a| {
            for w in a.borrow().iter() {
                if matches!(w.kind, WindowKind::Lock(_)) && w.visible.get() {
                    let _ = w.window.hide();
                }
            }
        });
    }

    pub(super) fn handle_lock_locked(&mut self, id: u64) {
        match self.lock.on_locked(id) {
            lock::LockedAction::Ignore => {}
            lock::LockedAction::Locked => {
                if let Some(hook) = self.hooks.lock.as_mut() {
                    hook(LockEvent::Locked);
                }
            }
            lock::LockedAction::AutoUnlocked => {
                self.unmap_lock_surfaces();
                let _ = self.conn.flush();
                if let Some(hook) = self.hooks.lock.as_mut() {
                    hook(LockEvent::Unlocked);
                }
            }
        }
    }

    pub(super) fn handle_lock_finished(&mut self, id: u64) {
        let action = self.lock.on_finished(id);
        if action.unmap {
            self.unmap_lock_surfaces();
            let _ = self.conn.flush();
        }
        if let Some(event) = action.notify
            && let Some(hook) = self.hooks.lock.as_mut()
        {
            hook(event);
        }
    }

    pub(super) fn configure_lock_surface(&mut self, surface: &WlSurface, serial: u32, width: u32, height: u32) {
        let Some(s) = self.surf_mut(surface) else { return };
        if let Some(ls) = s.role.as_mut().and_then(Role::as_lock_mut) {
            ls.pending_serial = Some(serial);
        }
        let w = width.max(1);
        let h = height.max(1);
        if (w, h) != s.size || !s.configured {
            s.size = (w, h);
            s.fit();
        }
        let PhysicalSize { width: pw, height: ph } = s.adapter.size.get();
        match &s.adapter.draw {
            Draw::Gl(_, slot) if slot.borrow().is_none() => {
                *slot.borrow_mut() = gl::Target::new(surface, pw, ph);
            }
            _ => {}
        }
        s.configured = true;
        s.adapter.needs_redraw.set(true);
    }
}

impl Shell {
    /// Draws a surface at the scale the compositor prefers for it.
    fn rescale(&mut self, surface: &WlSurface, scale: f64) {
        if let Some(s) = self.surf_mut(surface)
            && s.scale != scale
        {
            s.scale = scale;
            if s.configured {
                s.fit();
                s.adapter.needs_redraw.set(true);
            }
        }
        self.rescale_wallpaper(surface, scale);
    }

    /// Matches windows to surfaces: creates the surface of a window just shown, destroys
    /// that of one just hidden, and applies changes to where one sits.
    pub fn sync(&mut self) {
        ADAPTERS.with(|a| {
            for adapter in a.borrow().iter() {
                if !self.surfaces.iter().any(|s| Rc::ptr_eq(&s.adapter, adapter)) {
                    self.surfaces.push(Surf {
                        adapter: adapter.clone(),
                        role: None,
                        pool: None,
                        configured: false,
                        frame_pending: false,
                        size: (0, 0),
                        scale: 1.0,
                        scaler: None,
                        output: None,
                    });
                }
            }
        });
        for i in 0..self.surfaces.len() {
            let want = self.surfaces[i].adapter.visible.get();
            if let WindowKind::Lock(lock_spec) = &self.surfaces[i].adapter.kind {
                let output_name = lock_spec.output.clone();
                if want && self.surfaces[i].role.is_none() {
                    let Some(lock) = self.lock.active_lock().cloned() else { continue };
                    let Some(output) = output_named(&self.output_state, &output_name) else { continue };
                    // Never create a second lock surface for the same output (duplicate_output error).
                    if self.surfaces.iter().any(|other| other.role.as_ref().and_then(Role::as_lock).is_some_and(|l| l.output == output)) {
                        continue;
                    }
                    let scale = output_scale(&self.output_state, &output, self.viewporter.is_some());
                    let surface = self.compositor.create_surface(&self.qh);
                    let scaler = scaler(self.viewporter.as_ref(), self.fractional.as_ref(), &surface, &self.qh);
                    let lock_surface = self.lock.create_surface(&lock, surface, output, &self.qh);
                    // Protocol: never commit a lock surface before the first configure is acked.
                    let s = &mut self.surfaces[i];
                    s.scale = scale;
                    s.scaler = scaler;
                    s.role = Some(Role::Lock(lock_surface));
                    s.output = Some(output_name);
                    s.configured = false;
                    s.adapter.spec_dirty.set(false);
                } else if (!want || !self.lock.has_lock()) && self.surfaces[i].role.is_some() {
                    if let Some(role) = &self.surfaces[i].role {
                        self.idle.on_surface_unmapping(role.wl_surface());
                    }
                    self.surfaces[i].leave_and_unmap(&mut self.keyboard_focus, &mut self.modifiers, &mut self.pointer_focus, &mut self.applied_cursor);
                }
                continue;
            }
            let s = &mut self.surfaces[i];
            let layer_spec = |s: &Surf| match &s.adapter.kind {
                WindowKind::Layer(cell) => cell.borrow().clone(),
                WindowKind::Lock(_) => unreachable!(),
            };
            // A layer surface can't move to another output: shown on one, it is made anew.
            if s.role.is_some() && want && s.adapter.spec_dirty.get() && layer_spec(s).output != s.output {
                if let Some(role) = &s.role {
                    self.idle.on_surface_unmapping(role.wl_surface());
                }
                s.leave_and_unmap(&mut self.keyboard_focus, &mut self.modifiers, &mut self.pointer_focus, &mut self.applied_cursor);
            }
            if want && s.role.is_none() {
                let spec = layer_spec(s);
                let output = spec.output.as_deref().map(|name| output_named(&self.output_state, name));
                // A window bound to an output that isn't there waits for it.
                if output.as_ref().is_some_and(Option::is_none) {
                    continue;
                }
                let output = output.flatten();
                s.scale = output.as_ref().map_or(1.0, |o| output_scale(&self.output_state, o, self.viewporter.is_some()));
                let surface = self.compositor.create_surface(&self.qh);
                s.scaler = scaler(self.viewporter.as_ref(), self.fractional.as_ref(), &surface, &self.qh);
                let layer = self.layer_shell.create_layer_surface(&self.qh, surface, spec.layer, Some(spec.namespace.clone()), output.as_ref());
                apply_spec(&layer, &spec, s.adapter.surface_size(), &self.compositor);
                layer.commit();
                let (w, h) = s.adapter.surface_size();
                if let Draw::Gl(_, slot) = &s.adapter.draw {
                    *slot.borrow_mut() = crate::platform::gl::Target::new(layer.wl_surface(), w, h);
                }
                s.role = Some(Role::Layer(layer));
                s.output = spec.output;
                s.configured = false;
                s.adapter.spec_dirty.set(false);
            } else if !want && s.role.is_some() {
                if let Some(role) = &s.role {
                    self.idle.on_surface_unmapping(role.wl_surface());
                }
                s.leave_and_unmap(&mut self.keyboard_focus, &mut self.modifiers, &mut self.pointer_focus, &mut self.applied_cursor);
            } else if s.adapter.spec_dirty.get()
                && let Some(layer) = s.role.as_ref().and_then(Role::as_layer)
            {
                s.adapter.spec_dirty.set(false);
                let spec = layer_spec(s);
                apply_spec(layer, &spec, s.adapter.surface_size(), &self.compositor);
                layer.commit();
            }
        }
        ADAPTERS.with(|a| self.surfaces.retain(|s| a.borrow().iter().any(|w| Rc::ptr_eq(w, &s.adapter))));
        self.sync_idle_inhibitor();
        if self.pointer_focus.as_ref().and_then(|f| self.window_for(f)).is_some_and(|w| w.cursor_dirty.get()) {
            self.apply_focused_cursor(false);
        }
    }

    /// Draws every shown window that needs it and isn't waiting for a frame.
    pub fn render(&mut self) {
        let qh = self.qh.clone();
        for s in &mut self.surfaces {
            let Some(role) = &mut s.role else { continue };
            if !s.configured || s.frame_pending || !s.adapter.needs_redraw.get() {
                continue;
            }
            let PhysicalSize { width: w, height: h } = s.adapter.size.get();
            if w == 0 || h == 0 {
                continue;
            }
            let hooked = s.adapter.frame_hooks.try_borrow_mut().is_ok_and(|mut hooks| hooks.iter_mut().fold(false, |any, h| h() | any));
            s.adapter.hook_animating.set(hooked);
            s.adapter.needs_redraw.set(false);
            // The hook hid its window (an exit that ended): sync takes the surface away.
            if !s.adapter.visible.get() {
                continue;
            }
            let soft = match &s.adapter.draw {
                Draw::Soft(r) => r,
                draw => {
                    // The swap or present commits the frame request with the frame.
                    if let Role::Lock(ls) = role {
                        ls.ack_pending();
                    }
                    let surface = role.wl_surface().clone();
                    if hooked || s.adapter.window.has_active_animations() {
                        surface.frame(&qh, FrameCallbackData(surface.clone()));
                        s.frame_pending = true;
                    }
                    let t = Instant::now();
                    let drawn = match draw {
                        Draw::Gl(r, _) => r.render().is_ok(),
                        Draw::Soft(_) => false,
                    };
                    if !drawn {
                        // Nothing went out, so no frame callback comes: draw again next time round.
                        s.frame_pending = false;
                        s.adapter.needs_redraw.set(true);
                        continue;
                    }
                    s.adapter.record_frame(t.elapsed(), (w, h));
                    // Slint learns that an animation runs as it draws: one that started in this
                    // frame asks for the next now, rather than when the loop next wakes.
                    if !s.frame_pending && s.adapter.window.has_active_animations() {
                        surface.frame(&qh, FrameCallbackData(surface.clone()));
                        s.frame_pending = true;
                        surface.commit();
                    }
                    continue;
                }
            };
            let pool = s.pool.get_or_insert_with(|| SlotPool::new((w * h * 4 * 2) as usize, &self.shm).expect("shm pool"));
            let Ok((buffer, canvas)) = pool.create_buffer(w as i32, h as i32, w as i32 * 4, wl_shm::Format::Argb8888) else { continue };
            let pixels: &mut [Bgra8] = unsafe { std::slice::from_raw_parts_mut(canvas.as_mut_ptr() as *mut Bgra8, canvas.len() / 4) };
            let t = Instant::now();
            soft.render(pixels, w as usize);
            s.adapter.record_frame(t.elapsed(), (w, h));
            let surface = role.wl_surface().clone();
            surface.damage_buffer(0, 0, w as i32, h as i32);
            if s.adapter.window.has_active_animations() {
                surface.frame(&qh, FrameCallbackData(surface.clone()));
                s.frame_pending = true;
            }
            if buffer.attach_to(&surface).is_ok() {
                if let Role::Lock(ls) = role {
                    ls.ack_pending();
                }
                surface.commit();
            }
        }
    }

    /// Whether a shown window is animating, so the loop waits on frames, not timers.
    pub fn animating(&self) -> bool {
        self.surfaces.iter().any(|s| s.role.is_some() && (s.adapter.window.has_active_animations() || s.adapter.hook_animating.get()))
    }

    /// Shows the dimmed screen on an output in a premultiplied color, with a hole that
    /// takes no clicks (x, y, width, height), or hides it.
    pub fn set_dim(&mut self, dim: Option<event_loop::Dim>) {
        match (dim, &mut self.dim) {
            (Some((rgba, output, hole)), Some(dim)) if dim.output == output => {
                dim.rgba = rgba;
                dim.hole = hole;
                self.paint_dim();
            }
            (Some((rgba, output, hole)), _) => {
                let (Some(_), Some(viewporter)) = (&self.single_pixel, &self.viewporter) else { return };
                let on = output.as_deref().map(|name| output_named(&self.output_state, name));
                // On an output that isn't there, as the window over it waits for it: none.
                if on.as_ref().is_some_and(Option::is_none) {
                    self.dim = None;
                    return;
                }
                let on = on.flatten();
                let surface = self.compositor.create_surface(&self.qh);
                let viewport = viewporter.get_viewport(&surface, &self.qh, Noop);
                let layer = self.layer_shell.create_layer_surface(&self.qh, surface, Layer::Overlay, Some(String::from("speshell-dim")), on.as_ref());
                layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
                layer.set_exclusive_zone(-1);
                layer.set_keyboard_interactivity(KeyboardInteractivity::None);
                layer.commit();
                self.dim = Some(Dim { layer, viewport, buffer: None, rgba, size: (0, 0), output, hole });
            }
            (None, _) => self.dim = None,
        }
    }

    fn paint_dim(&mut self) {
        let (Some(dim), Some(spb)) = (&mut self.dim, &self.single_pixel) else { return };
        if dim.size.0 == 0 || dim.size.1 == 0 {
            return;
        }
        let c = |v: f32| (v.clamp(0.0, 1.0) as f64 * u32::MAX as f64) as u32;
        let buffer = spb.create_u32_rgba_buffer(c(dim.rgba[0]), c(dim.rgba[1]), c(dim.rgba[2]), c(dim.rgba[3]), &self.qh, Noop);
        let surface = dim.layer.wl_surface();
        let input = dim.hole.and_then(|(x, y, w, h)| {
            let region = region(&self.compositor, &[(0, 0, dim.size.0 as i32, dim.size.1 as i32)])?;
            region.subtract(x, y, w, h);
            Some(region)
        });
        surface.set_input_region(input.as_ref().map(Region::wl_region));
        surface.attach(Some(&buffer), 0, 0);
        dim.viewport.set_destination(dim.size.0 as i32, dim.size.1 as i32);
        surface.damage_buffer(0, 0, 1, 1);
        dim.layer.commit();
        if let Some(old) = dim.buffer.replace(buffer) {
            old.destroy();
        }
    }

    fn surf_mut(&mut self, surface: &WlSurface) -> Option<&mut Surf> {
        self.surfaces.iter_mut().find(|s| s.role.as_ref().is_some_and(|r| r.wl_surface() == surface))
    }

    fn window_for(&self, surface: &WlSurface) -> Option<Rc<LayerWindow>> {
        self.surfaces.iter().find(|s| s.role.as_ref().is_some_and(|r| r.wl_surface() == surface)).map(|s| s.adapter.clone())
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        clipboard::clear();
    }
}

fn output_named(outputs: &OutputState, name: &str) -> Option<wl_output::WlOutput> {
    outputs.outputs().find(|o| outputs.info(o).is_some_and(|i| i.name.as_deref() == Some(name)))
}

fn apply_spec(layer: &LayerSurface, spec: &LayerSpec, size: (u32, u32), compositor: &CompositorState) {
    layer.set_layer(spec.layer);
    layer.set_anchor(spec.anchor);
    layer.set_size(size.0, size.1);
    layer.set_exclusive_zone(spec.exclusive_zone);
    layer.set_margin(spec.margin.0, spec.margin.1, spec.margin.2, spec.margin.3);
    layer.set_keyboard_interactivity(spec.keyboard);
    let none = (!spec.input).then(|| region(compositor, &[])).flatten();
    layer.wl_surface().set_input_region(none.as_ref().map(Region::wl_region));
}

impl CompositorHandler for Shell {
    /// The integer scale, for compositors without fractional scaling.
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, factor: i32) {
        if self.pointer.as_ref().is_some_and(|p| p.surface() == surface) {
            self.apply_focused_cursor(true);
            return;
        }
        if self.fractional.is_none() || self.viewporter.is_none() {
            self.rescale(surface, factor as f64);
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, _: u32) {
        if let Some(s) = self.surf_mut(surface) {
            s.frame_pending = false;
            s.adapter.needs_redraw.set(true);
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
        if self.lock.can_create_surfaces()
            && let Some(name) = self.output_state.info(&output).and_then(|i| i.name)
            && let Some(hook) = self.hooks.lock.as_mut()
        {
            hook(LockEvent::OutputAdded(name));
        }
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.outputs_changed = true;
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        for still in self.stills.iter().filter(|s| s.output == output) {
            self.idle.on_surface_unmapping(still.layer.wl_surface());
        }
        self.stills.retain(|s| s.output != output);
        self.gamma.remove_output(&output);
        self.outputs_changed = true;
        let mut removed_name = self.output_state.info(&output).and_then(|i| i.name);
        for s in &mut self.surfaces {
            if s.role.as_ref().and_then(Role::as_lock).is_some_and(|l| l.output == output) {
                if removed_name.is_none() {
                    removed_name = s.output.clone();
                }
                if let Some(role) = &s.role {
                    self.idle.on_surface_unmapping(role.wl_surface());
                }
                s.leave_and_unmap(&mut self.keyboard_focus, &mut self.modifiers, &mut self.pointer_focus, &mut self.applied_cursor);
                let _ = s.adapter.window.hide();
            }
        }
        self.sync_idle_inhibitor();
        if self.lock.can_create_surfaces()
            && let Some(name) = removed_name
            && let Some(hook) = self.hooks.lock.as_mut()
        {
            hook(LockEvent::OutputRemoved(name));
        }
    }
}

impl LayerShellHandler for Shell {
    /// The compositor closes the surfaces on an output that goes away.
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        self.idle.on_surface_unmapping(layer.wl_surface());
        let closed = self.surfaces.iter_mut().find(|s| s.role.as_ref().and_then(Role::as_layer) == Some(layer)).map(|s| {
            s.leave_and_unmap(&mut self.keyboard_focus, &mut self.modifiers, &mut self.pointer_focus, &mut self.applied_cursor);
            // The window is closed: shown again, it gets a new surface.
            let _ = s.adapter.window.hide();
            s.adapter.clone()
        });
        if let (Some(adapter), Some(hook)) = (closed, self.hooks.closed.as_mut()) {
            hook(&adapter.window);
        }
        self.stills.retain(|s| &s.layer != layer);
        self.sync_idle_inhibitor();
        if self.dim.as_ref().is_some_and(|d| &d.layer == layer) {
            self.dim = None;
            // What the dim was under goes with it, as if it had been clicked.
            if let Some(hook) = self.hooks.dim_clicked.as_mut() {
                hook();
            }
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
        if self.configure_wallpaper(layer, c.new_size) {
            return;
        }
        let Some(s) = self.surfaces.iter_mut().find(|s| s.role.as_ref().and_then(Role::as_layer) == Some(layer)) else { return };
        let (pw, ph) = s.adapter.surface_size();
        let w = if c.new_size.0 > 0 { c.new_size.0 } else { pw.max(1) };
        let h = if c.new_size.1 > 0 { c.new_size.1 } else { ph.max(1) };
        // A new surface's GL window starts at its logical size: size it at its first configure.
        if (w, h) != s.size || !s.configured {
            s.size = (w, h);
            s.fit();
        }
        s.configured = true;
        s.adapter.needs_redraw.set(true);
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

/// Builds a region, for input regions.
pub fn region(compositor: &CompositorState, rects: &[(i32, i32, i32, i32)]) -> Option<Region> {
    let region = Region::new(compositor).ok()?;
    for &(x, y, w, h) in rects {
        region.add(x, y, w, h);
    }
    Some(region)
}
