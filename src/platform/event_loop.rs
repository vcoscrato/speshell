//! The shell's loop: Wayland, Slint's timers and what is posted to Slint's event loop, and
//! what the parts ask of the platform (the dim, the wallpaper), applied between frames.
//! Parts don't hold the platform: they ask here, and hear the outputs come and go, the dim
//! clicked, and a surface the compositor closed through the listeners they add.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use calloop_wayland_source::WaylandSource;
use slint::Window;
use wayland_client::{Connection, globals::registry_queue_init};

use super::{
    IdleWatchId, LockEvent, Paint, Shell, SlintPlatform, gl,
    lock::{LockError, LockState},
    proxy::Proxy,
};

/// The dim: a premultiplied colour over an output (None: the compositor's choice), and a
/// hole in it that takes no clicks.
pub type Dim = ([f32; 4], Option<String>, Option<(i32, i32, i32, i32)>);

enum IdleOp {
    Watch(IdleWatchId, u32, Box<dyn FnMut(bool)>),
    Unwatch(IdleWatchId),
}

#[derive(Default)]
struct Asked {
    dim: Option<Option<Dim>>,
    wallpaper: Option<Option<Paint>>,
    idle_ops: Vec<IdleOp>,
    idle_inhibited: Option<bool>,
    tokens: Vec<(u64, Option<Rc<super::LayerWindow>>)>,
    /// Session lock requests in order: true locks, false unlocks.
    lock: Vec<bool>,
    /// The night light's temperature, or None for none.
    gamma: Option<Option<u32>>,
}

type OnClosed = Rc<dyn Fn(&Window)>;
type OnGammaFailed = Rc<dyn Fn(&str)>;
type OnLock = Rc<dyn Fn(&LockEvent)>;
type OnWallpaperShown = Rc<dyn Fn(&str)>;

#[derive(Default)]
struct Listeners {
    outputs: Vec<Rc<dyn Fn()>>,
    dim_clicked: Vec<Rc<dyn Fn()>>,
    closed: Vec<OnClosed>,
    exit: Vec<Box<dyn FnOnce()>>,
    lock: Vec<OnLock>,
    caps_lock: Vec<Rc<dyn Fn(bool)>>,
    gamma_failed: Vec<OnGammaFailed>,
    wallpaper_shown: Vec<OnWallpaperShown>,
}

thread_local! {
    static ASKED: RefCell<Asked> = RefCell::default();
    static LISTENERS: RefCell<Listeners> = RefCell::default();
    static OUTPUTS: RefCell<Vec<(String, (i32, i32))>> = const { RefCell::new(Vec::new()) };
    static SCALES: RefCell<Vec<(String, f64)>> = const { RefCell::new(Vec::new()) };
    static IDLE_NOTIFY_SUPPORTED: Cell<bool> = const { Cell::new(false) };
    static IDLE_INHIBIT_SUPPORTED: Cell<bool> = const { Cell::new(false) };
    static IDLE_INHIBITED: Cell<bool> = const { Cell::new(false) };
    static IDLE_INHIBITOR_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static LOCK_SUPPORTED: Cell<bool> = const { Cell::new(false) };
    static GAMMA_SUPPORTED: Cell<bool> = const { Cell::new(false) };
    static CAPS_LOCK: Cell<bool> = const { Cell::new(false) };
}

/// Shows the dim, or hides it with None, before the next frame.
pub fn set_dim(dim: Option<Dim>) {
    ASKED.with(|a| a.borrow_mut().dim = Some(dim));
}

/// Shows a picture on every output's background, or none, before the next frame; the
/// picture there shows until the new one is painted.
pub fn set_wallpaper(paint: Option<Paint>) {
    ASKED.with(|a| a.borrow_mut().wallpaper = Some(paint));
}

/// Runs `f` with an output's name when the wallpaper last set shows there.
pub fn on_wallpaper_shown(f: impl Fn(&str) + 'static) {
    LISTENERS.with(|l| l.borrow_mut().wallpaper_shown.push(Rc::new(f)));
}

/// Whether the compositor advertises `ext-idle-notify-v1`.
pub fn idle_notify_supported() -> bool {
    IDLE_NOTIFY_SUPPORTED.get()
}

/// Watches for the seat being idle for `timeout_ms` ms; `on_change(true)` fires on `idled`
/// and `on_change(false)` on `resumed`. Returns `None` without `ext-idle-notify-v1`.
pub fn watch_idle(timeout_ms: u32, on_change: impl FnMut(bool) + 'static) -> Option<IdleWatchId> {
    if !IDLE_NOTIFY_SUPPORTED.get() {
        return None;
    }
    let id = IdleWatchId::next();
    ASKED.with(|a| a.borrow_mut().idle_ops.push(IdleOp::Watch(id, timeout_ms, Box::new(on_change))));
    Some(id)
}

/// Stops an idle watcher and destroys its `ext_idle_notification_v1`.
pub fn unwatch_idle(id: IdleWatchId) {
    ASKED.with(|a| a.borrow_mut().idle_ops.push(IdleOp::Unwatch(id)));
}

