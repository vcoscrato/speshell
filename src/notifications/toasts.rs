//! The toasts' window: in the corner of the focused screen across from the bar, clear of it,
//! above windows and never taking the keyboard. It is mapped while toasts show.

use std::cell::RefCell;

use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, Layer};

use crate::ToastWindow;
use crate::core::{hyprland, windows};
use crate::platform::{self, LayerSpec, with_spec};

/// The room between the toasts and the screen's edges.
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

/// Puts the toasts in their corner again, as the bar's edge changed.
pub fn place() {
    let Some(w) = window() else { return };
    w.set_from_bottom(super::from_bottom());
    if let Some(a) = platform::adapter_of(w.window()) {
        a.update_spec(|s| s.anchor = anchor());
    }
}

/// Maps the window for a toast that comes, on the screen focused then.
pub fn show() {
    let Some(w) = window() else { return };
    let screen = hyprland::focused_monitor();
    let output = (!screen.is_empty()).then_some(screen);
    if let Some(a) = platform::adapter_of(w.window()) {
        a.update_spec(|s| {
            s.output = output;
            s.anchor = anchor();
        });
    }
    w.set_from_bottom(super::from_bottom());
    if !w.window().is_visible() {
        let _ = w.show();
    }
}

pub fn hide() {
    let Some(w) = window() else { return };
    w.set_held(0.0);
    let _ = w.hide();
}

/// Keeps the window's height while a toast leaves, so its fade isn't cut off and the rest
/// close up inside it; off, it takes the toasts' height again.
pub fn hold_height(on: bool) {
    let Some(w) = window() else { return };
    if !on {
        w.set_held(0.0);
    } else if w.get_held() == 0.0 && w.window().is_visible() {
        w.set_held(w.window().size().height as f32 / w.window().scale_factor());
    }
}

/// An activation token from the click on a toast, so the app it goes to may take the focus;
/// None where the compositor gives none.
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
    windows::add("toasts", windows::Win::Toasts(made.clone_strong()));
    WINDOW.set(Some(made));
    // Its screen went, and its surface with it: the toasts come back on another.
    platform::on_closed(|closed| {
        let Some(w) = window().filter(|w| std::ptr::eq(w.window(), closed)) else { return };
        if super::has_toasts() {
            if let Some(a) = platform::adapter_of(w.window()) {
                a.update_spec(|s| s.output = None);
            }
            let _ = w.show();
        }
    });
}
