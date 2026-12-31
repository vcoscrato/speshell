//! What the shell asks of the page.
use std::cell::{Cell, RefCell};

use slint::Window;

use super::{
    listeners::{Shade, emit_caps_lock},
    screens, wake,
};
use crate::themes::wallpaper::Source;

type Ask = (Option<&'static str>, Box<dyn FnOnce()>);

thread_local! {
    static CAPS_LOCK: Cell<bool> = const { Cell::new(false) };
    static INHIBITED: Cell<bool> = const { Cell::new(false) };
    static ASKED: RefCell<Vec<Ask>> = const { RefCell::new(Vec::new()) };
}

/// Runs `f` on the next turn, in the place of what waits under the same key.
pub(super) fn ask(key: Option<&'static str>, f: impl FnOnce() + 'static) {
    ASKED.with_borrow_mut(|asked| {
        if key.is_some() {
            asked.retain(|(k, _)| *k != key);
        }
        asked.push((key, Box::new(f)));
    });
    wake();
}

pub(super) fn take_asked() -> Vec<Ask> {
    ASKED.take()
}

pub(super) fn asked() -> bool {
    ASKED.with_borrow(|asked| !asked.is_empty())
}

/// The page gives an app the keyboard as soon as it is asked.
pub async fn settled() {}

pub fn set_dim(dim: Option<Shade>) {
    ask(Some("dim"), move || screens::set_dim(dim));
}

pub fn set_wallpaper(paint: Option<Source>) {
    ask(Some("wallpaper"), move || screens::set_wallpaper(paint));
}

/// The night light's warmth, as a color over the screens.
pub fn set_night_light(kelvin: Option<u32>) {
    ask(Some("night"), move || screens::set_night_light(kelvin));
}

/// For the tools that record to say what they would do.
pub fn film_supported() -> bool {
    true
}

pub fn gamma_supported() -> bool {
    true
}

pub struct IdleWatch;

/// The visitor's own computer looks after its idling.
pub fn watch_idle(_: u32, _: impl Fn(bool) + 'static) -> Option<IdleWatch> {
    None
}

pub fn set_idle_inhibited(on: bool) {
    INHIBITED.set(on);
}
pub fn idle_inhibited() -> bool {
    INHIBITED.get()
}
pub fn idle_inhibitor_active() -> bool {
    INHIBITED.get()
}
pub fn idle_notify_supported() -> bool {
    false
}
pub fn idle_inhibit_supported() -> bool {
    true
}

pub fn activation_token(_: &Window, done: impl FnOnce(Option<String>) + 'static) {
    done(None);
}

pub fn caps_lock() -> bool {
    CAPS_LOCK.get()
}

pub(super) fn set_caps_lock(on: bool) {
    if CAPS_LOCK.replace(on) != on {
        emit_caps_lock(on);
    }
}

pub fn lock_supported() -> bool {
    true
}

/// A page ends without a word.
pub fn on_exit(_: impl FnOnce() + 'static) {}
