//! The shell's loop: Wayland, Slint's timers and what is posted to Slint's event loop, and
//! what was asked of the shell, run between frames.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use async_signal::{Signal, Signals};
use calloop_wayland_source::WaylandSource;
use futures_lite::StreamExt;
use slint::{
    PlatformError, Window,
    platform::{Clipboard, EventLoopProxy, Platform, WindowAdapter},
};
use smithay_client_toolkit::dispatch2::Dispatch2;
use wayland_client::{
    Connection, QueueHandle,
    globals::registry_queue_init,
    protocol::wl_callback::{self, WlCallback},
};

use crate::themes::wallpaper::Source;

use super::{
    Shell, clipboard, film,
    listeners::{Shade, emit_caps_lock, emit_outputs_changed},
    proxy::Proxy,
    sync_pending, window,
};

/// Something asked of the shell. One with a key replaces any still waiting under it: only
/// the latest dim, wallpaper or night light matters.
type Ask = (Option<&'static str>, Box<dyn FnOnce(&mut Shell)>);

macro_rules! flags {
    ($($static_name:ident => $getter:ident),+ $(,)?) => {
        thread_local! { $(static $static_name: Cell<bool> = const { Cell::new(false) };)+ }
        $(pub fn $getter() -> bool { $static_name.get() })+
    };
}

flags! {
    LOCK_SUPPORTED => lock_supported,
    GAMMA_SUPPORTED => gamma_supported,
    CAPS_LOCK => caps_lock,
    FILM_SUPPORTED => film_supported,
    FILM_WITHOUT_SHELL_SUPPORTED => film_without_shell_supported,
}

thread_local! {
    static ASKED: RefCell<Vec<Ask>> = const { RefCell::new(Vec::new()) };
    static EXIT_LISTENERS: RefCell<Vec<Box<dyn FnOnce()>>> = const { RefCell::new(Vec::new()) };
    static OUTPUTS: RefCell<Vec<Output>> = const { RefCell::new(Vec::new()) };
    static LOOP: RefCell<Option<EventLoop>> = const { RefCell::new(None) };
}

/// Runs `f` on the shell before the next frame.
pub(super) fn ask(key: Option<&'static str>, f: impl FnOnce(&mut Shell) + 'static) {
    ASKED.with_borrow_mut(|asked| {
        if key.is_some() {
            asked.retain(|(k, _)| *k != key);
        }
        asked.push((key, Box::new(f)));
    });
}

fn asked() -> bool {
    ASKED.with_borrow(|asked| !asked.is_empty())
}

pub fn set_dim(dim: Option<Shade>) {
    ask(Some("dim"), move |shell| shell.set_dim(dim));
}
pub fn set_wallpaper(paint: Option<Source>) {
    ask(Some("wallpaper"), move |shell| shell.set_wallpaper(paint));
}
pub fn set_night_light(kelvin: Option<u32>) {
    ask(Some("gamma"), move |shell| shell.set_night_light(kelvin));
}
pub fn lock_session() {
    ask(None, Shell::lock);
}
pub fn unlock_session() {
    ask(None, Shell::unlock);
}

pub fn activation_token(window: &Window, done: impl FnOnce(Option<String>) + 'static) {
    let (id, adapter) = (super::activation::ask(done), super::adapter_of(window));
    ask(None, move |shell| shell.request_token(id, adapter));
}

struct Settled(async_channel::Sender<()>);

impl Dispatch2<WlCallback, Shell> for Settled {
    fn event(&self, _: &mut Shell, _: &WlCallback, _: wl_callback::Event, _: &Connection, _: &QueueHandle<Shell>) {
        let _ = self.0.try_send(());
    }
}

/// Resolves once the compositor has done all it was asked, such as taking a closed window away
/// and giving the keyboard back to the app that had it.
pub async fn settled() {
    let (done, settled) = async_channel::bounded(1);
    ask(None, move |shell| {
        shell.sync();
        shell.conn.display().sync(&shell.qh, Settled(done));
    });
    let _ = settled.recv().await;
}

pub(super) fn set_caps_lock(on: bool) {
    if CAPS_LOCK.replace(on) != on {
        emit_caps_lock(on);
    }
}

pub(super) struct Output {
    pub name: String,
    /// Its place among the others.
    pub at: (i32, i32),
    pub size: (i32, i32),
    pub scale: f64,
}

/// The outputs' names.
pub fn outputs() -> Vec<String> {
    OUTPUTS.with_borrow(|o| o.iter().map(|o| o.name.clone()).collect())
}

pub fn scale_of(name: &str) -> f64 {
    OUTPUTS.with_borrow(|o| o.iter().find(|o| o.name == name).map_or(1.0, |o| o.scale))
}

/// What `of` takes from the output `name`, or from the first one; None without any.
fn of_output<T>(name: Option<&str>, of: impl FnOnce(&Output) -> T) -> Option<T> {
    OUTPUTS.with_borrow(|o| o.iter().find(|o| Some(o.name.as_str()) == name).or(o.first()).map(of))
}

/// The logical size of the output `name`, or of the first one.
pub fn screen_size(name: Option<&str>) -> (i32, i32) {
    of_output(name, |o| o.size).unwrap_or((1920, 1080))
}

/// Where the output `name`, or the first one, begins among the others.
pub fn screen_origin(name: Option<&str>) -> (i32, i32) {
    of_output(name, |o| o.at).unwrap_or_default()
}

/// The place on an output nearest to one: the pointer stops there.
pub(super) fn on_outputs((x, y): (f64, f64)) -> (f64, f64) {
    let on = |o: &Output| {
        let ((left, top), (w, h)) = (o.at, o.size);
        (x.clamp(left.into(), (left + w).into()), y.clamp(top.into(), (top + h).into()))
    };
    let off = |(on_x, on_y): (f64, f64)| (on_x - x).hypot(on_y - y);
    OUTPUTS.with_borrow(|all| all.iter().map(on).min_by(|a, b| off(*a).total_cmp(&off(*b))).unwrap_or((x, y)))
}

pub fn on_exit(f: impl FnOnce() + 'static) {
    EXIT_LISTENERS.with_borrow_mut(|l| l.push(Box::new(f)));
}

/// What Slint asks of the platform it runs on.
struct SlintPlatform {
    start: Instant,
    proxy: Proxy,
}

impl Platform for SlintPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(window::create())
    }
    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
    fn run_event_loop(&self) -> Result<(), PlatformError> {
        LOOP.take().expect("platform::init comes first").run()
    }
    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(self.proxy.clone()))
    }
    fn set_clipboard_text(&self, text: &str, kind: Clipboard) {
        clipboard::copy(text, kind);
    }
    fn clipboard_text(&self, kind: Clipboard) -> Option<String> {
        clipboard::paste(kind)
    }
}

