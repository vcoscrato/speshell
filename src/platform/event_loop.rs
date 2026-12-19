//! The shell's loop: Wayland, Slint's timers and what is posted to Slint's event loop, and
//! platform requests applied between frames.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use calloop_wayland_source::WaylandSource;
use slint::Window;
use wayland_client::{Connection, globals::registry_queue_init};

use crate::core::Listeners;

use super::{
    IdleWatchId, LockEvent, Paint, Shell, SlintPlatform, gl,
    lock::{LockError, LockState},
    proxy::Proxy,
};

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
    lock: Vec<bool>,
    gamma: Option<Option<u32>>,
}

impl Asked {
    fn is_empty(&self) -> bool {
        self.dim.is_none()
            && self.wallpaper.is_none()
            && self.idle_ops.is_empty()
            && self.idle_inhibited.is_none()
            && self.tokens.is_empty()
            && self.lock.is_empty()
            && self.gamma.is_none()
    }
}

macro_rules! flags {
    ($($static_name:ident => $getter:ident),+ $(,)?) => {
        thread_local! { $(static $static_name: Cell<bool> = const { Cell::new(false) };)+ }
        $(pub fn $getter() -> bool { $static_name.get() })+
    };
}

macro_rules! events {
    ($($static_name:ident ($($arg:ident: $ty:ty),*) => $on:ident, $emit:ident);+ $(;)?) => {
        thread_local! { $(static $static_name: Listeners<dyn Fn($($ty),*)> = const { Listeners::new() };)+ }
        $(
            pub fn $on(f: impl Fn($($ty),*) + 'static) { $static_name.with(|l| l.add(Rc::new(f))); }
            pub(super) fn $emit($($arg: $ty),*) { $static_name.with(|l| l.each(|f| f($($arg),*))); }
        )+
    };
}

flags! {
    IDLE_NOTIFY_SUPPORTED => idle_notify_supported,
    IDLE_INHIBIT_SUPPORTED => idle_inhibit_supported,
    IDLE_INHIBITED => idle_inhibited,
    IDLE_INHIBITOR_ACTIVE => idle_inhibitor_active,
    LOCK_SUPPORTED => lock_supported,
    GAMMA_SUPPORTED => gamma_supported,
    CAPS_LOCK => caps_lock,
}

events! {
    OUTPUT_LISTENERS() => on_outputs_changed, emit_outputs_changed;
    DIM_LISTENERS() => on_dim_clicked, emit_dim_clicked;
    CLOSED_LISTENERS(window: &Window) => on_closed, emit_closed;
    LOCK_LISTENERS(event: &LockEvent) => on_lock, emit_lock;
    CAPS_LISTENERS(on: bool) => on_caps_lock, emit_caps_lock;
    GAMMA_LISTENERS(name: &str) => on_gamma_failed, emit_gamma_failed;
    WALLPAPER_LISTENERS(name: &str) => on_wallpaper_shown, emit_wallpaper_shown;
}

thread_local! {
    static ASKED: RefCell<Asked> = RefCell::default();
    static EXIT_LISTENERS: RefCell<Vec<Box<dyn FnOnce()>>> = const { RefCell::new(Vec::new()) };
    static OUTPUTS: RefCell<Vec<(String, (i32, i32))>> = const { RefCell::new(Vec::new()) };
    static SCALES: RefCell<Vec<(String, f64)>> = const { RefCell::new(Vec::new()) };
    static LOOP: RefCell<Option<EventLoop>> = const { RefCell::new(None) };
}

fn ask(f: impl FnOnce(&mut Asked)) {
    ASKED.with(|a| f(&mut a.borrow_mut()));
}

pub fn set_dim(dim: Option<Dim>) {
    ask(|a| a.dim = Some(dim));
}
pub fn set_wallpaper(paint: Option<Paint>) {
    ask(|a| a.wallpaper = Some(paint));
}
pub fn set_night_light(kelvin: Option<u32>) {
    ask(|a| a.gamma = Some(kelvin));
}
pub fn lock_session() {
    ask(|a| a.lock.push(true));
}
pub fn unlock_session() {
    ask(|a| a.lock.push(false));
}

pub fn watch_idle(timeout_ms: u32, on_change: impl FnMut(bool) + 'static) -> Option<IdleWatchId> {
    if !IDLE_NOTIFY_SUPPORTED.get() {
        return None;
    }
    let id = IdleWatchId::next();
    ask(|a| a.idle_ops.push(IdleOp::Watch(id, timeout_ms, Box::new(on_change))));
    Some(id)
}

pub fn unwatch_idle(id: IdleWatchId) {
    super::idle::mark_cancelled(id);
    ask(|a| a.idle_ops.push(IdleOp::Unwatch(id)));
}

pub fn set_idle_inhibited(inhibit: bool) {
    IDLE_INHIBITED.set(inhibit);
    ask(|a| a.idle_inhibited = Some(inhibit));
}

pub fn activation_token(window: &Window, done: impl FnOnce(Option<String>) + 'static) {
    let (id, adapter) = (super::activation::ask(done), super::adapter_of(window));
    ask(|a| a.tokens.push((id, adapter)));
}

pub(super) fn set_caps_lock(on: bool) {
    if CAPS_LOCK.replace(on) != on {
        emit_caps_lock(on);
    }
}

pub fn outputs() -> Vec<(String, (i32, i32))> {
    OUTPUTS.with(|o| o.borrow().clone())
}
pub fn scale_of(name: &str) -> f64 {
    SCALES.with(|s| s.borrow().iter().find(|s| s.0 == name).map_or(1.0, |s| s.1))
}

pub fn screen_size(name: Option<&str>) -> (i32, i32) {
    OUTPUTS.with(|o| {
        let o = o.borrow();
        o.iter().find(|s| Some(s.0.as_str()) == name).or(o.first()).map_or((1920, 1080), |s| s.1)
    })
}

pub fn on_exit(f: impl FnOnce() + 'static) {
    EXIT_LISTENERS.with(|l| l.borrow_mut().push(Box::new(f)));
}

struct EventLoop {
    inner: calloop::EventLoop<'static, Shell>,
    shell: Shell,
    proxy: Proxy,
}

/// Connects to the compositor and sets up the loop that `slint::run_event_loop_until_quit`
/// then runs.
pub fn init() {
    let (proxy, posted) = SlintPlatform::install();
    let conn = Connection::connect_to_env().expect("Wayland");
    let (globals, queue) = registry_queue_init(&conn).expect("Wayland registry");
    if gl::wanted() {
        gl::pick_vendor(&conn, &globals);
    }
    let qh = queue.handle();
    let inner: calloop::EventLoop<'static, Shell> = calloop::EventLoop::try_new().expect("event loop");
    WaylandSource::new(conn.clone(), queue).insert(inner.handle()).expect("Wayland source");
    {
        let proxy = proxy.clone();
        inner.handle().insert_source(posted, move |_, _, _| proxy.run_posted()).expect("event loop proxy");
    }
    let shell = Shell::new(conn, &globals, qh, inner.handle());
    IDLE_NOTIFY_SUPPORTED.set(shell.idle.notify_supported());
    IDLE_INHIBIT_SUPPORTED.set(shell.idle.inhibit_supported());
    LOCK_SUPPORTED.set(shell.lock.supported());
    GAMMA_SUPPORTED.set(shell.gamma.supported());
    LOOP.set(Some(EventLoop { inner, shell, proxy }));
}

pub(super) fn run() -> ! {
    LOOP.take().expect("platform::init comes first").run()
}

fn drain_asked(shell: &mut Shell) {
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
            Err(LockError::AlreadyLocked) => {
                if shell.lock.state() == LockState::Locked {
                    emit_lock(&LockEvent::Locked);
                }
            }
            Err(LockError::Unsupported) => emit_lock(&LockEvent::Finished { was_locked: false }),
        }
    }
}

