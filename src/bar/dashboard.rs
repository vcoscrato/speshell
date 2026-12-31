//! The dashboard: the clock with the workspaces, the tray and the bar's buttons, and under them the calendar or
//! whichever panel was asked for. It slides in from the left edge of the screen, in the panels' window (panels.rs).
//! Pinned to a workspace, it comes and goes with that, and the windows there make room for it.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    time::Duration,
};

use serde_json::json;
use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use super::panels::{self, MARGIN, Open, leave, present, resolve, screen, showing, state, turn, window};
use crate::core::{behind, compositor, files, ipc, paths};
use crate::platform;
use crate::{PanelName, PanelWindow};

/// The dashboard's width at text scale 1.
const WIDTH: f32 = 440.0;

/// How long the compositor takes at most to see that the dashboard is there, or pinned.
const SETTLED: Duration = Duration::from_millis(120);

thread_local! {
    /// The workspace that has the dashboard beside its windows, "" for all where the compositor doesn't tell them apart.
    static PIN: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The pinned dashboard was asked to go, until its workspace is left.
    static PUT_AWAY: Cell<bool> = const { Cell::new(false) };
    /// How wide it was there last. On another screen it can be wider.
    static PINNED_WIDTH: Cell<Option<f32>> = const { Cell::new(None) };
    /// A panel asked for by a key has the keyboard in a pinned dashboard too, until a click on a window.
    static HOLDS: Cell<bool> = const { Cell::new(false) };
    /// A pinned dashboard takes no keyboard at first: compositors give theirs to a surface as it comes.
    static YIELDS: Cell<bool> = const { Cell::new(false) };
    static SETTLING: slint::Timer = slint::Timer::default();
}

/// Whether the workspace in front on a screen is the one the dashboard is pinned to.
fn pinned_on(screen: &str) -> bool {
    PIN.with_borrow(|pin| pin.is_some() && *pin == compositor::front(screen))
}

/// Whether the dashboard is open among the windows, which it leaves the screen and the keyboard to.
pub(super) fn pinned() -> bool {
    state().is_some_and(|o| o.dashboard && pinned_on(&o.screen))
}

/// Whether a pinned dashboard has the keyboard, for a panel that a key asked for.
pub(super) fn holds() -> bool {
    pinned() && HOLDS.get()
}

/// Whether a pinned dashboard leaves the keyboard and the clicks to the windows.
pub(super) fn among_windows() -> bool {
    pinned() && !HOLDS.get()
}

pub fn is_open() -> bool {
    state().is_some_and(|o| o.dashboard)
}

/// Whether the dashboard is open on a screen, where it takes the panels asked for.
pub fn is_on(screen: &str) -> bool {
    state().is_some_and(|o| o.dashboard && o.screen == resolve(screen))
}

/// Opens the dashboard on a screen, at a panel or as it is without one (None). On another screen it goes from there.
pub fn open(panel: PanelName, screen: &str) {
    let Some(window) = window() else { return };
    if crate::lock::engaged() {
        return;
    }
    crate::launcher::close();
    if is_on(screen) {
        show_page(&window, panel, true);
    } else {
        bring(&window, panel, &resolve(screen));
        come_forward();
    }
}

fn bring(window: &PanelWindow, panel: PanelName, screen: &str) {
    if pinned_on(screen) {
        PUT_AWAY.set(false);
    }
    super::tooltip::hide_for(window.window());
    let bar = window.global::<crate::Bar>();
    bar.set_monitor(screen.into());
    bar.set_widgets(super::dashboard_widgets());
    window.invoke_focus_panel();
    // Its view on another screen, or on its way out, isn't the one that comes. Back on its way out it goes on from there,
    // else it begins outside.
    let returns = panels::leaves(screen);
    window.set_panel(PanelName::None);
    window.set_dashboard(false);
    platform::instantiate(window.window());
    if !returns {
        let _ = window.get_reveal();
    }
    let panel = page_for(panel);
    HOLDS.set(panel != PanelName::None);
    turn(window, Some(Open { screen: screen.into(), panel, dashboard: true }));
    window.set_pinned(pinned());
    // It says how wide it has to be before it takes its place.
    platform::instantiate(window.window());
    yield_keyboard();
    present(window, Some(screen.into()));
    crate::notes::follow();
}

