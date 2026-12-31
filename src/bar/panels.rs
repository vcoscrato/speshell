//! The window the panels show in, laid out in one of two ways. The dropdown from the bar holds one
//! panel, hung under the button that opened it, or over it on a bottom bar; opening another swaps
//! it in place. The dashboard (dashboard.slint) slides in from the left edge of the screen: the clock
//! with the workspaces, the tray and the bar's buttons, and under them the calendar or whichever
//! panel was asked for. A part declares its panel as a `Panel`, listed in `PANELS` and drawn in
//! PanelBody. A panel asked for on the screen where the dashboard is open shows in it. A click
//! outside or Escape closes either. Pinned to a workspace, the dashboard comes and goes with it, and the
//! windows there make room for it.

use std::cell::{Cell, RefCell};

use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::core::{behind, compositor, files, ipc, paths, settings, windows};
use crate::platform::{self, LayerSpec, with_spec};
use crate::{PanelName, PanelWindow};

/// The room kept between the dropdown or the dashboard and the bar, and the screen's sides.
const MARGIN: i32 = 8;

/// The dashboard's width at text scale 1.
const WIDTH: f32 = 440.0;

/// A panel, as the part it belongs to declares it.
pub struct Panel {
    pub name: PanelName,
    /// Its name in `speshell panel`.
    pub id: &'static str,
    /// What the launcher shows, and the words it searches besides these.
    pub title: &'static str,
    pub icon: &'static str,
    pub description: &'static str,
    pub words: &'static str,
    /// Whether it can be asked for by name.
    pub available: fn() -> bool,
    /// Told when it shows (true), again as it moves to another screen or comes back on its way out, and when it goes (false).
    pub shown: fn(bool),
}

/// Every panel, in the order lists have them.
const PANELS: &[Panel] = &[
    crate::audio::sound::SPEAKERS,
    crate::power::battery::PANEL,
    crate::network::BLUETOOTH_PANEL,
    crate::clock::PANEL,
    crate::display::PANEL,
    crate::input::PANEL,
    crate::audio::media::PANEL,
    crate::audio::sound::MICROPHONES,
    crate::network::PANEL,
    crate::notifications::PANEL,
    crate::power::PANEL,
    crate::clock::timers::PANEL,
    crate::weather::PANEL,
    super::tray::PANEL,
];

#[derive(Clone, PartialEq)]
pub(super) struct Open {
    screen: String,
    /// None for what the dashboard opens with.
    panel: PanelName,
    dashboard: bool,
}

impl Open {
    /// The dashboard has the clock beside any panel, and what plays until one is asked for.
    fn shows(&self, name: PanelName) -> bool {
        self.panel == name || self.dashboard && (name == PanelName::Clock || name == PanelName::Media && self.panel == PanelName::None)
    }
}

thread_local! {
    static WINDOW: RefCell<Option<PanelWindow>> = const { RefCell::new(None) };
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
    /// Bar-local button center. Without a visible button, use the middle of the bar.
    static CENTER: Cell<Option<f32>> = const { Cell::new(None) };
    /// The dashboard on its way out, still drawn as it was.
    static LEAVING: RefCell<Option<Open>> = const { RefCell::new(None) };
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
    static LEFT: slint::Timer = slint::Timer::default();
}

/// How long the compositor takes at most to see that the dashboard is there, or pinned.
const SETTLED: std::time::Duration = std::time::Duration::from_millis(120);

/// The panels' window, for a part that draws into it (the clock's face).
pub fn window() -> Option<PanelWindow> {
    WINDOW.with(|w| w.borrow().as_ref().map(|w| w.clone_strong()))
}

/// What shows now, to tell whether it still does later.
pub(super) fn state() -> Option<Open> {
    OPEN.with(|o| o.borrow().clone())
}

/// The screen the window is on, "" while it is closed.
pub fn screen() -> String {
    state().map_or_else(String::new, |o| o.screen)
}

/// Whether the window shows, as the dropdown or the dashboard.
pub fn is_open() -> bool {
    OPEN.with(|o| o.borrow().is_some())
}

pub fn dashboard_open() -> bool {
    OPEN.with(|o| o.borrow().as_ref().is_some_and(|o| o.dashboard))
}

