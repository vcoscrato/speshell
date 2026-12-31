//! Slint on Wayland layer shell, drawn with GL or on the CPU when EGL can't start.

mod activation;
mod capture;
pub mod clipboard;
pub mod cuda;
mod cursor;
mod dim;
mod dmabuf;
mod event_loop;
pub mod film;
mod follow;
#[cfg(feature = "diagnostics")]
pub mod frames;
mod gamma;
pub mod gl;
mod idle;
pub mod input_method;
mod listeners;
mod lock;
mod proxy;
mod scale;
mod seat;
mod spec;
mod surface;
mod wallpaper;
mod window;

pub use capture::{Shot, capture, sweep};
pub use event_loop::{
    activation_token, caps_lock, film_supported, film_without_shell_supported, gamma_supported, init, lock_session, lock_supported, on_exit, outputs, scale_of,
    screen_origin, screen_size, set_dim, set_night_light, set_wallpaper, settled, unlock_session,
};
pub use follow::{Follow, follow_pointer};
pub use idle::{IdleWatch, idle_inhibit_supported, idle_inhibited, idle_inhibitor_active, idle_notify_supported, set_idle_inhibited, watch_idle};
pub use listeners::{
    LockEvent, Rect, Shade, on_back, on_caps_lock, on_clicked, on_closed, on_dim_clicked, on_gamma_failed, on_lock, on_outputs_changed, on_wallpaper_shown,
};
pub use spec::{LayerSpec, output, with_lock, with_spec};
pub use window::{LayerWindow, adapter_of, add_frame_hook, instantiate, keep_focus, release, update_spec};

use std::{
    cell::{Cell, RefCell},
    ffi::CStr,
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::FileExt,
    },
    rc::Rc,
    time::Duration,
};

use slint::platform::WindowEvent;
use smithay_client_toolkit::{
    activation::ActivationState,
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_registry,
    dispatch2::Dispatch2,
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
    shm::{Shm, ShmHandler},
};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    globals::GlobalList,
    protocol::{wl_buffer::WlBuffer, wl_keyboard, wl_output, wl_seat::WlSeat, wl_shm_pool::WlShmPool, wl_surface::WlSurface},
};
use wayland_protocols::{
    ext::{
        data_control::v1::client::ext_data_control_manager_v1::ExtDataControlManagerV1, idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1,
        session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    },
    wp::{
        fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        relative_pointer::zv1::client::zwp_relative_pointer_v1::ZwpRelativePointerV1,
        single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
        viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
    },
};
use wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_manager_v2::ZwpInputMethodManagerV2;

use dim::Dim;
use spec::WindowKind;
use surface::{Role, Surf, Terms};
use wallpaper::Wallpaper;
use window::adapters;

thread_local! {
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
        });
    });
}

fn mark_sync() {
    SYNC_DIRTY.set(true);
}

fn sync_pending() -> bool {
    SYNC_DIRTY.get()
}

/// For objects that tell nothing, or nothing that matters here.
struct Noop;

