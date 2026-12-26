//! The tooltips of the bar, the dropdown and the launcher, on a surface of their own: the bar is
//! too short to hold one, the dropdown's overhang it, and the launcher's would take its clicks
//! as a popup. Their Tooltips ask here through `Tips`; the
//! tooltip shows under what it names or over it, kept on the screen, and the bar's on the side
//! away from the screen's edge. The surface is made when first needed and unmapped between
//! tooltips.

use std::cell::{Cell, RefCell};

use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::TooltipWindow;
use crate::core::windows::{self, Win};
use crate::platform::{self, LayerSpec, with_spec};

/// The room between a tooltip and what it names, under it and over it, and from the screen's
/// sides.
const BELOW: f32 = 8.0;
const ABOVE: f32 = 4.0;
const SIDE: f32 = 4.0;

thread_local! {
    static WINDOW: RefCell<Option<TooltipWindow>> = const { RefCell::new(None) };
    /// What the tooltip shown names: its window, by address, and where it is there.
    static OWNER: Cell<Option<(usize, f32, f32)>> = const { Cell::new(None) };
}

fn address(window: &slint::Window) -> usize {
    window as *const slint::Window as usize
}

fn window() -> TooltipWindow {
    WINDOW.with(|w| {
        w.borrow_mut()
            .get_or_insert_with(|| {
                let made = with_spec(
                    LayerSpec {
                        namespace: "speshell-tooltip".into(),
                        layer: Layer::Overlay,
                        anchor: Anchor::TOP | Anchor::LEFT,
                        exclusive_zone: -1,
                        keyboard: KeyboardInteractivity::None,
                        input: false,
                        ..Default::default()
                    },
                    || TooltipWindow::new().expect("tooltip window"),
                );
                windows::add("tooltip", Win::Tooltip(made.clone_strong()));
                made
            })
            .clone_strong()
    })
}

/// Shows `text` for what is at `rect` (left, top, width, height) on `screen`, under it or
/// over it; `owner` names it.
fn show(owner: (usize, f32, f32), screen: String, rect: (f32, f32, f32, f32), text: &str, below: bool) {
    let tip = window();
    tip.set_text(text.into());
    let (width, height) = (tip.get_want_width(), tip.get_want_height());
    let (screen_width, screen_height) = platform::screen_size(Some(&screen));
    let left = (rect.0 + rect.2 / 2.0 - width / 2.0).clamp(SIDE, (screen_width as f32 - SIDE - width).max(SIDE));
    let top = if below { rect.1 + rect.3 + BELOW } else { rect.1 - ABOVE - height };
    let top = top.clamp(0.0, (screen_height as f32 - height).max(0.0));
    OWNER.set(Some(owner));
    let mut moved = false;
    if let Some(adapter) = platform::adapter_of(tip.window()) {
        adapter.update_spec(|s| {
            moved = s.output.as_deref() != Some(screen.as_str());
            s.output = Some(screen);
            s.margin = (top.round() as i32, 0, 0, left.round() as i32);
        });
    }
    // Another screen's surface goes, and this one's comes.
    if moved && tip.window().is_visible() {
        let _ = tip.hide();
    }
    if !tip.window().is_visible() {
        let _ = tip.show();
    }
}

/// The tooltip goes.
pub fn hide() {
    OWNER.set(None);
    if let Some(tip) = WINDOW.with(|w| w.borrow().as_ref().map(|t| t.clone_strong())) {
        let _ = tip.hide();
    }
}

/// The tooltip goes if it names something in `window`, as that window goes.
pub fn hide_for(window: &slint::Window) {
    hide_below(window, f32::NEG_INFINITY);
}

/// Keep tooltips for the strip that stays in place when the dashboard changes pages.
pub(super) fn hide_below(window: &slint::Window, top: f32) {
    if OWNER.get().is_some_and(|(owner, _, y)| owner == address(window) && y >= top) {
        hide();
    }
}

/// Where a window's tooltips show, from the bar's, the dropdown's or the launcher's: its screen, its top-left there,
/// and whether its tooltips go under what they name, else over it, or as they ask (None).
type Origin = Box<dyn Fn() -> Option<(String, (f32, f32), Option<bool>)>>;

fn origin(win: &Win) -> Option<Origin> {
    match win {
        Win::Bar(bar) => {
            let bar = bar.as_weak();
            Some(Box::new(move || {
                let monitor = bar.upgrade()?.get_monitor().to_string();
                let origin = super::origin(&monitor);
                Some((monitor, origin, Some(super::at_top())))
            }))
        }
        Win::Activity(_) => Some(Box::new(|| super::activity::placed().map(|(screen, at)| (screen, at, Some(super::at_top()))))),
        Win::Panel(_) => Some(Box::new(|| super::panels::placed().map(|(screen, at)| (screen, at, None)))),
        Win::Notes(_) => Some(Box::new(|| crate::notes::placed().map(|(screen, at)| (screen, at, None)))),
        Win::Launcher(_) => Some(Box::new(|| crate::launcher::placed().map(|(screen, at)| (screen, at, None)))),
        _ => None,
    }
}

pub fn start() {
    windows::publish("tips", |w| {
        let id = address(w.window());
        let origin = origin(w);
        let g = w.global::<crate::Tips>();
        g.set_detached(origin.is_some());
        if let Some(origin) = origin {
            g.on_show(move |text, x, y, width, height, below| {
                let Some((screen, (left, top), side)) = origin() else { return };
                show((id, x, y), screen, (left + x, top + y, width, height), &text, side.unwrap_or(below));
            });
            g.on_hide(move |x, y| {
                if OWNER.get() == Some((id, x, y)) {
                    hide();
                }
            });
        }
    });
}
