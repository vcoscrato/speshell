//! The toasts' window: in the corner of the focused screen across from the bar, clear of it,
//! above windows and never taking the keyboard. It is mapped while toasts show.

use std::cell::RefCell;

use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, Layer};

use crate::ToastWindow;
use crate::core::{compositor, windows};
use crate::platform::{self, LayerSpec, with_spec};

const MARGIN: i32 = 24;

thread_local! {
    static WINDOW: RefCell<Option<ToastWindow>> = const { RefCell::new(None) };
}

fn window() -> Option<ToastWindow> {
    WINDOW.with(|w| w.borrow().as_ref().map(|w| w.clone_strong()))
}

fn anchor() -> Anchor {
    if super::from_bottom() { Anchor::BOTTOM | Anchor::RIGHT } else { Anchor::TOP | Anchor::RIGHT }
}

pub fn place() {
    let Some(w) = window() else { return };
    w.set_from_bottom(super::from_bottom());
    platform::update_spec(w.window(), |s| s.anchor = anchor());
}

pub fn show() {
    let Some(w) = window() else { return };
    let screen = compositor::focused_output();
    platform::update_spec(w.window(), |s| {
        s.output = (!screen.is_empty()).then_some(screen);
        s.anchor = anchor();
    });
    w.set_from_bottom(super::from_bottom());
    if !w.window().is_visible() {
        let _ = w.show();
    }
}

pub fn hide() {
    if let Some(w) = window() {
        let _ = w.hide();
    }
}

pub fn token(done: impl FnOnce(Option<String>) + 'static) {
    match window() {
        Some(w) => platform::activation_token(w.window(), done),
        None => done(None),
    }
}

pub fn start() {
    let made = with_spec(
        LayerSpec { namespace: "speshell-toasts".into(), layer: Layer::Top, anchor: anchor(), margin: (MARGIN, MARGIN, MARGIN, MARGIN), ..Default::default() },
        || ToastWindow::new().expect("toast window"),
    );
    made.set_from_bottom(super::from_bottom());
    let room = made.global::<crate::Shadow>().get_room() as i32;
    platform::update_spec(made.window(), |s| s.room = (room, room, room, room));
    windows::add("toasts", windows::Win::Toasts(made.clone_strong()));
    WINDOW.set(Some(made));
    platform::on_closed(|closed| {
        let Some(w) = window().filter(|w| std::ptr::eq(w.window(), closed)) else { return };
        if super::has_toasts() {
            platform::update_spec(w.window(), |s| s.output = None);
            let _ = w.show();
        }
    });
}
