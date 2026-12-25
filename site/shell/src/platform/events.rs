//! What the shell asks of the page, and hears from it.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use slint::Window;

use super::{Paint, screens, wake};
use crate::core::Listeners;

pub enum LockEvent {
    Locked,
    #[allow(dead_code)] // A compositor's; a page never takes the lock away.
    Finished {
        was_locked: bool,
    },
    Unlocked,
}

pub type Dim = ([f32; 4], Option<String>, Option<(i32, i32, i32, i32)>);
type Ask = (Option<&'static str>, Box<dyn FnOnce()>);

macro_rules! events {
    ($($static_name:ident ($($arg:ident: $ty:ty),*) => $on:ident, $emit:ident);+ $(;)?) => {
        thread_local! { $(static $static_name: Listeners<dyn Fn($($ty),*)> = const { Listeners::new() };)+ }
        $(
            pub fn $on(f: impl Fn($($ty),*) + 'static) { $static_name.with(|l| l.add(Rc::new(f))); }
            pub(super) fn $emit($($arg: $ty),*) { $static_name.with(|l| l.each(|f| f($($arg),*))); }
        )+
    };
}

events! {
    OUTPUT_LISTENERS() => on_outputs_changed, emit_outputs_changed;
    DIM_LISTENERS() => on_dim_clicked, emit_dim_clicked;
    CLOSED_LISTENERS(window: &Window) => on_closed, emit_closed;
    LOCK_LISTENERS(event: &LockEvent) => on_lock, emit_lock;
    CAPS_LISTENERS(on: bool) => on_caps_lock, emit_caps_lock;
    WALLPAPER_LISTENERS(name: &str) => on_wallpaper_shown, emit_wallpaper_shown;
}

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

pub fn set_dim(dim: Option<Dim>) {
    ask(Some("dim"), move || screens::set_dim(dim));
}

pub fn set_wallpaper(paint: Option<Paint>) {
    ask(Some("wallpaper"), move || screens::set_wallpaper(paint));
}

/// The night light's warmth, as a color over the screens.
pub fn set_night_light(kelvin: Option<u32>) {
    ask(Some("night"), move || screens::set_night_light(kelvin));
}

pub fn gamma_supported() -> bool {
    true
}
pub fn on_gamma_failed(_: impl Fn(&str)) {}

pub type IdleWatchId = u32;

/// The visitor's own computer looks after its idling.
pub fn watch_idle(_: u32, _: impl Fn(bool) + 'static) -> Option<IdleWatchId> {
    None
}

pub fn unwatch_idle(_: IdleWatchId) {}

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