impl EventLoop {
    fn run(mut self) -> ! {
        let shell = &mut self.shell;
        loop {
            slint::platform::update_timers_and_animations();
            // Drain requests, outputs, and frame hooks until quiescent so requests queued
            // during callbacks or render hooks never wait for an unrelated wakeup.
            for _ in 0..8 {
                drain_asked(shell);
                if shell.take_outputs_changed() {
                    OUTPUTS.set(shell.outputs());
                    SCALES.set(shell.output_scales());
                    emit_outputs_changed();
                }
                if self.proxy.quitting() {
                    break;
                }
                shell.sync();
                shell.render();
                shell.sync();
                if ASKED.with(|a| a.borrow().is_empty()) && !shell.outputs_changed {
                    break;
                }
            }
            if self.proxy.quitting() {
                break;
            }
            if ASKED.with(|a| a.borrow().idle_inhibited.is_none()) {
                IDLE_INHIBITED.set(shell.idle.inhibited());
            }
            IDLE_INHIBITOR_ACTIVE.set(shell.idle.inhibitor_active());
            let next_timer = slint::platform::duration_until_next_timer_update();
            let timeout = if !ASKED.with(|a| a.borrow().is_empty()) {
                Some(Duration::ZERO)
            } else if shell.animating() {
                Some(next_timer.unwrap_or(Duration::from_millis(50)).min(Duration::from_millis(50)))
            } else {
                next_timer
            };
            if self.inner.dispatch(timeout, shell).is_err() {
                break;
            }
        }
        for f in EXIT_LISTENERS.with(|l| std::mem::take(&mut *l.borrow_mut())) {
            f();
        }
        // The process ends here: thread-local teardown would drop windows and their GL
        // contexts in no set order, after the Wayland state they draw through, and can hang
        // or abort. The compositor and the kernel reclaim all of it.
        let _ = std::io::Write::flush(&mut std::io::stdout());
        unsafe { libc::_exit(0) }
    }
}
