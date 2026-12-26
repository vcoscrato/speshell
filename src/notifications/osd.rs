//! The OSD: a level or a state changed from outside Speshell's panels, shown briefly at the
//! bottom of the focused screen, over everything, never taking the keyboard.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, Layer};

use crate::bar;
use crate::core::{compositor, ipc, settings, windows};
use crate::platform::{self, LayerSpec, with_spec};
use crate::{Osd, OsdState, OsdWindow};

pub struct Level {
    pub header: String,
    pub icon: String,
    pub value: f32,
    pub maximum: f32,
    pub text: String,
}

struct Source {
    read: Box<dyn Fn() -> Option<Level>>,
    set: Box<dyn Fn(f32)>,
}

const STAY: Duration = Duration::from_millis(1200);
const QUIET: Duration = Duration::from_millis(1200);
const MARGIN: i32 = 64;

#[derive(Default)]
struct State {
    levels: Vec<(&'static str, Rc<Source>)>,
    seen: HashMap<String, f64>,
    quiet_until: HashMap<String, Instant>,
    window: Option<OsdWindow>,
    shown: String,
    screen: String,
    hovered: bool,
    hide: slint::Timer,
    gone: slint::Timer,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn window() -> Option<OsdWindow> {
    STATE.with(|s| s.borrow().window.as_ref().map(|w| w.clone_strong()))
}

fn source(key: &str) -> Option<Rc<Source>> {
    STATE.with(|s| s.borrow().levels.iter().find(|(k, _)| *k == key).map(|(_, src)| src.clone()))
}

pub fn register_level(key: &'static str, read: impl Fn() -> Option<Level> + 'static, set: impl Fn(f32) + 'static) {
    let source = Rc::new(Source { read: Box::new(read), set: Box::new(set) });
    with(|s| {
        s.levels.retain(|(k, _)| *k != key);
        s.levels.push((key, source));
    });
}

fn fill(level: &Level, value: f32) {
    let Some(w) = window() else { return };
    w.global::<Osd>().set_state(OsdState {
        level: true,
        header: level.header.as_str().into(),
        icon: level.icon.as_str().into(),
        value,
        maximum: level.maximum,
        value_text: level.text.as_str().into(),
        ..Default::default()
    });
}

/// Shows the level `key`, on its way from what it was `before` if that is known.
pub fn show_level(key: &str, before: Option<f32>) {
    let (Some(w), Some(level)) = (window(), source(key).and_then(|s| (s.read)())) else { return };
    with(|s| key.clone_into(&mut s.shown));
    // A hidden window starts from there, and moves once it shows.
    let from = before.filter(|_| !w.window().is_visible());
    fill(&level, from.unwrap_or(level.value));
    present();
}

/// Moves the level on show to where it is now.
fn settle() {
    let key = with(|s| s.shown.clone());
    if let Some(level) = source(&key).and_then(|s| (s.read)()) {
        fill(&level, level.value);
    }
}

pub fn show(icon: &str, title: &str, detail: &str) {
    let Some(w) = window() else { return };
    with(|s| s.shown.clear());
    w.global::<Osd>().set_state(OsdState {
        icon: if icon.is_empty() { "info" } else { icon }.into(),
        title: title.into(),
        detail: detail.into(),
        maximum: 100.0,
        ..Default::default()
    });
    present();
}

pub fn quiet(key: &str) {
    let until = Instant::now() + QUIET;
    with(|s| {
        let at = s.quiet_until.entry(key.to_string()).or_insert(until);
        *at = (*at).max(until);
    });
}

pub fn changed(key: &str, value: Option<f64>) -> bool {
    with(|s| {
        let before = match value {
            Some(v) => s.seen.insert(key.to_string(), v),
            None => s.seen.remove(key),
        };
        let quiet = s.quiet_until.get(key).is_some_and(|until| Instant::now() < *until);
        matches!((before, value), (Some(b), Some(v)) if b != v) && !quiet
    })
}

fn present() {
    let Some(w) = window() else { return };
    let screen = compositor::focused_output();
    with(|s| s.screen.clone_from(&screen));
    platform::update_spec(w.window(), |s| s.output = (!screen.is_empty()).then_some(screen));
    with(|s| s.gone.stop());
    if w.window().is_visible() {
        w.set_shown(true);
    } else {
        w.set_shown(false);
        let _ = w.show();
        slint::Timer::single_shot(Duration::from_millis(30), || {
            if let Some(w) = window().filter(|w| w.window().is_visible()) {
                w.set_shown(true);
                settle();
            }
        });
    }
    with(|s| s.hide.start(slint::TimerMode::SingleShot, STAY, dismiss));
}

/// The screen it shows on, and its window's top left there.
pub fn placed() -> Option<(String, (f32, f32))> {
    let w = window().filter(|w| w.window().is_visible())?;
    let screen = with(|s| s.screen.clone());
    let (width, height) = platform::screen_size(Some(&screen));
    let size = w.window().size().to_logical(w.window().scale_factor());
    // A bar along the bottom moves it up.
    let bottom = height - MARGIN - if bar::at_top() { 0 } else { bar::reach() + settings::get().bar.gap as i32 };
    let room = w.global::<crate::Shadow>().get_room();
    Some((screen, ((width as f32 - size.width) / 2.0, bottom as f32 + room - size.height)))
}

fn dismiss() {
    if STATE.with(|s| s.borrow().hovered) {
        return;
    }
    let Some(w) = window() else { return };
    w.set_shown(false);
    with(|s| {
        s.gone.start(slint::TimerMode::SingleShot, Duration::from_millis(180), || {
            if let Some(w) = window() {
                let _ = w.hide();
            }
        });
    });
}

fn hovered(on: bool) {
    let Some(w) = with(|s| {
        s.hovered = on;
        if on {
            s.hide.stop();
            s.gone.stop();
        }
        s.window.as_ref().map(|w| w.clone_strong())
    }) else {
        return;
    };
    if !w.window().is_visible() {
        return;
    }
    if on {
        w.set_shown(true);
    } else {
        with(|s| s.hide.start(slint::TimerMode::SingleShot, STAY, dismiss));
    }
}

fn set(value: f32) {
    let key = STATE.with(|s| s.borrow().shown.clone());
    let Some(source) = source(&key) else { return };
    (source.set)(value);
    if let Some(level) = (source.read)() {
        fill(&level, value);
    }
}

fn command(args: &str) -> Option<String> {
    match args.split_once(' ') {
        Some(("level", key)) if source(key.trim()).is_some() => show_level(key.trim(), None),
        Some(("level", key)) => return Some(format!("error: no level {}", key.trim())),
        Some((icon, text)) => {
            let (title, detail) = text.split_once(" | ").unwrap_or((text, ""));
            show(icon, title.trim(), detail.trim());
        }
        None => return None,
    }
    Some(String::new())
}

pub const COMMAND: ipc::Command = ipc::Command::new("osd", "level NAME | ICON TITLE [| DETAIL]", command).early();

pub fn start() {
    let made = with_spec(
        LayerSpec { namespace: "speshell-osd".into(), layer: Layer::Overlay, anchor: Anchor::BOTTOM, margin: (0, 0, MARGIN, 0), ..Default::default() },
        || OsdWindow::new().expect("osd window"),
    );
    let room = made.global::<crate::Shadow>().get_room() as i32;
    platform::update_spec(made.window(), |s| s.room = (room, room, room, room));
    let osd = made.global::<Osd>();
    osd.set_state(OsdState { icon: "info".into(), maximum: 100.0, ..Default::default() });
    crate::slint_set!(osd, on_set => set, on_hovered => hovered);
    windows::add("osd", windows::Win::Osd(made.clone_strong()));
    with(|s| s.window = Some(made));
}
