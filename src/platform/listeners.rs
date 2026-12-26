//! What the platform tells the rest of the shell.
use std::rc::Rc;

use slint::Window;

use crate::core::Listeners;

/// The shade over the windows: its color, premultiplied, its output, and what it leaves bright.
pub type Dim = ([f32; 4], Option<String>, Option<(i32, i32, i32, i32)>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockEvent {
    Locked,
    Finished { was_locked: bool },
    Unlocked,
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

events! {
    OUTPUT_LISTENERS() => on_outputs_changed, emit_outputs_changed;
    DIM_LISTENERS() => on_dim_clicked, emit_dim_clicked;
    BACK_LISTENERS() => on_back, emit_back;
    CLOSED_LISTENERS(window: &Window) => on_closed, emit_closed;
    LOCK_LISTENERS(event: &LockEvent) => on_lock, emit_lock;
    CAPS_LISTENERS(on: bool) => on_caps_lock, emit_caps_lock;
    GAMMA_LISTENERS(name: &str) => on_gamma_failed, emit_gamma_failed;
    WALLPAPER_LISTENERS(name: &str) => on_wallpaper_shown, emit_wallpaper_shown;
}