/// Whether the compositor advertises `zwp_idle_inhibit_manager_v1`.
pub fn idle_inhibit_supported() -> bool {
    IDLE_INHIBIT_SUPPORTED.get()
}

/// Inhibits compositor idle timeouts (keep awake) on a mapped shell surface, or clears it.
pub fn set_idle_inhibited(inhibit: bool) {
    IDLE_INHIBITED.set(inhibit);
    ASKED.with(|a| a.borrow_mut().idle_inhibited = Some(inhibit));
}

/// Whether idle inhibition (keep awake) is currently requested.
pub fn idle_inhibited() -> bool {
    IDLE_INHIBITED.get()
}

/// Whether an active `zwp_idle_inhibitor_v1` is currently attached to a mapped surface.
pub fn idle_inhibitor_active() -> bool {
    IDLE_INHIBITOR_ACTIVE.get()
}

/// Asks for an xdg-activation token with the last input, from `window`'s surface: `done`
/// hears it, or None when the compositor gives none.
pub fn activation_token(window: &Window, done: impl FnOnce(Option<String>) + 'static) {
    let id = super::activation::ask(done);
    let adapter = super::adapter_of(window);
    ASKED.with(|a| a.borrow_mut().tokens.push((id, adapter)));
}

/// Whether the compositor advertises `ext-session-lock-v1`.
pub fn lock_supported() -> bool {
    LOCK_SUPPORTED.get()
}

/// Locks the session before the next frame. Show one `with_lock` window per output right
/// after: each maps as the lock starts. `on_lock` hears `Locked` once every output is
/// covered, or `Finished` if the compositor refuses.
pub fn lock_session() {
    ASKED.with(|a| a.borrow_mut().lock.push(true));
}

/// Releases the session lock before the next frame; `on_lock` hears `Unlocked` once it is
/// released and the lock windows are hidden.
pub fn unlock_session() {
    ASKED.with(|a| a.borrow_mut().lock.push(false));
}

/// Runs `f` with each event of the session lock.
pub fn on_lock(f: impl Fn(&LockEvent) + 'static) {
    LISTENERS.with(|l| l.borrow_mut().lock.push(Rc::new(f)));
}

/// Whether the compositor offers gamma control (wlr-gamma-control-unstable-v1).
pub fn gamma_supported() -> bool {
    GAMMA_SUPPORTED.get()
}

/// Warms every output to `kelvin` before the next frame, outputs that come later too, or
/// gives them back as they were with None.
pub fn set_night_light(kelvin: Option<u32>) {
    ASKED.with(|a| a.borrow_mut().gamma = Some(kelvin));
}

/// Runs `f` with an output's name when it refuses the night light: another client holds
/// its gamma, or it has none. Setting the night light again asks it again.
pub fn on_gamma_failed(f: impl Fn(&str) + 'static) {
    LISTENERS.with(|l| l.borrow_mut().gamma_failed.push(Rc::new(f)));
}

/// Whether Caps Lock is on, as the keyboard last told a window of the shell.
pub fn caps_lock() -> bool {
    CAPS_LOCK.get()
}

/// Runs `f` when Caps Lock goes on or off.
pub fn on_caps_lock(f: impl Fn(bool) + 'static) {
    LISTENERS.with(|l| l.borrow_mut().caps_lock.push(Rc::new(f)));
}

pub(super) fn set_caps_lock(on: bool) {
    if CAPS_LOCK.replace(on) != on {
        for f in LISTENERS.with(|l| l.borrow().caps_lock.clone()) {
            f(on);
        }
    }
}

fn tell_lock(event: &LockEvent) {
    for f in LISTENERS.with(|l| l.borrow().lock.clone()) {
        f(event);
    }
}

/// The outputs, by name, with their logical sizes, as the compositor last told.
pub fn outputs() -> Vec<(String, (i32, i32))> {
    OUTPUTS.with(|o| o.borrow().clone())
}

/// The scale an output's surfaces draw at, 1 when it isn't known.
pub fn scale_of(name: &str) -> f64 {
    SCALES.with(|s| s.borrow().iter().find(|s| s.0 == name).map_or(1.0, |s| s.1))
}

/// An output's logical size: the named one's, else the first output's, else a guess.
pub fn screen_size(name: Option<&str>) -> (i32, i32) {
    OUTPUTS.with(|o| {
        let o = o.borrow();
        o.iter().find(|s| Some(s.0.as_str()) == name).or(o.first()).map_or((1920, 1080), |s| s.1)
    })
}

/// Runs `f` whenever outputs come, go, or change.
pub fn on_outputs_changed(f: impl Fn() + 'static) {
    LISTENERS.with(|l| l.borrow_mut().outputs.push(Rc::new(f)));
}

/// Runs `f` when the dim is clicked, or goes with its output.
pub fn on_dim_clicked(f: impl Fn() + 'static) {
    LISTENERS.with(|l| l.borrow_mut().dim_clicked.push(Rc::new(f)));
}

/// Runs `f` with a window whose surface the compositor closed (its output went); the
/// platform has hidden it.
pub fn on_closed(f: impl Fn(&Window) + 'static) {
    LISTENERS.with(|l| l.borrow_mut().closed.push(Rc::new(f)));
}

