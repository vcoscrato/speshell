//! The OSD: a level or a state changed from outside Speshell's panels (the volume and
//! brightness keys, the microphone's mute, the touchpad, airplane mode), shown for a moment
//! at the bottom of the focused screen, over everything, never taking the keyboard. While
//! the pointer is on it, it stays, and a level shown can be set there.
//!
//! What the parts that own those values call:
//!
//! - `register_level(key, read, set)`, once: a level the OSD can show live, by key ("output",
//!   "input", "brightness", "keyboard"). `read` gives it as it is now, None while it isn't
//!   there; `set` takes the value the OSD's slider was dragged to.
//! - `show_level(key)`: shows that level; call it again as it changes to keep it up to date.
//! - `show(icon, title, detail)`: shows a state, as ("airplane", "Airplane mode on", "").
//! - `changed(key, value)`: whether a value read from outside is a change to show: not its
//!   first reading, nor one while `key` keeps quiet. None forgets the key, as when its
//!   device goes.
//! - `quiet(key)`: keeps `key` quiet for a moment, after a change Speshell made itself
//!   (which shows where it was made) or a device switch (which changes values by itself).

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use slint::{ComponentHandle, SharedString};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, Layer};

use crate::core::{hyprland, ipc, windows};
use crate::platform::{self, LayerSpec, with_spec};
use crate::{Osd, OsdWindow};

/// A level as the OSD shows it.
pub struct Level {
    /// Its panel's name and icon, for the header: "Audio", "audio-output-high".
    pub header: String,
    pub header_icon: String,
    /// The row's icon, as the level is now: "audio-output-mute".
    pub icon: String,
    /// From 0 to `maximum`, in steps of 1.
    pub value: f32,
    pub maximum: f32,
    /// The value as the row says it: "64%", "Muted", "Off".
    pub text: String,
}

struct Source {
    read: Box<dyn Fn() -> Option<Level>>,
    set: Box<dyn Fn(f32)>,
}

/// How long it stays after the last change, or after the pointer leaves it.
const STAY: Duration = Duration::from_millis(1200);
/// How long a key keeps quiet after `quiet`.
const QUIET: Duration = Duration::from_millis(1200);
/// How high above the screen's edge it sits.
const MARGIN: i32 = 64;