/// Whether the workspace in front on a screen is the one the dashboard is pinned to.
fn pinned_on(screen: &str) -> bool {
    PIN.with_borrow(|pin| pin.is_some() && *pin == compositor::front(screen))
}

/// Whether the dashboard is open among the windows, which it leaves the screen and the keyboard to.
pub fn pinned() -> bool {
    state().is_some_and(|o| o.dashboard && pinned_on(&o.screen))
}

/// Whether a pinned dashboard has the keyboard, for a panel that a key asked for.
pub(super) fn holds() -> bool {
    pinned() && HOLDS.get()
}

/// Whether a panel's part is in view, asked for or not.
pub fn shows(name: PanelName) -> bool {
    state().is_some_and(|o| o.shows(name))
}

/// The panel asked for, None for what the dashboard opens with.
pub fn showing() -> PanelName {
    state().map_or(PanelName::None, |o| o.panel)
}

/// Whether it is the panel asked for on a screen, the focused one for "".
pub fn showing_on(name: PanelName, screen: &str) -> bool {
    OPEN.with(|o| o.borrow().as_ref().is_some_and(|o| o.panel == name && o.screen == resolve(screen)))
}

/// Whether the dashboard is open on a screen, where it takes the panels asked for.
pub fn dashboard_on(screen: &str) -> bool {
    OPEN.with(|o| o.borrow().as_ref().is_some_and(|o| o.dashboard && o.screen == resolve(screen)))
}

/// Tells the buttons which of them is open, and where.
fn mark(panel: PanelName, screen: &str) {
    let on = slint::SharedString::from(screen);
    windows::publish("panels", move |w| {
        crate::slint_set!(w.global::<crate::Panels>(), set_open => panel, set_screen => on.clone());
    });
}

/// Goes over to `next`, and then tells the panels that went and those that came.
fn turn(window: &PanelWindow, next: Option<Open>) {
    let left = LEAVING.take();
    let returned = left.is_some();
    let was = OPEN.with(|o| o.replace(next.clone())).or(left);
    let (panel, screen, dashboard) = next.as_ref().map_or_else(Default::default, |o| (o.panel, o.screen.clone(), o.dashboard));
    mark(panel, &screen);
    window.set_panel(panel);
    window.set_dashboard(dashboard);
    let shows = |open: &Option<Open>, panel: &Panel| open.as_ref().is_some_and(|o| o.shows(panel.name));
    let anew = returned || was.as_ref().is_some_and(|was| was.screen != screen);
    for went in PANELS.iter().filter(|p| shows(&was, p) && !shows(&next, p)) {
        (went.shown)(false);
    }
    for came in PANELS.iter().filter(|p| shows(&next, p) && (anew || !shows(&was, p))) {
        (came.shown)(true);
    }
    // The dashboard has what it shows.
    super::activity::follow();
    crate::notifications::follow();
}

fn resolve(screen: &str) -> String {
    if screen.is_empty() { compositor::focused_output() } else { screen.to_string() }
}

/// Opens a panel on a screen, or goes back from it when it shows there.
fn toggle(name: PanelName, screen: &str, x: Option<f32>) {
    let screen = resolve(screen);
    if showing_on(name, &screen) {
        return back();
    }
    open_at(name, &screen, x);
}

/// Opens a panel on a screen, the focused one for "": in the dashboard where that is open, else as
/// the dropdown. A click brings its button's center on the bar. After a shortcut the button reports it, once a new timer's chip is laid out too.
pub fn open_at(name: PanelName, screen: &str, x: Option<f32>) {
    let Some(window) = window() else { return };
    if crate::lock::engaged() {
        return;
    }
    crate::launcher::close();
    let screen = resolve(screen);
    if dashboard_on(&screen) {
        return show_page(&window, name, x.is_none());
    }
    crate::notes::close();
    super::tooltip::hide_for(window.window());
    let was = state();
    CENTER.set(x);
    turn(&window, Some(Open { screen: screen.clone(), panel: name, dashboard: false }));
    window.invoke_focus_panel();
    // Swapped on the same screen, the new panel shows at once; else the dropdown comes in.
    present(&window, was.is_none_or(|w| w.dashboard || w.screen != screen).then_some(screen));
}