/// Other workspaces or screens came to the front, or the lock went: the pinned dashboard goes with its own, or comes with it.
pub fn follow_workspace() {
    let Some(window) = window() else { return };
    let focused = compositor::focused_output();
    let screen = platform::outputs().into_iter().filter(|screen| pinned_on(screen)).min_by_key(|screen| *screen != focused);
    if screen.is_none() {
        PUT_AWAY.set(false);
    }
    keep_room(&window);
    if is_open() {
        let was = window.get_pinned();
        if was && !pinned() {
            leave();
        } else if !was && pinned() {
            PUT_AWAY.set(false);
            window.set_pinned(true);
            HOLDS.set(false);
            yield_keyboard();
            panels::follow();
        }
    } else if let Some(screen) = screen.filter(|_| !panels::is_open() && !PUT_AWAY.get() && !crate::lock::engaged()) {
        bring(&window, PanelName::None, &screen);
    }
}

/// Has the windows of the workspace it is pinned to leave it its place, in front or not, so that none moves as it comes.
fn keep_room(window: &PanelWindow) {
    let workspace = PIN.with_borrow(Clone::clone).filter(|workspace| !workspace.is_empty() && !PUT_AWAY.get());
    if pinned() {
        PINNED_WIDTH.set(Some(window.get_dashboard_width()));
    }
    let width = PINNED_WIDTH.get().unwrap_or_else(|| usual_width(window)) as i32;
    compositor::keep_room(workspace.map(|workspace| (workspace, width + MARGIN * 2)));
}

fn usual_width(window: &PanelWindow) -> f32 {
    WIDTH * window.global::<crate::Theme>().get_text_scale().max(1.0)
}

/// The clock is there without a panel.
fn page_for(name: PanelName) -> PanelName {
    if name == PanelName::Clock { PanelName::None } else { name }
}

/// Swaps the panel under the clock, which has the keyboard if a key `asked` for it.
pub(super) fn show_page(window: &PanelWindow, name: PanelName, asked: bool) {
    let panel = page_for(name);
    if let Some(open) = state().filter(|o| o.panel != panel) {
        super::tooltip::hide_for(window.window());
        turn(window, Some(Open { panel, ..open }));
    }
    // The next panel, from a button that a key pressed, has the keyboard as the last one did.
    hold(window, panel != PanelName::None && (asked || HOLDS.get()));
    if asked || panel != PanelName::None {
        come_forward();
    }
}

/// Clicked or asked for again, the dashboard has the keyboard, and the notes no longer.
fn come_forward() {
    // Notes on another screen go: a click outside closes both, on the one screen.
    if crate::notes::placed().is_some_and(|(on, _)| on != screen()) {
        crate::notes::close();
    }
    // Its buttons stay as they are: new ones would lose the click that is on one.
    if behind::raise("panels") {
        if let Some(window) = window() {
            panels::place(&window);
        }
        crate::notes::follow();
    }
}

/// Leaves the keyboard to the windows as a pinned dashboard comes. A click in it takes it.
fn yield_keyboard() {
    YIELDS.set(true);
    let settled = || {
        YIELDS.set(false);
        if let Some(window) = window().filter(|_| is_open()) {
            place(&window);
        }
    };
    SETTLING.with(|timer| timer.start(slint::TimerMode::SingleShot, SETTLED, settled));
}

/// Has a pinned dashboard take the keyboard from the windows, or give it back.
fn hold(window: &PanelWindow, holds: bool) {
    if HOLDS.replace(holds) != holds && pinned() {
        if holds { place(window) } else { let_go(window) }
    }
}

/// The windows have the keyboard again beside a pinned dashboard.
pub(super) fn let_go(window: &PanelWindow) {
    HOLDS.set(false);
    yield_keyboard();
    place(window);
}

/// Opens the dashboard on the focused screen, coming from another; closes it where it is open.
fn toggle() {
    let screen = compositor::focused_output();
    if is_on(&screen) { put_away() } else { open(PanelName::None, &screen) }
}

