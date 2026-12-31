//! The bar on each screen, made as screens come and dropped as they go, and the panels it
//! opens. [Bar] places it: along the top or the bottom of the screen, `margin` off that edge
//! (0 docks it there), its share of the screen's width and centred, growing to fit what it
//! holds, and keeping `gap` more from the windows. `left`, `center` and `right` have its
//! widgets (widgets.slint), a clock in the center staying in the middle of the screen. With
//! `enabled` off there is none, and the panels open on their own.
pub mod activity;
pub mod floating;
pub mod panels;
pub mod tooltip;
pub mod tray;
mod tray_menu;

use std::cell::RefCell;

use slint::{ComponentHandle, ModelRc, SharedString};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, Layer};

use crate::core::{
    behind,
    settings::{self, BarOutline, BarPosition, BarWidget},
    windows,
};
use crate::platform::{self, LayerSpec, with_spec};
use crate::{BarState, BarWidgets, BarWindow};

/// Where the bar sits, as [Bar] has it. Without the bar it takes no room, and what would sit by
/// it has the whole screen.
#[derive(Clone, Copy, PartialEq)]
struct Place {
    top: bool,
    height: i32,
    /// Percent of the screen's width.
    width: i32,
    margin: i32,
    gap: i32,
    spacing: i32,
    full_outline: bool,
}

fn place() -> Place {
    let bar = &settings::get().bar;
    let room = |px: i64| if bar.enabled { px as i32 } else { 0 };
    Place {
        top: bar.position == BarPosition::Top,
        height: room(bar.height),
        width: if bar.enabled { bar.width as i32 } else { 100 },
        margin: room(bar.margin),
        gap: room(bar.gap),
        spacing: bar.spacing as i32,
        full_outline: bar.outline == BarOutline::Full,
    }
}

fn has(groups: &[Vec<BarWidget>], widget: BarWidget) -> bool {
    groups.iter().flatten().any(|w| *w == widget)
}

type Names = ModelRc<SharedString>;

fn names(groups: &[Vec<BarWidget>]) -> ModelRc<Names> {
    let groups: Vec<Names> = groups.iter().map(|group| ModelRc::from(&*group.iter().map(|w| w.name().into()).collect::<Vec<_>>())).collect();
    ModelRc::from(&*groups)
}

/// Which of those that are asked for one at a time [Bar] has, in any part.
fn anywhere() -> BarWidgets {
    let widgets = &settings::get().bar.widgets;
    let placed = |widget| [&widgets.left, &widgets.center, &widgets.right].iter().any(|groups| has(groups, widget));
    BarWidgets {
        clock: placed(BarWidget::Clock),
        weather: placed(BarWidget::Weather),
        activity: placed(BarWidget::Activity),
        workspaces: placed(BarWidget::Workspaces),
        tray: placed(BarWidget::Tray),
        ..Default::default()
    }
}

/// The widgets as [Bar] places them, those of the center split around a clock there.
fn widgets() -> BarWidgets {
    let widgets = &settings::get().bar.widgets;
    let mut before = Vec::new();
    let mut after = widgets.center.clone();
    let clock = after.iter().enumerate().find_map(|(g, group)| Some((g, group.iter().position(|w| *w == BarWidget::Clock)?)));
    if let Some((group, at)) = clock {
        before = after.drain(..group).collect();
        let rest = after[0].split_off(at + 1);
        after[0].pop();
        before.push(std::mem::replace(&mut after[0], rest));
    }
    BarWidgets {
        clock_centered: clock.is_some(),
        activity_first: has(&widgets.left, BarWidget::Activity) || has(&before, BarWidget::Activity),
        left: names(&widgets.left),
        before: names(&before),
        after: names(&after),
        right: names(&widgets.right),
        ..anywhere()
    }
}

/// The widgets of [Bar] for the dashboard: the buttons in its strip. Of the others, the launcher has no place in it and
/// the rest is on its cards.
fn dashboard_widgets() -> BarWidgets {
    use BarWidget::{Activity, Clock, Launcher, Media, Tray, Weather, Workspaces};
    let widgets = &settings::get().bar.widgets;
    let button = |w: &BarWidget| !matches!(w, Launcher | Workspaces | Clock | Weather | Media | Activity | Tray);
    let groups = [&widgets.left, &widgets.center, &widgets.right].into_iter().flatten();
    let buttons = groups.map(|group| group.iter().copied().filter(button).collect::<Vec<_>>()).filter(|group| !group.is_empty());
    BarWidgets { right: names(&buttons.collect::<Vec<_>>()), ..anywhere() }
}

/// Whether there is a bar.
pub fn enabled() -> bool {
    settings::get().bar.enabled
}

/// Whether the bar runs along the top of the screen, else along the bottom.
pub fn at_top() -> bool {
    place().top
}

/// Its share of the screen's width, in percent.
pub fn width() -> i32 {
    place().width
}

/// Where it is on a screen, for clicks to reach it through what is behind the others.
pub fn hole(screen: &str) -> Option<platform::Rect> {
    let (x, y, width, height) = rect(screen);
    enabled().then_some((x as i32, y as i32, width as i32, height as i32))
}

/// How much of the screen it keeps from the windows.
pub fn keeps() -> i32 {
    reach() + place().gap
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
        spacing: p.spacing as f32,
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
pub fn origin(monitor: &str) -> (f32, f32) {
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
                behind::show();
            }
        }
    });
    windows::add(format!("bar:{monitor}"), windows::Win::Bar(bar.clone_strong()));
    // With every part's state, so it knows what it holds.
    bar.set_widgets(widgets());
    arrange(&bar, &p);
    let _ = bar.show();
    bar
}

/// One bar per output, or none without the bar: new outputs get one, gone ones lose theirs, and
/// the others take their screen's new width.
fn follow_outputs() {
    let names = if enabled() { platform::outputs() } else { Vec::new() };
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
    panels::follow();
    activity::follow();
}

/// [Bar] changed: the bars come or go, each takes its new place and widgets, and what hangs from
/// it follows.
fn rearrange() {
    tooltip::hide();
    BARS.with(|bars| {
        for (_, bar) in bars.borrow().iter() {
            bar.set_widgets(widgets());
        }
    });
    follow_outputs();
}

pub fn start() {
    panels::start();
    tooltip::start();
    tray::start();
    platform::on_outputs_changed(follow_outputs);
    follow_outputs();
    let shown = RefCell::new(settings::get().bar.clone());
    settings::on_change(move |_| {
        let bar = settings::get().bar.clone();
        if shown.replace(bar.clone()) != bar {
            rearrange();
        }
    });
}