thread_local! {
    static LEVELS: RefCell<Vec<(&'static str, Rc<Source>)>> = const { RefCell::new(Vec::new()) };
    static SEEN: RefCell<HashMap<String, f64>> = RefCell::new(HashMap::new());
    static QUIET_UNTIL: RefCell<HashMap<String, Instant>> = RefCell::new(HashMap::new());
    static WINDOW: RefCell<Option<OsdWindow>> = const { RefCell::new(None) };
    /// The level shown, "" for a state.
    static SHOWN: RefCell<String> = const { RefCell::new(String::new()) };
    static HOVERED: Cell<bool> = const { Cell::new(false) };
    static HIDE: slint::Timer = slint::Timer::default();
    static GONE: slint::Timer = slint::Timer::default();
}

fn window() -> Option<OsdWindow> {
    WINDOW.with(|w| w.borrow().as_ref().map(|w| w.clone_strong()))
}

fn source(key: &str) -> Option<Rc<Source>> {
    LEVELS.with(|l| l.borrow().iter().find(|(k, _)| *k == key).map(|(_, s)| s.clone()))
}

/// A level the OSD can show by `key`: `read` gives it as it is, `set` takes a new value.
pub fn register_level(key: &'static str, read: impl Fn() -> Option<Level> + 'static, set: impl Fn(f32) + 'static) {
    let source = Rc::new(Source { read: Box::new(read), set: Box::new(set) });
    LEVELS.with(|l| {
        let mut l = l.borrow_mut();
        l.retain(|(k, _)| *k != key);
        l.push((key, source));
    });
}

fn fill(level: &Level, with_value: bool) {
    let Some(w) = window() else { return };
    let osd = w.global::<Osd>();
    osd.set_level(true);
    osd.set_header(level.header.as_str().into());
    osd.set_header_icon(level.header_icon.as_str().into());
    osd.set_icon(level.icon.as_str().into());
    osd.set_maximum(level.maximum);
    osd.set_value_text(level.text.as_str().into());
    if with_value {
        osd.set_value(level.value);
    }
}

/// Shows the level `key` live; one not registered, or not there, shows nothing.
pub fn show_level(key: &str) {
    let Some(level) = source(key).and_then(|s| (s.read)()) else { return };
    SHOWN.set(key.to_string());
    fill(&level, true);
    present();
}

/// Shows a state: its icon, as "airplane", its title and a detail line.
pub fn show(icon: &str, title: &str, detail: &str) {
    let Some(w) = window() else { return };
    SHOWN.set(String::new());
    let osd = w.global::<Osd>();
    osd.set_level(false);
    osd.set_icon(if icon.is_empty() { "info" } else { icon }.into());
    osd.set_title(title.into());
    osd.set_detail(detail.into());
    present();
}

/// Keeps `key` quiet for a moment.
pub fn quiet(key: &str) {
    let until = Instant::now() + QUIET;
    QUIET_UNTIL.with(|q| {
        let mut q = q.borrow_mut();
        let at = q.entry(key.to_string()).or_insert(until);
        *at = (*at).max(until);
    });
}

/// Whether `value`, as `key` reads now, is a change to show.
pub fn changed(key: &str, value: Option<f64>) -> bool {
    let before = SEEN.with(|s| {
        let mut s = s.borrow_mut();
        match value {
            Some(v) => s.insert(key.to_string(), v),
            None => s.remove(key),
        }
    });
    let quiet = QUIET_UNTIL.with(|q| q.borrow().get(key).is_some_and(|until| Instant::now() < *until));
    matches!((before, value), (Some(b), Some(v)) if b != v) && !quiet
}

/// Pops the card in on the focused screen, or keeps it up, for another moment.
fn present() {
    let Some(w) = window() else { return };
    let screen = hyprland::focused_monitor();
    if let Some(a) = platform::adapter_of(w.window()) {
        a.update_spec(|s| s.output = (!screen.is_empty()).then_some(screen));
    }
    GONE.with(slint::Timer::stop);
    if w.window().is_visible() {
        // Called back while fading out, it comes back from there.
        w.set_shown(true);
    } else {
        w.set_shown(false);
        let _ = w.show();
        // A moment after it maps, so it pops in from there.
        slint::Timer::single_shot(Duration::from_millis(30), || {
            if let Some(w) = window().filter(|w| w.window().is_visible()) {
                w.set_shown(true);
            }
        });
    }
    HIDE.with(|t| t.start(slint::TimerMode::SingleShot, STAY, dismiss));
}

/// Fades the card out and then unmaps the window; not while the pointer is on it.
fn dismiss() {
    if HOVERED.get() {
        return;
    }
    let Some(w) = window() else { return };
    w.set_shown(false);
    GONE.with(|t| {
        t.start(slint::TimerMode::SingleShot, Duration::from_millis(180), || {
            if let Some(w) = window() {
                let _ = w.hide();
            }
        })
    });
}

fn hovered(on: bool) {
    HOVERED.set(on);
    if !on && window().is_some_and(|w| w.window().is_visible()) {
        HIDE.with(|t| t.start(slint::TimerMode::SingleShot, STAY, dismiss));
    }
}

/// The slider dragged: the level's part sets it, and the row says what it now is.
fn set(value: f32) {
    let key = SHOWN.with(|s| s.borrow().clone());
    let Some(source) = source(&key) else { return };
    (source.set)(value);
    if let Some(level) = (source.read)() {
        fill(&level, false);
    }
}

/// msg osd level NAME, or msg osd ICON TITLE [| DETAIL]: what a script can show.
fn command(args: &str) -> String {
    match args.split_once(' ') {
        Some(("level", key)) if source(key.trim()).is_some() => show_level(key.trim()),
        Some(("level", key)) => return format!("no level {}", key.trim()),
        Some((icon, text)) => {
            let (title, detail) = text.split_once(" | ").unwrap_or((text, ""));
            show(icon, title.trim(), detail.trim());
        }
        None => return "osd level NAME | osd ICON TITLE [| DETAIL]".into(),
    }
    String::new()
}

pub fn start() {
    let made = with_spec(
        LayerSpec { namespace: "speshell-osd".into(), layer: Layer::Overlay, anchor: Anchor::BOTTOM, margin: (0, 0, MARGIN, 0), ..Default::default() },
        || OsdWindow::new().expect("osd window"),
    );
    let osd = made.global::<Osd>();
    osd.on_set(set);
    osd.on_hovered(hovered);
    osd.set_icon(SharedString::from("info"));
    windows::add("osd", windows::Win::Osd(made.clone_strong()));
    WINDOW.set(Some(made));
    ipc::register("osd", "level NAME | ICON TITLE [| DETAIL]", command);
}
