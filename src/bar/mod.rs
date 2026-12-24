//! The bar on each screen, made as screens come and dropped as they go, and the panels it
//! opens. [Bar] places it: along the top or the bottom of the screen, `margin` off that edge
//! (0 docks it there), its share of the screen's width and centred, growing to fit what it
//! holds, and keeping `gap` more from the windows.
pub mod panels;
pub mod tooltip;
pub mod tray;
mod tray_menu;

use std::cell::RefCell;

use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, Layer};

use crate::core::{
    settings::{self, BarOutline, BarPosition},
    windows,
};
use crate::platform::{self, LayerSpec, with_spec};
use crate::{BarState, BarWindow};

/// Where the bar sits, as [Bar] has it.
#[derive(Clone, Copy, PartialEq)]
struct Place {
    top: bool,
    height: i32,
    /// Percent of the screen's width.
    width: i32,
    margin: i32,
    gap: i32,
    full_outline: bool,
}

fn place() -> Place {
    let bar = &settings::get().bar;
    Place {
        top: bar.position == BarPosition::Top,
        height: bar.height as i32,
        width: bar.width as i32,
        margin: bar.margin as i32,
        gap: bar.gap as i32,
        full_outline: bar.outline == BarOutline::Full,
    }
}

/// Whether the bar runs along the top of the screen, else along the bottom.
pub fn at_top() -> bool {
    place().top
}

/// How far the bar reaches from its edge of the screen.
pub fn reach() -> i32 {
    let p = place();
    p.margin + p.height
}

thread_local! {
    static BARS: RefCell<Vec<(String, BarWindow)>> = const { RefCell::new(Vec::new()) };
}

/// How far the bar's shadow goes from it.
const SHADOW: i32 = 24;

/// The rim for the shadow: none along the edges of the screen the bar is docked to.
fn room(p: &Place, width: u32) -> (i32, i32, i32, i32) {
    let edge = if p.margin == 0 { 0 } else { SHADOW };
    let side = if width == 0 { 0 } else { SHADOW };
    if p.top { (edge, side, SHADOW, side) } else { (SHADOW, side, edge, side) }
}

/// Lays a bar's surface on its edge, `width` wide (0 for the screen's): anchored to that edge
/// alone, which centres it, or to both sides too while it spans the screen; `margin` off the
/// edge, and keeping its height and the gap from the windows, to which the compositor adds the
/// margin.
fn lay(s: &mut LayerSpec, p: &Place, width: u32) {
    let edge = if p.top { Anchor::TOP } else { Anchor::BOTTOM };
    s.anchor = if width == 0 { edge | Anchor::LEFT | Anchor::RIGHT } else { edge };
    s.size = (width, p.height as u32);
    s.exclusive_zone = p.height + p.gap;
    s.margin = if p.top { (p.margin, 0, 0, 0) } else { (0, 0, p.margin, 0) };
    s.room = room(p, width);
}

/// The width a bar asks of its surface, 0 for its screen's.
fn asked(bar: &BarWindow) -> u32 {
    let want = bar.get_want_width();
    if want >= bar.get_state().screen_width { 0 } else { want.round() as u32 }
}

fn arrange(bar: &BarWindow, p: &Place) {
    let screen = platform::screen_size(Some(&bar.get_monitor()));
    bar.set_state(BarState {
        height: p.height as f32,
        top: room(p, 0).0 as f32,
        screen_width: screen.0 as f32,
        width_share: p.width as f32 / 100.0,
        at_top: p.top,
        docked: p.margin == 0,
        full_outline: p.full_outline,
    });
    fit(bar, p);
}

fn fit(bar: &BarWindow, p: &Place) {
    let width = asked(bar);
    bar.set_side(room(p, width).1 as f32);
    platform::update_spec(bar.window(), |s| lay(s, p, width));
}

/// A bar's window's top-left on its screen, which the shadow's rim is in.
fn origin(monitor: &str) -> (f32, f32) {
    let p = place();
    let (left, top, width, _) = rect(monitor);
    let width = if width >= platform::screen_size(Some(monitor)).0 as f32 { 0 } else { width as u32 };
    let room = room(&p, width);
    (left - room.3 as f32, top - room.0 as f32)
}

/// A bar's rectangle on its screen: left, top, width and height.
pub fn rect(monitor: &str) -> (f32, f32, f32, f32) {
    let p = place();
    let (screen_width, screen_height) = platform::screen_size(Some(monitor));
    let width = BARS.with(|bars| bars.borrow().iter().find(|(m, _)| m == monitor).map_or(0, |(_, bar)| asked(bar)) as i32);
    let (left, width) = if width == 0 { (0, screen_width) } else { ((screen_width - width) / 2, width) };
    let top = if p.top { p.margin } else { screen_height - p.margin - p.height };
    (left as f32, top as f32, width as f32, p.height as f32)
}

fn make_bar(monitor: &str) -> BarWindow {
    let p = place();
    // The exclusive zone keeps tiled windows clear. Let app-owned popups such as Steam's
    // draw over the bar when they position themselves at the physical screen edge.
    let mut spec = LayerSpec { namespace: "speshell-bar".into(), layer: Layer::Bottom, output: Some(monitor.into()), ..Default::default() };
    lay(&mut spec, &p, 0);
    let bar = with_spec(spec, || BarWindow::new().expect("bar"));
    bar.set_monitor(monitor.into());
    bar.on_resized({
        let bar = bar.as_weak();
        move || {
            if let Some(bar) = bar.upgrade() {
                fit(&bar, &place());
                panels::dim();
            }
        }
    });
    windows::add(format!("bar:{monitor}"), windows::Win::Bar(bar.clone_strong()));
    // With every part's state, so it knows what it holds.
    arrange(&bar, &p);
    let _ = bar.show();
    bar
}

/// One bar per output: new outputs get one, gone ones lose theirs, and the others take their
/// screen's new width.
fn follow_outputs() {
    let names: Vec<String> = platform::outputs();
    let p = place();
    BARS.with(|bars| {
        bars.borrow_mut().retain(|(monitor, bar)| {
            let keep = names.contains(monitor);
            if !keep {
                tooltip::hide_for(bar.window());
                let _ = bar.hide();
                windows::remove(bar.window());
                platform::release(bar.window());
            } else {
                arrange(bar, &p);
                if !bar.window().is_visible() {
                    // Its surface was closed with a screen that came back by the same name.
                    let _ = bar.show();
                }
            }
            keep
        });
        for name in names {
            if !bars.borrow().iter().any(|(monitor, _)| *monitor == name) {
                let bar = make_bar(&name);
                bars.borrow_mut().push((name, bar));
            }
        }
    });
}

/// [Bar] changed: each bar takes its new place, and what hangs from it follows.
fn rearrange() {
    let p = place();
    tooltip::hide();
    BARS.with(|bars| {
        for (_, bar) in bars.borrow().iter() {
            arrange(bar, &p);
        }
    });
    panels::follow_bar();
}

pub fn start() {
    panels::start();
    tooltip::start();
    tray::start();
    platform::on_outputs_changed(follow_outputs);
    follow_outputs();
    let shown = std::cell::Cell::new(place());
    settings::on_change(move |_| {
        if shown.replace(place()) != place() {
            rearrange();
        }
    });
}