fn command(args: &str) -> Option<String> {
    let (verb, page) = ipc::verb(args);
    match (verb, page) {
        ("close", "") if is_open() => put_away(),
        ("close", "") => {}
        ("open" | "pin" | "" | "toggle", "") if crate::lock::engaged() => return Some(crate::lock::REFUSAL.into()),
        ("open", "") => open(PanelName::None, &compositor::focused_output()),
        ("pin", "") => {
            let screen = compositor::focused_output();
            if !is_on(&screen) {
                open(showing(), &screen);
            }
            pin();
        }
        ("open", page) => match panels::asked(page) {
            Ok(page) => open(page, &compositor::focused_output()),
            Err(why) => return Some(why),
        },
        ("" | "toggle", "") => toggle(),
        _ => return None,
    }
    Some(String::new())
}

pub const COMMAND: ipc::Command = ipc::Command::new("dashboard", "[open [PANEL] | toggle | close | pin]", command).public("toggle");

fn pin_path() -> PathBuf {
    paths::data_dir().join("dashboard.json")
}

fn saved_pin() -> Option<String> {
    let saved: serde_json::Value = files::read_json(&pin_path())?;
    saved["workspace"].as_str().map(str::to_string)
}

/// Pins the dashboard to the workspace it is on, away from any other, or lets it go over the windows again.
fn pin() {
    let Some(front) = compositor::front(&screen()) else { return };
    crate::launcher::close();
    PIN.set((!pinned()).then_some(front));
    PUT_AWAY.set(false);
    HOLDS.set(false);
    files::save_json(&pin_path(), &json!({ "workspace": PIN.with_borrow(Clone::clone) }));
    if let Some(window) = window() {
        window.set_pinned(pinned());
    }
    yield_keyboard();
    panels::follow();
    if !pinned() {
        come_forward();
    }
}

/// Takes the left edge of the screen, as far as other panels leave it.
pub(super) fn place(window: &PanelWindow) {
    let room = window.global::<crate::Shadow>().get_room() as i32;
    let most = (platform::screen_size(Some(&screen())).0 - MARGIN * 2) as f32;
    let width = usual_width(window).max(window.get_dashboard_least()).min(most).ceil();
    window.set_dashboard_width(width);
    window.set_dashboard_margin(MARGIN as f32);
    panels::dim();
    let among_windows = among_windows();
    let keyboard = if among_windows && !crate::notes::shown() {
        if YIELDS.get() { KeyboardInteractivity::None } else { KeyboardInteractivity::OnDemand }
    } else if behind::is_last("panels") {
        KeyboardInteractivity::Exclusive
    } else {
        KeyboardInteractivity::None
    };
    keep_room(window);
    let everywhere = pinned() && PIN.with_borrow(|pin| pin.as_deref() == Some(""));
    platform::update_spec(window.window(), |s| {
        s.anchor = Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT;
        s.margin = (MARGIN, 0, MARGIN, MARGIN);
        s.size = (width as u32, 0);
        s.room = (MARGIN, room, MARGIN, MARGIN);
        // Any compositor keeps the windows of every workspace from the zone, which has the same room on both sides.
        s.exclusive_zone = if everywhere { width as i32 + MARGIN } else { 0 };
        s.layer = if among_windows { Layer::Top } else { Layer::Overlay };
        s.keyboard = keyboard;
        s.input = true;
    });
}

/// Closes the dashboard as its key does. Pinned, it is back the next time its workspace comes to the front.
fn put_away() {
    if let Some(window) = window().filter(|_| pinned()) {
        PUT_AWAY.set(true);
        keep_room(&window);
    }
    leave();
}

pub(super) fn start(window: &PanelWindow) {
    window.on_pin(pin);
    PIN.set(saved_pin());
    // Its strip's, closer than the bar's to have them in one row.
    window.global::<crate::Bar>().set_state(crate::BarState { spacing: 2.0, ..window.global::<crate::Bar>().get_state() });
    compositor::on_front_changed(follow_workspace);
    platform::on_outputs_changed(follow_workspace);
    // With a config that was put right only now, the screens have been there for long.
    slint::Timer::single_shot(Duration::ZERO, follow_workspace);
    platform::on_clicked(|clicked| {
        let beside_notes = crate::notes::placed().is_some_and(|(on, _)| on == screen());
        if beside_notes && panels::window().is_some_and(|w| std::ptr::eq(w.window(), clicked)) {
            come_forward();
        }
    });
}