struct EventLoop {
    inner: calloop::EventLoop<'static, Shell>,
    shell: Shell,
    proxy: Proxy,
}

/// Connects to the compositor and sets up the loop that `slint::run_event_loop_until_quit`
/// then runs.
pub fn init() {
    let (proxy, posted) = Proxy::new();
    slint::platform::set_platform(Box::new(SlintPlatform { start: Instant::now(), proxy: proxy.clone() })).expect("Slint platform");
    let conn = Connection::connect_to_env().expect("Wayland");
    let (globals, queue) = registry_queue_init(&conn).expect("Wayland registry");
    let qh = queue.handle();
    let inner: calloop::EventLoop<'static, Shell> = calloop::EventLoop::try_new().expect("event loop");
    WaylandSource::new(conn.clone(), queue).insert(inner.handle()).expect("Wayland source");
    {
        let proxy = proxy.clone();
        inner.handle().insert_source(posted, move |(), (), _| proxy.run_posted()).expect("event loop proxy");
    }
    let (films, without_shell) = film::supported(&globals);
    FILM_SUPPORTED.set(films);
    FILM_WITHOUT_SHELL_SUPPORTED.set(without_shell);
    let shell = Shell::new(conn, &globals, qh, inner.handle());
    LOCK_SUPPORTED.set(shell.lock.supported());
    GAMMA_SUPPORTED.set(shell.gamma.supported());
    LOOP.set(Some(EventLoop { inner, shell, proxy }));
    // systemd stops it so: it ends as it does when asked to quit.
    if let Ok(mut signals) = Signals::new([Signal::Term]) {
        let _ = slint::spawn_local(async move {
            signals.next().await;
            let _ = slint::quit_event_loop();
        });
    }
}

impl EventLoop {
    fn run(mut self) -> ! {
        let shell = &mut self.shell;
        loop {
            slint::platform::update_timers_and_animations();
            // Run what was asked, outputs and frame hooks until quiescent so requests made
            // during callbacks or render hooks never wait for an unrelated wakeup.
            for _ in 0..8 {
                for (_, f) in ASKED.take() {
                    f(shell);
                }
                if std::mem::take(&mut shell.outputs_changed) {
                    OUTPUTS.set(shell.outputs());
                    emit_outputs_changed();
                }
                if self.proxy.quitting() {
                    break;
                }
                // Both return at once unless a window, output or the lock changed; the
                // second catches what rendering changed (visibility, size, cursor).
                shell.sync();
                shell.render();
                shell.sync();
                if !asked() && !shell.outputs_changed && !sync_pending() {
                    break;
                }
            }
            if self.proxy.quitting() {
                break;
            }
            let next_timer = slint::platform::duration_until_next_timer_update();
            let timeout = if shell.warm_up() || asked() || sync_pending() {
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