/// Opens the dashboard on a screen, at a panel or as it is without one (None). On another screen it goes from there.
pub fn open_dashboard(panel: PanelName, screen: &str) {
    let Some(window) = window() else { return };
    if crate::lock::engaged() {
        return;
    }
    crate::launcher::close();
    if dashboard_on(screen) {
        show_page(&window, panel, true);
    } else {
        bring_dashboard(&window, panel, &resolve(screen));
        come_forward();
    }
}

fn bring_dashboard(window: &PanelWindow, panel: PanelName, screen: &str) {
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
    let returns = LEAVING.with(|l| l.borrow().as_ref().is_some_and(|l| l.screen == screen));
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
    if dashboard_open() {
        let was = window.get_pinned();
        if was && !pinned() {
            leave();
        } else if !was && pinned() {
            PUT_AWAY.set(false);
            window.set_pinned(true);
            HOLDS.set(false);
            yield_keyboard();
            follow();
        }
    } else if let Some(screen) = screen.filter(|_| !is_open() && !PUT_AWAY.get() && !crate::lock::engaged()) {
        bring_dashboard(&window, PanelName::None, &screen);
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

fn show_page(window: &PanelWindow, name: PanelName, asked: bool) {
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
            place(&window);
        }
        crate::notes::follow();
    }
}