macro_rules! noop {
    ($($t:ty),*) => {$(
        impl Dispatch2<$t, Shell> for Noop {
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

/// The shell to the compositor: what it bound, its surfaces, and its input.
struct Shell {
    conn: Connection,
    qh: QueueHandle<Shell>,
    registry_state: RegistryState,
    output_state: OutputState,
    seat_state: SeatState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    single_pixel: Option<WpSinglePixelBufferManagerV1>,
    viewporter: Option<WpViewporter>,
    fractional: Option<WpFractionalScaleManagerV1>,
    lock: lock::SessionLock,
    captures: capture::Captures,
    idle: idle::Idle,
    gamma: gamma::Gamma,
    activation: Option<ActivationState>,
    surfaces: Vec<Surf>,
    dim: Option<Dim>,
    wallpaper: Wallpaper,
    outputs_changed: bool,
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
    fn new(conn: Connection, globals: &GlobalList, qh: QueueHandle<Shell>, loop_handle: calloop::LoopHandle<'static, Shell>) -> Self {
        if let Err(e) = gl::start(&conn, globals) {
            eprintln!("speshell: EGL: {e}; drawing on the CPU");
        }
        let seat_state = SeatState::new(globals, &qh);
        let seat = seat_state.seats().next();
        clipboard::init(&conn, globals, &qh, seat.as_ref());
        input_method::init(&conn, globals, &qh, seat.as_ref());
        idle::init(&conn, globals, &qh, seat.as_ref());
        Self {
            wallpaper: Wallpaper::new(&loop_handle),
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
            activation: ActivationState::bind(globals, &qh).ok(),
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
            Some(event_loop::Output { name: info.name?, at: info.logical_position.unwrap_or_default(), size: info.logical_size?, scale: self.output_scale(&o) })
        };
        self.output_state.outputs().filter_map(output).collect()
    }

    /// Gives surface `i` the role `role` makes on a new Wayland surface, at `output`'s scale.
    fn map_surf(&mut self, i: usize, output: Option<&wl_output::WlOutput>, name: Option<String>, role: impl FnOnce(&Self, WlSurface) -> Role) {
        let scale = output.map_or(1.0, |o| self.output_scale(o));
        let surface = self.compositor.create_surface(&self.qh);
        let scaler = self.scaler(&surface);
        let role = role(self, surface);
        self.surfaces[i].map(role, scaler, name, scale);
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
        if let Some(s) = self.surf_mut(surface) {
            s.rescale(scale);
        }
        self.rescale_wallpaper(surface, scale);
    }

    /// Maps, unmaps and reconfigures surfaces to match their windows; nothing to do unless
    /// something it reconciles changed since it last ran.
    fn sync(&mut self) {
        if !SYNC_DIRTY.replace(false) {
            return;
        }
        for adapter in adapters() {
            if !self.surfaces.iter().any(|s| Rc::ptr_eq(&s.adapter, &adapter)) {
                self.surfaces.push(Surf { adapter, mapped: None });
            }
        }
        // A surface given up here can free an output another one waits for, a pass later.
        let mut unmapped = false;
        for i in 0..self.surfaces.len() {
            let adapter = self.surfaces[i].adapter.clone();
            unmapped |= match &adapter.kind {
                WindowKind::Layer(spec) => self.sync_layer(i, &adapter, spec),
                WindowKind::Lock(output) => self.sync_lock(i, &adapter, output),
            };
        }
        let count = self.surfaces.len();
        let adapters = adapters();
        self.surfaces.retain(|s| adapters.iter().any(|w| Rc::ptr_eq(w, &s.adapter)));
        if unmapped || self.surfaces.len() != count {
            mark_sync();
        }
        self.sync_idle_inhibitor();
        self.apply_cursor();
    }

    /// Maps, unmaps or reconfigures layer surface `i` as its window has it; whether it was given up.
    fn sync_layer(&mut self, i: usize, adapter: &LayerWindow, spec: &RefCell<LayerSpec>) -> bool {
        let want = adapter.visible.get();
        // Each borrow of the spec ends before `unmap_surf`, whose events can reach
        // handlers that update it.
        let moved = self.surfaces[i].elsewhere(&spec.borrow());
        let unmap = self.surfaces[i].mapped.is_some() && (!want || moved);
        if unmap {
            self.unmap_surf(i);
        }
        if want && self.surfaces[i].mapped.is_none() {
            let spec = spec.borrow();
            let Some(output) = self.output_wanted(spec.output.as_deref()) else { return unmap };
            self.map_surf(i, output.as_ref(), spec.output.clone(), |shell, surface| {
                let layer = shell.layer_shell.create_layer_surface(&shell.qh, surface, spec.layer, Some(spec.namespace.clone()), output.as_ref());
                let terms = Terms::new(&spec, adapter.surface_size());
                terms.ask(&layer, None, &shell.compositor);
                layer.commit();
                Role::Layer(layer, terms)
            });
        } else if !unmap && adapter.spec_dirty.get() {
            self.surfaces[i].respec(&spec.borrow(), &self.compositor);
        }
        unmap
    }

    fn render(&mut self) {
        for s in &mut self.surfaces {
            s.render(&self.compositor, &self.shm, &self.qh);
        }
    }

    /// Once no window that shows still waits for its size, sets up one of those made for later, so
    /// that it then opens at once; false when all are.
    fn warm_up(&self) -> bool {
        !self.surfaces.iter().any(Surf::unsized_yet) && self.surfaces.iter().any(|s| s.adapter.set_up())
    }

    fn animating(&self) -> bool {
        self.surfaces.iter().any(|s| s.mapped.is_some() && s.adapter.animating())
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

    fn output_named(&self, name: &str) -> Option<wl_output::WlOutput> {
        self.output_state.outputs().find(|o| self.output_state.info(o).is_some_and(|i| i.name.as_deref() == Some(name)))
    }

    /// The output named, or Some(None) to leave it to the compositor when none is; None while the one named isn't there.
    fn output_wanted(&self, name: Option<&str>) -> Option<Option<wl_output::WlOutput>> {
        name.map_or(Some(None), |name| self.output_named(name).map(Some))
    }

    fn surf_mut(&mut self, surface: &WlSurface) -> Option<&mut Surf> {
        self.surfaces.iter_mut().find(|s| s.surface() == Some(surface))
    }

    fn window_for(&self, surface: &WlSurface) -> Option<Rc<LayerWindow>> {
        self.surfaces.iter().find(|s| s.surface() == Some(surface)).map(|s| s.adapter.clone())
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
            s.frame_due();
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
        self.wallpaper.stills.retain(|s| s.output != output);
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
        self.wallpaper.stills.retain(|s| &s.layer != layer);
        self.close_stand_in(layer);
        if self.dim.as_ref().is_some_and(|d| &d.layer == layer) {
            self.dim = None;
            listeners::emit_dim_clicked();
        }
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, c: LayerSurfaceConfigure, _: u32) {
        if self.configure_dim(layer, c.new_size) || self.configure_stand_in(layer) || self.configure_wallpaper(layer, c.new_size) {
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

/// `size` bytes of memory, all zero, for the compositor to read or map by descriptor.
fn memfd(name: &CStr, size: u64) -> io::Result<File> {
    // SAFETY: a NUL-terminated name and valid flags.
    let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: memfd_create returned a new descriptor that nothing else owns.
    let file = unsafe { File::from_raw_fd(fd) };
    file.set_len(size)?;
    // The compositor's mapping must never lose pages under it (SIGBUS) nor see the file
    // grow. Writes stay allowed: it maps shm pools writable.
    // SAFETY: fcntl on a descriptor this function owns.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
}

/// A `memfd` that holds `bytes`.
fn memfd_of(name: &CStr, bytes: &[u8]) -> io::Result<File> {
    let file = memfd(name, bytes.len() as u64)?;
    file.write_all_at(bytes, 0)?;
    Ok(file)
}

fn region(compositor: &CompositorState, rects: &[Rect]) -> Option<Region> {
    let region = Region::new(compositor).ok()?;
    for &(x, y, w, h) in rects {
        region.add(x, y, w, h);
    }
    Some(region)
}
