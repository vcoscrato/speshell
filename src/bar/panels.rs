//! The window the panels show in, laid out in one of two ways. The dropdown from the bar holds one
//! panel, hung under the button that opened it, or over it on a bottom bar; opening another swaps
//! it in place. The dashboard (dashboard.rs) has a panel under its clock, and any asked for on the
//! screen where it is open. A part declares its panel as a `Panel`, listed in `PANELS` and drawn in
//! PanelBody. A click outside or Escape closes either.

use std::cell::{Cell, RefCell};

use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use super::dashboard;
use crate::core::{behind, compositor, ipc, settings, windows};
use crate::platform::{self, LayerSpec, with_spec};
use crate::{PanelName, PanelWindow};

/// The room kept between the dropdown or the dashboard and the bar, and the screen's sides.
pub(super) const MARGIN: i32 = 8;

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
    pub screen: String,
    /// None for what the dashboard opens with.
    pub panel: PanelName,
    pub dashboard: bool,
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
    static LEFT: slint::Timer = slint::Timer::default();
}

/// The panels' window, for a part that draws into it (the clock's face).
pub fn window() -> Option<PanelWindow> {
    WINDOW.with_borrow(|w| w.as_ref().map(|w| w.clone_strong()))
}

/// What shows now, to tell whether it still does later.
pub(super) fn state() -> Option<Open> {
    OPEN.with_borrow(Clone::clone)
}

/// Whether the dashboard is on its way out of a screen.
pub(super) fn leaves(screen: &str) -> bool {
    LEAVING.with_borrow(|open| open.as_ref().is_some_and(|open| open.screen == screen))
}

/// The screen the window is on, "" while it is closed.
pub fn screen() -> String {
    state().map_or_else(String::new, |o| o.screen)
}

/// Whether the window shows, as the dropdown or the dashboard.
pub fn is_open() -> bool {
    OPEN.with_borrow(|o| o.is_some())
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
    OPEN.with_borrow(|o| o.as_ref().is_some_and(|o| o.panel == name && o.screen == resolve(screen)))
}

/// Tells the buttons which of them is open, and where.
fn mark(panel: PanelName, screen: &str) {
    let on = slint::SharedString::from(screen);
    windows::publish("panels", move |w| {
        crate::slint_set!(w.global::<crate::Panels>(), set_open => panel, set_screen => on.clone());
    });
}

/// Goes over to `next`, and then tells the panels that went and those that came.
pub(super) fn turn(window: &PanelWindow, next: Option<Open>) {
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
    super::pill::follow();
    crate::notifications::follow();
}

/// The focused screen for "".
pub(super) fn resolve(screen: &str) -> String {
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
    if dashboard::is_on(&screen) {
        return dashboard::show_page(&window, name, x.is_none());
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

/// Puts the window in its place, and has it come in where it is to on a screen it wasn't on, or
/// as the layout it wasn't.
pub(super) fn present(window: &PanelWindow, comes: Option<String>) {
    place(window);
    let Some(screen) = comes else { return };
    platform::update_spec(window.window(), |s| s.output = platform::output(screen));
    let _ = window.show();
    window.set_entered(true);
}

/// From a panel in the dashboard to what it opened with; a dropdown closes.
pub fn back() {
    match window() {
        Some(window) if dashboard::is_open() => dashboard::show_page(&window, PanelName::None, false),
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
        Some(window) if dashboard::pinned() => dashboard::let_go(&window),
        _ => close(),
    }
}

/// The mouse's Back button: as Escape, but it leaves the dashboard and the dropdowns open.
fn turn_back() {
    if dashboard::is_open() && showing() != PanelName::None {
        dismiss();
    }
}

// A button can move as the bar reflows. Ignore events from a previous panel or output.
fn align(name: PanelName, screen: &str, x: f32) {
    if showing_on(name, screen)
        && !dashboard::is_open()
        && CENTER.replace(Some(x)) != Some(x)
        && let Some(window) = window()
    {
        place(&window);
    }
}

/// What is behind the window and closes it on a click outside, but on the bar, where another button swaps the panel. It is
/// clear: the windows stay readable. A pinned dashboard leaves them the clicks too.
pub(super) fn dim() {
    let Some(Open { screen, .. }) = state() else { return };
    let shade = (!dashboard::among_windows()).then_some([0.0; 4]);
    // All of the dashboard's side: what is behind it for the notes may have come after it. A dropdown is alone.
    let top = if super::at_top() { super::keeps() } else { 0 };
    let height = platform::screen_size(Some(&screen)).1 - super::keeps();
    let width = window().filter(|_| dashboard::is_open()).map_or(0, |window| window.get_dashboard_width() as i32);
    behind::put("panels", shade, platform::output(screen), Some((MARGIN, top + MARGIN, width, height - MARGIN * 2)));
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
/// where left() puts it.
pub(super) fn place(window: &PanelWindow) {
    if dashboard::is_open() {
        return dashboard::place(window);
    }
    let room = window.global::<crate::Shadow>().get_room() as i32;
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
    if dashboard::is_open() {
        window.global::<crate::Bar>().set_widgets(super::dashboard_widgets());
    }
    place(&window);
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
pub(super) fn asked(id: &str) -> Result<PanelName, String> {
    if crate::lock::engaged() {
        return Err(crate::lock::REFUSAL.into());
    }
    available().find(|p| p.id == id).map(|p| p.name).ok_or_else(|| format!("error: no {id} panel here (see speshell panel list)"))
}

/// `msg panel`, as `speshell panel` asks it; a NAME alone toggles that panel and says
/// whether it shows.
fn command(args: &str) -> Option<String> {
    let (verb, id) = ipc::verb(args);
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
            if !showing_on(name, &screen) || dashboard::pinned() {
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

/// A click beside the panel or the dashboard.
pub fn left_alone() {
    match window() {
        Some(window) if dashboard::pinned() => dashboard::let_go(&window),
        _ => close(),
    }
}

/// Closes what is over the windows, as something else begins. A pinned dashboard isn't, and only its panel goes.
pub fn close() {
    if dashboard::pinned() { back() } else { leave() }
}

/// Closes the window, whatever it shows. The dashboard slides out as it was.
pub(super) fn leave() {
    let Some(window) = window().filter(|_| is_open()) else { return };
    super::tooltip::hide_for(window.window());
    behind::remove("panels");
    if !dashboard::is_open() {
        turn(&window, None);
        return gone(&window);
    }
    LEAVING.set(OPEN.take());
    mark(PanelName::None, "");
    super::pill::follow();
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
        if LEAVING.with_borrow(|l| l.is_some()) {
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
        dashboard::follow_workspace();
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
    // It is outside of the notes too.
    window.on_left_alone(|| {
        crate::notes::close();
        left_alone();
    });
    dashboard::start(&window);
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
    // Its screen went, and its surface with it.
    windows::on_closed("panel", leave);
}