/// Leaves the keyboard to the windows as a pinned dashboard comes. A click in it takes it.
fn yield_keyboard() {
    YIELDS.set(true);
    let settled = || {
        YIELDS.set(false);
        if let Some(window) = window().filter(|_| dashboard_open()) {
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
fn let_go(window: &PanelWindow) {
    yield_keyboard();
    place(window);
}

/// Puts the window in its place, and has it come in where it is to on a screen it wasn't on, or
/// as the layout it wasn't.
fn present(window: &PanelWindow, comes: Option<String>) {
    place(window);
    let Some(screen) = comes else { return };
    platform::update_spec(window.window(), |s| s.output = (!screen.is_empty()).then_some(screen));
    let _ = window.show();
    // On another screen it only moves.
    crate::tools::tend_recording();
    window.set_entered(true);
}

/// From a panel in the dashboard to what it opened with; a dropdown closes.
pub fn back() {
    match window() {
        Some(window) if dashboard_open() => show_page(&window, PanelName::None, false),
        _ => close(),
    }
}

/// Escape: out of a submenu and of a panel in the dashboard first. Then the notes go too.
fn dismiss() {
    let Some(open) = state().filter(|o| o.dashboard) else { return close() };
    if open.panel == PanelName::TrayMenu && super::tray_menu::back() {
        return;
    }
    if open.panel != PanelName::None {
        return back();
    }
    crate::notes::close();
    match window() {
        // Pinned it stays, and the windows have the keyboard again.
        Some(window) if pinned() => let_go(&window),
        _ => close(),
    }
}

/// The mouse's Back button: as Escape, but it leaves the dashboard and the dropdowns open.
fn turn_back() {
    if dashboard_open() && showing() != PanelName::None {
        dismiss();
    }
}

// A button can move as the bar reflows. Ignore events from a previous panel or output.
fn align(name: PanelName, screen: &str, x: f32) {
    if showing_on(name, screen)
        && !dashboard_open()
        && CENTER.replace(Some(x)) != Some(x)
        && let Some(window) = window()
    {
        place(&window);
    }
}

/// What is behind the window and closes it on a click outside, but on the bar, where another button swaps the panel. It is
/// clear: the windows stay readable. A pinned dashboard leaves them the clicks too.
fn dim() {
    let Some(Open { screen, .. }) = state() else { return };
    let shade = (!pinned() || HOLDS.get()).then_some([0.0; 4]);
    // All of the dashboard's side: what is behind it for the notes may have come after it. A dropdown is alone.
    let top = if super::at_top() { super::keeps() } else { 0 };
    let height = platform::screen_size(Some(&screen)).1 - super::keeps();
    let width = window().filter(|_| dashboard_open()).map_or(0, |window| window.get_dashboard_width() as i32);
    behind::put("panels", shade, (!screen.is_empty()).then_some(screen), Some((MARGIN, top + MARGIN, width, height - MARGIN * 2)));
}

/// The dropdown's left edge: centred on its button, kept on the screen; at the left on a
/// screen too narrow for it.
fn left(window: &PanelWindow) -> i32 {
    let width = window.get_want_width();
    let screen = screen();
    let screen_width = platform::screen_size(Some(&screen)).0 as f32;
    let (start, _, bar_width, _) = super::rect(&screen);
    // Without a bar there is no button for it to hang from.
    let center = CENTER.get().filter(|_| super::enabled()).map_or(start + bar_width / 2.0, |x| super::origin(&screen).0 + x);
    (center - width / 2.0).clamp(MARGIN as f32, (screen_width - MARGIN as f32 - width).max(MARGIN as f32)).round() as i32
}

/// Hangs the dropdown from the bar: under it, or over it on a bottom bar, its left edge
/// where left() puts it. The dashboard has the left edge of the screen, as far as other panels leave it.
fn place(window: &PanelWindow) {
    let room = window.global::<crate::Shadow>().get_room() as i32;
    if dashboard_open() {
        let most = (platform::screen_size(Some(&screen())).0 - MARGIN * 2) as f32;
        let width = usual_width(window).max(window.get_dashboard_least()).min(most).ceil();
        window.set_dashboard_width(width);
        window.set_dashboard_margin(MARGIN as f32);
        dim();
        let among_windows = pinned() && !HOLDS.get();
        let keyboard = if among_windows && !crate::notes::shown() {
            if YIELDS.get() { KeyboardInteractivity::None } else { KeyboardInteractivity::OnDemand }
        } else if behind::is_last("panels") {
            KeyboardInteractivity::Exclusive
        } else {
            KeyboardInteractivity::None
        };
        keep_room(window);
        let everywhere = pinned() && PIN.with_borrow(|pin| pin.as_deref() == Some(""));
        return platform::update_spec(window.window(), |s| {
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
    dim();
    let left = left(window);
    let (top, reach) = (super::at_top(), super::reach() + MARGIN);
    window.set_from_bottom(!top);
    window.set_room((platform::screen_size(Some(&screen())).1 - reach - MARGIN) as f32);
    platform::update_spec(window.window(), |s| {
        s.anchor = Anchor::LEFT | if top { Anchor::TOP } else { Anchor::BOTTOM };
        s.margin = if top { (reach, 0, 0, left) } else { (0, 0, reach, left) };
        s.size = (0, 0);
        s.room = (room, room, room, room);
        // Placed from the screen's edge, by the bar's place.
        s.exclusive_zone = -1;
        s.layer = Layer::Overlay;
        s.keyboard = KeyboardInteractivity::Exclusive;
        s.input = true;
    });
}

/// The bar moved, or the screens or the text's size changed: the window takes its place again.
pub fn follow() {
    let Some(window) = window().filter(|_| is_open()) else { return };
    if dashboard_open() {
        window.global::<crate::Bar>().set_widgets(super::dashboard_widgets());
    }
    place(&window);
    // It may be pinned now, or no longer.
    crate::tools::tend_recording();
}

/// Where the window is: its screen, and its top-left there, off the bar and the shadow's room.
pub fn placed() -> Option<(String, (f32, f32))> {
    let window = window()?;
    let Open { screen, dashboard, .. } = state()?;
    let room = window.global::<crate::Shadow>().get_room();
    if dashboard {
        // From the corner of the screen, off the bar.
        return Some((screen, (0.0, if super::at_top() { super::keeps() as f32 } else { 0.0 })));
    }
    let height = platform::screen_size(Some(&screen)).1;
    let reach = (super::reach() + MARGIN) as f32;
    let top = if super::at_top() {
        reach - room
    } else {
        let own = window.window().size().to_logical(window.window().scale_factor()).height;
        height as f32 - reach + room - own
    };
    Some((screen, (left(&window) as f32 - room, top)))
}

/// The panels that can be asked for now.
pub(crate) fn available() -> impl Iterator<Item = &'static Panel> {
    PANELS.iter().filter(|p| (p.available)())
}

/// The panel called `id`, for a command, or why it can't show.
fn asked(id: &str) -> Result<PanelName, String> {
    if crate::lock::engaged() {
        return Err(crate::lock::REFUSAL.into());
    }
    available().find(|p| p.id == id).map(|p| p.name).ok_or_else(|| format!("error: no {id} panel here (see speshell panel list)"))
}

/// `msg panel`, as `speshell panel` asks it; a NAME alone toggles that panel and says
/// whether it shows.
fn command(args: &str) -> Option<String> {
    let (verb, id) = args.split_once(' ').map_or((args, ""), |(v, n)| (v, n.trim()));
    let done = match verb {
        "" | "list" => return Some(available().map(|p| format!("{}\t{}", p.id, p.title)).collect::<Vec<_>>().join("\n")),
        "close" => {
            back();
            return Some(String::new());
        }
        "open" | "toggle" if id.is_empty() => return None,
        "open" => asked(id).map(|name| {
            let screen = compositor::focused_output();
            // One that shows among the windows has the keyboard now.
            if !showing_on(name, &screen) || pinned() {
                open_at(name, &screen, None);
            }
            String::new()
        }),
        "toggle" => asked(id).map(|name| {
            toggle(name, "", None);
            String::new()
        }),
        id => asked(id).map(|name| {
            toggle(name, "", None);
            if shows(name) { "open" } else { "closed" }.into()
        }),
    };
    Some(done.unwrap_or_else(|why| why))
}

pub const COMMAND: ipc::Command = ipc::Command::new("panel", "[list | open NAME | toggle NAME | close | NAME]", command).public("");

/// Opens the dashboard on the focused screen, coming from another; closes it where it is open.
fn toggle_dashboard() {
    let screen = compositor::focused_output();
    if dashboard_on(&screen) { put_away() } else { open_dashboard(PanelName::None, &screen) }
}

fn dashboard_command(args: &str) -> Option<String> {
    let (verb, page) = args.split_once(' ').map_or((args, ""), |(v, n)| (v, n.trim()));
    match (verb, page) {
        ("close", "") if dashboard_open() => put_away(),
        ("close", "") => {}
        ("open" | "pin", "") | ("" | "toggle", "") if crate::lock::engaged() => return Some(crate::lock::REFUSAL.into()),
        ("open", "") => open_dashboard(PanelName::None, &compositor::focused_output()),
        ("pin", "") => {
            let screen = compositor::focused_output();
            if !dashboard_on(&screen) {
                open_dashboard(showing(), &screen);
            }
            pin();
        }
        ("open", page) => match asked(page) {
            Ok(page) => open_dashboard(page, &compositor::focused_output()),
            Err(why) => return Some(why),
        },
        ("" | "toggle", "") => toggle_dashboard(),
        _ => return None,
    }
    Some(String::new())
}

pub const DASHBOARD: ipc::Command = ipc::Command::new("dashboard", "[open [PANEL] | toggle | close | pin]", dashboard_command).public("toggle");

/// A click beside the panel or the dashboard.
pub fn left_alone() {
    match window() {
        Some(window) if pinned() => {
            HOLDS.set(false);
            let_go(&window);
        }
        _ => close(),
    }
}

fn pin_path() -> std::path::PathBuf {
    paths::data_dir().join("dashboard.json")
}

fn saved_pin() -> Option<String> {
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(pin_path()).ok()?).ok()?;
    saved["workspace"].as_str().map(str::to_string)
}

/// Pins the dashboard to the workspace it is on, away from any other, or lets it go over the windows again.
fn pin() {
    let Some(front) = compositor::front(&screen()) else { return };
    crate::launcher::close();
    PIN.set((!pinned()).then_some(front));
    PUT_AWAY.set(false);
    HOLDS.set(false);
    let path = pin_path();
    if let Err(e) = files::write_atomic(&path, serde_json::json!({ "workspace": PIN.with_borrow(Clone::clone) }).to_string()) {
        eprintln!("speshell: {}: {e}", path.display());
    }
    if let Some(window) = window() {
        window.set_pinned(pinned());
    }
    yield_keyboard();
    follow();
    if !pinned() {
        come_forward();
    }
}

/// Closes the dashboard as its key does. Pinned, it is back the next time its workspace comes to the front.
fn put_away() {
    if let Some(window) = window().filter(|_| pinned()) {
        PUT_AWAY.set(true);
        keep_room(&window);
    }
    leave();
}

/// Closes what is over the windows, as something else begins. A pinned dashboard isn't, and only its panel goes.
pub fn close() {
    if pinned() { back() } else { leave() }
}

/// Closes the window, whatever it shows. The dashboard slides out as it was.
fn leave() {
    let Some(window) = window().filter(|_| is_open()) else { return };
    super::tooltip::hide_for(window.window());
    behind::remove("panels");
    if !dashboard_open() {
        turn(&window, None);
        return gone(&window);
    }
    LEAVING.set(OPEN.take());
    mark(PanelName::None, "");
    super::activity::follow();
    crate::notes::follow();
    // The windows have the screen and the keyboard back at once. Should it come back, a change of layer puts it over the new dim.
    platform::update_spec(window.window(), |s| {
        s.layer = Layer::Top;
        s.exclusive_zone = 0;
        s.keyboard = KeyboardInteractivity::None;
        s.input = false;
    });
    window.set_entered(false);
    let left = std::time::Duration::from_millis(window.get_leaves_in().max(0) as u64);
    let done = move || {
        // It may have come back since.
        if LEAVING.with(|l| l.borrow().is_some()) {
            turn(&window, None);
            gone(&window);
        }
    };
    LEFT.with(|timer| timer.start(slint::TimerMode::SingleShot, left, done));
}

fn gone(window: &PanelWindow) {
    let _ = window.hide();
    // A hidden window has no frame to let go of the panel in. One of its buttons may be what
    // closes it, so not yet.
    let window = window.clone_strong();
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        platform::instantiate(window.window());
        // It may have been on another screen than where it is pinned.
        follow_workspace();
    });
}

pub fn start() {
    let window =
        with_spec(LayerSpec { namespace: "speshell-panel".into(), layer: Layer::Overlay, anchor: Anchor::TOP | Anchor::LEFT, ..Default::default() }, || {
            PanelWindow::new().expect("panel window")
        });
    window.on_dismiss(dismiss);
    window.on_resized({
        let window = window.as_weak();
        move || {
            if let Some(w) = window.upgrade().filter(|_| is_open()) {
                place(&w);
            }
        }
    });
    window.on_pin(pin);
    // It is outside of the notes too.
    window.on_left_alone(|| {
        crate::notes::close();
        left_alone();
    });
    PIN.set(saved_pin());
    // Its strip's, closer than the bar's to have them in one row.
    window.global::<crate::Bar>().set_state(crate::BarState { spacing: 2.0, ..window.global::<crate::Bar>().get_state() });
    platform::keep_focus(window.window(), {
        let window = window.as_weak();
        move || {
            if let Some(window) = window.upgrade() {
                window.invoke_focus_panel();
            }
        }
    });
    windows::add("panel", windows::Win::Panel(window.clone_strong()));
    WINDOW.set(Some(window));
    windows::publish("panels.actions", |w| {
        crate::slint_set!(w.global::<crate::Panels>(),
            on_toggle => |n, s, x| toggle(n, &s, Some(x)), on_align => |n, s, x| align(n, &s, x), on_back => back, on_close => close,
        );
    });
    settings::on_change(|_| follow());
    platform::on_dim_clicked(left_alone);
    platform::on_back(turn_back);
    compositor::on_front_changed(follow_workspace);
    platform::on_outputs_changed(follow_workspace);
    // With a config that was put right only now, the screens have been there for long.
    slint::Timer::single_shot(std::time::Duration::ZERO, follow_workspace);
    platform::on_clicked(|clicked| {
        let beside_notes = crate::notes::placed().is_some_and(|(on, _)| on == screen());
        if beside_notes && self::window().is_some_and(|w| std::ptr::eq(w.window(), clicked)) {
            come_forward();
        }
    });
    // Its screen went, and its surface with it.
    platform::on_closed(|closed| {
        if self::window().is_some_and(|w| std::ptr::eq(w.window(), closed)) {
            leave();
        }
    });
}