/// Runs `f` once the loop has ended, before the windows go.
pub fn on_exit(f: impl FnOnce() + 'static) {
    LISTENERS.with(|l| l.borrow_mut().exit.push(Box::new(f)));
}

pub struct EventLoop {
    inner: calloop::EventLoop<'static, Shell>,
    shell: Shell,
    proxy: Proxy,
}

/// Installs the platform and connects to the compositor; parts start after this.
pub fn init() -> EventLoop {
    let (proxy, posted) = SlintPlatform::install();
    let conn = Connection::connect_to_env().expect("Wayland");
    let (globals, queue) = registry_queue_init(&conn).expect("Wayland registry");
    if gl::wanted() {
        gl::pick_vendor(&conn, &globals);
    }
    let qh = queue.handle();
    let inner: calloop::EventLoop<'static, Shell> = calloop::EventLoop::try_new().expect("event loop");
    WaylandSource::new(conn.clone(), queue).insert(inner.handle()).expect("Wayland source");
    // What other threads, futures and timers post to Slint's event loop runs here.
    {
        let proxy = proxy.clone();
        inner.handle().insert_source(posted, move |_, _, _| proxy.run_posted()).expect("event loop proxy");
    }
    let mut shell = Shell::new(conn, &globals, qh, inner.handle());
    IDLE_NOTIFY_SUPPORTED.set(shell.idle_notify_supported());
    IDLE_INHIBIT_SUPPORTED.set(shell.idle_inhibit_supported());
    LOCK_SUPPORTED.set(shell.lock_supported());
    GAMMA_SUPPORTED.set(shell.gamma_supported());
    shell.hooks.gamma_failed = Some(Box::new(|name| {
        for f in LISTENERS.with(|l| l.borrow().gamma_failed.clone()) {
            f(&name);
        }
    }));
    shell.hooks.lock = Some(Box::new(|event| tell_lock(&event)));
    shell.hooks.wallpaper_shown = Some(Box::new(|name| {
        for f in LISTENERS.with(|l| l.borrow().wallpaper_shown.clone()) {
            f(&name);
        }
    }));
    shell.hooks.dim_clicked = Some(Box::new(|| {
        for f in LISTENERS.with(|l| l.borrow().dim_clicked.clone()) {
            f();
        }
    }));
    shell.hooks.closed = Some(Box::new(|window| {
        for f in LISTENERS.with(|l| l.borrow().closed.clone()) {
            f(window);
        }
    }));
    EventLoop { inner, shell, proxy }
}

impl EventLoop {
    /// Runs until `slint::quit_event_loop`.
    pub fn run(mut self) {
        let shell = &mut self.shell;
        loop {
            slint::platform::update_timers_and_animations();
            let asked = ASKED.take();
            if let Some(dim) = asked.dim {
                shell.set_dim(dim);
            }
            if let Some(paint) = asked.wallpaper {
                shell.set_wallpaper(paint);
            }
            for op in asked.idle_ops {
                match op {
                    IdleOp::Watch(id, timeout_ms, on_change) => shell.watch_idle(id, timeout_ms, on_change),
                    IdleOp::Unwatch(id) => shell.unwatch_idle(id),
                }
            }
            if let Some(kelvin) = asked.gamma {
                shell.set_night_light(kelvin);
            }
            if let Some(inhibit) = asked.idle_inhibited {
                shell.set_idle_inhibited(inhibit);
            }
            for (id, window) in asked.tokens {
                shell.request_token(id, window);
            }
            for lock in asked.lock {
                if !lock {
                    shell.unlock();
                    continue;
                }
                match shell.lock() {
                    Ok(()) => {}
                    // Held already: its `Locked` came, or is still to come.
                    Err(LockError::AlreadyLocked) => {
                        if shell.lock_state() == LockState::Locked {
                            tell_lock(&LockEvent::Locked);
                        }
                    }
                    Err(LockError::Unsupported) => tell_lock(&LockEvent::Finished { was_locked: false }),
                }
            }
            if shell.take_outputs_changed() {
                OUTPUTS.set(shell.outputs());
                SCALES.set(shell.output_scales());
                for f in LISTENERS.with(|l| l.borrow().outputs.clone()) {
                    f();
                }
            }
            if self.proxy.quitting() {
                break;
            }
            shell.sync();
            shell.render();
            // A frame hook may have hidden its window.
            shell.sync();
            IDLE_INHIBITED.set(shell.idle_inhibited());
            IDLE_INHIBITOR_ACTIVE.set(shell.idle_inhibitor_active());
            let next_timer = slint::platform::duration_until_next_timer_update();
            let timeout = if shell.animating() { Some(next_timer.unwrap_or(Duration::from_millis(50)).min(Duration::from_millis(50))) } else { next_timer };
            if self.inner.dispatch(timeout, shell).is_err() {
                break;
            }
        }
        for f in LISTENERS.with(|l| std::mem::take(&mut l.borrow_mut().exit)) {
            f();
        }
        super::forget_windows();
    }
}
