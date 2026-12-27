//! The window the panels show in, laid out in one of two ways. The dropdown from the bar holds one
//! panel, hung under the button that opened it, or over it on a bottom bar; opening another swaps
//! it in place. The dashboard (dashboard.slint) is a set of cards in the middle of the screen: the
//! panels of its Overview, the bar's widgets, and any other panel as a page. A part registers its
//! panel by name (and lists it in PanelBody). A panel asked for on the screen where
//! the dashboard is open shows in it. A click outside or Escape closes either.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::core::{compositor, ipc, settings, windows};
use crate::platform::{self, LayerSpec, with_spec};
use crate::{DashboardLayout, PanelWindow};

/// The room kept between the dropdown and the bar, and the screen's sides.
const MARGIN: i32 = 8;

/// The dashboard's cards: the clock's width, the other's at text scale 1, the space between them
/// and at least beside and around them, the strip's height with one row and what each more adds,
/// and the most height of the cards under it at text scale 1.
const CLOCK_WIDTH: f32 = 440.0;
const CONTROL_WIDTH: f32 = 440.0;
const GAP: f32 = 14.0;
const SIDES: f32 = 48.0;
const NARROW_SIDES: f32 = 32.0;
const AROUND: i32 = 32;
const STRIP: f32 = 48.0;
const STRIP_ROW: f32 = 34.0;
/// The most rows the strip has.
const ROWS: usize = 3;
const COLUMN: f32 = 720.0;

/// The panels in the dashboard's Overview. The notifications have a page too. The clock is there where it is wide, else a page.
const OVERVIEW: [&str; 3] = ["clock", "notifications", "media"];

pub const LOCKED: &str = "error: the session is locked";

/// Told when its panel shows (true), again as it moves to another screen, and when it goes (false).
type Shown = Rc<dyn Fn(bool)>;

#[derive(Clone, PartialEq)]
struct Open {
    screen: String,
    /// The dropdown's panel or the dashboard's page, "" on its Overview.
    panel: String,
    dashboard: bool,
    /// Whether the dashboard has the clock in a card of its own.
    wide: bool,
}

impl Open {
    fn shows(&self, name: &str) -> bool {
        self.panel == name || (self.dashboard && OVERVIEW.contains(&name) && (name != "clock" || self.wide))
    }
}

/// What the dashboard was last laid out for: the screen's size, the text's scale, the room around it and the bar's widgets.
type Fitted = (i32, i32, f32, i32, settings::BarWidgets);

thread_local! {
    static WINDOW: RefCell<Option<PanelWindow>> = const { RefCell::new(None) };
    static PANELS: RefCell<Vec<(&'static str, Shown)>> = const { RefCell::new(Vec::new()) };
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
    /// Bar-local button center. Without a visible button, use the middle of the bar.
    static CENTER: Cell<Option<f32>> = const { Cell::new(None) };
    static FITTED: Cell<Option<Fitted>> = const { Cell::new(None) };
}

/// The panels' window, for a part that draws into it (the clock's face).
pub fn window() -> Option<PanelWindow> {
    WINDOW.with(|w| w.borrow().as_ref().map(|w| w.clone_strong()))
}

/// Registers a panel by the name PanelWindow shows it by; `shown` is told when it shows
/// and when it goes.
pub fn register(name: &'static str, shown: impl Fn(bool) + 'static) {
    PANELS.with(|p| p.borrow_mut().push((name, Rc::new(shown))));
}

fn hook(name: &str) -> Option<Shown> {
    PANELS.with(|p| p.borrow().iter().find(|(n, _)| *n == name).map(|(_, h)| h.clone()))
}

fn state() -> Option<Open> {
    OPEN.with(|o| o.borrow().clone())
}

/// The screen the window is on, "" while it is closed.
fn screen() -> String {
    state().map_or_else(String::new, |o| o.screen)
}

/// Whether the window shows, as the dropdown or the dashboard.
pub fn is_open() -> bool {
    OPEN.with(|o| o.borrow().is_some())
}

pub fn dashboard_open() -> bool {
    OPEN.with(|o| o.borrow().as_ref().is_some_and(|o| o.dashboard))
}

/// The dropdown's panel or the dashboard's page, "" for none.
pub fn showing() -> String {
    state().map_or_else(String::new, |o| o.panel)
}

/// Whether a panel is there to see, in the dashboard's Overview too. Behind a page it counts as well.
pub fn visible(name: &str) -> bool {
    OPEN.with(|o| o.borrow().as_ref().is_some_and(|o| o.shows(name)))
}

/// Whether a panel can be seen now, which one behind a page can't.
pub fn in_sight(name: &str) -> bool {
    OPEN.with(|o| o.borrow().as_ref().is_some_and(|o| o.panel == name || (o.panel.is_empty() && o.shows(name))))
}

/// Whether it is the dropdown's panel or the dashboard's page on a screen, the focused one for "".
pub fn showing_on(name: &str, screen: &str) -> bool {
    OPEN.with(|o| o.borrow().as_ref().is_some_and(|o| o.panel == name && o.screen == resolve(screen)))
}

/// Whether the dashboard is open on a screen, where it takes the panels asked for.
pub fn dashboard_on(screen: &str) -> bool {
    OPEN.with(|o| o.borrow().as_ref().is_some_and(|o| o.dashboard && o.screen == resolve(screen)))
}

/// Goes over to `next`, and then tells the panels that went and those that came.
fn turn(window: &PanelWindow, next: Option<Open>) {
    let was = OPEN.with(|o| o.replace(next.clone()));
    let (panel, screen, dashboard) = next.as_ref().map_or_else(Default::default, |o| (o.panel.clone(), o.screen.clone(), o.dashboard));
    let (open, on) = (slint::SharedString::from(&panel), slint::SharedString::from(&screen));
    windows::publish("panels", move |w| {
        crate::slint_set!(w.global::<crate::Panels>(), set_open => open.clone(), set_screen => on.clone());
    });
    window.set_panel(panel.into());
    window.set_dashboard(dashboard);
    let shows = |open: &Option<Open>, name: &str| open.as_ref().is_some_and(|o| o.shows(name));
    let moved = was.as_ref().is_some_and(|was| was.screen != screen);
    let panels = PANELS.with(|p| p.borrow().clone());
    for (_, went) in panels.iter().filter(|(name, _)| shows(&was, name) && !shows(&next, name)) {
        went(false);
    }
    for (_, came) in panels.iter().filter(|(name, _)| shows(&next, name) && (moved || !shows(&was, name))) {
        came(true);
    }
    // The dashboard has what it shows.
    super::activity::follow();
    crate::notifications::follow();
}

fn resolve(screen: &str) -> String {
    if screen.is_empty() { compositor::focused_output() } else { screen.to_string() }
}

/// Opens a panel on a screen, or goes back from it when it shows there.
fn toggle(name: &str, screen: &str, x: Option<f32>) {
    let screen = resolve(screen);
    if showing_on(name, &screen) {
        return back();
    }
    open_at(name, &screen, x);
}

/// Opens a panel on a screen, the focused one for "": as the dashboard's page where that is open,
/// else as the dropdown. Clicks supply a bar-local center immediately. For shortcuts, the
/// highlighted button reports its center after layout, including newly created timer chips.
pub fn open_at(name: &str, screen: &str, x: Option<f32>) {
    let Some(window) = window() else { return };
    if hook(name).is_none() || crate::lock::engaged() {
        return;
    }
    crate::launcher::close();
    crate::notes::close();
    let screen = resolve(screen);
    if dashboard_on(&screen) {
        return show_page(&window, name);
    }
    super::tooltip::hide_for(window.window());
    let was = state();
    CENTER.set(x);
    turn(&window, Some(Open { screen: screen.clone(), panel: name.into(), dashboard: false, wide: false }));
    window.invoke_focus_panel();
    // Swapped on the same screen, the new panel shows at once; else the dropdown comes in.
    present(&window, was.is_none_or(|w| w.dashboard || w.screen != screen).then_some(screen));
}

/// Opens the dashboard on a screen, at a page or its Overview (""). On another screen it goes from there.
pub fn open_dashboard(page: &str, screen: &str) {
    let Some(window) = window() else { return };
    crate::launcher::close();
    crate::notes::close();
    if dashboard_on(screen) {
        return show_page(&window, page);
    }
    super::tooltip::hide_for(window.window());
    window.set_panel(slint::SharedString::new());
    if dashboard_open() {
        // Its cards go now, to come fresh on the other screen. To the panels it stays open, so a new timer isn't given up.
        window.set_dashboard(false);
        platform::instantiate(window.window());
    }
    window.global::<crate::Bar>().set_monitor(screen.into());
    FITTED.set(None);
    fit(&window, screen);
    let panel = page_for(&window, page);
    let wide = window.get_dashboard_layout().wide;
    window.invoke_focus_panel();
    turn(&window, Some(Open { screen: screen.into(), panel, dashboard: true, wide }));
    present(&window, Some(screen.into()));
}

/// The page a panel is in the dashboard: "" for what plays, and for a clock with a card of its own.
fn page_for(window: &PanelWindow, name: &str) -> String {
    let on_cards = name == "media" || (name == "clock" && window.get_dashboard_layout().wide);
    if on_cards { String::new() } else { name.into() }
}

fn show_page(window: &PanelWindow, name: &str) {
    let panel = page_for(window, name);
    let cards = window.get_dashboard_layout();
    if let Some(open) = state().filter(|o| o.panel != panel || o.wide != cards.wide) {
        super::tooltip::hide_below(window.window(), cards.around + cards.strip_height);
        turn(window, Some(Open { panel, wide: cards.wide, ..open }));
    }
}

/// Puts the window in its place, and has it come in where it is to on a screen it wasn't on, or
/// as the layout it wasn't.
fn present(window: &PanelWindow, comes: Option<String>) {
    place(window);
    let Some(screen) = comes else { return };
    platform::update_spec(window.window(), |s| s.output = (!screen.is_empty()).then_some(screen));
    // Hyprland can drop the second of two sizes a surface asks for in a row.
    platform::remake(window.window());
    window.set_entered(false);
    let _ = window.get_fade();
    let _ = window.show();
    window.set_entered(true);
    dim();
}

/// From a page to the Overview; a dropdown closes.
pub fn back() {
    match window() {
        Some(window) if dashboard_open() => show_page(&window, ""),
        _ => close(),
    }
}

/// Escape: out of a submenu and of a page first.
fn dismiss() {
    let Some(open) = state().filter(|o| o.dashboard) else { return close() };
    if open.panel == "tray-menu" && super::tray_menu::back() {
        return;
    }
    if open.panel.is_empty() { close() } else { back() }
}

/// The mouse's Back button: as Escape, but it leaves the Overview and the dropdowns open.
fn turn_back() {
    if dashboard_open() && !showing().is_empty() {
        dismiss();
    }
}

// A button can move as the bar reflows. Ignore events from a previous panel or output.
fn align(name: &str, screen: &str, x: f32) {
    if showing_on(name, screen)
        && !dashboard_open()
        && CENTER.replace(Some(x)) != Some(x)
        && let Some(window) = window()
    {
        place(&window);
    }
}

/// What is behind the window and closes it on a click outside: dimmed for the dashboard, and
/// clear for the dropdown, with a hole for the bar, so a click on another button swaps the panel.
pub(super) fn dim() {
    let Some(Open { screen, dashboard, .. }) = state() else { return };
    let hole = (!dashboard && super::enabled()).then(|| {
        let (x, y, width, height) = super::rect(&screen);
        (x as i32, y as i32, width as i32, height as i32)
    });
    let color = if dashboard { crate::themes::backdrop() } else { [0.0; 4] };
    platform::set_dim(Some((color, (!screen.is_empty()).then_some(screen), hole)));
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
/// where left() puts it. The dashboard goes in the middle of the screen, as large as its cards.
fn place(window: &PanelWindow) {
    if dashboard_open() {
        fit(window, &screen());
        let cards = window.get_dashboard_layout();
        return platform::update_spec(window.window(), |s| {
            (s.anchor, s.margin) = (Anchor::empty(), (0, 0, 0, 0));
            s.size = (cards.width as u32, cards.height as u32);
            let (beside, around) = (cards.beside as i32, cards.around as i32);
            s.room = (around, beside, around, beside);
        });
    }
    let left = left(window);
    let (top, reach) = (super::at_top(), super::reach() + MARGIN);
    let room = window.global::<crate::Shadow>().get_room() as i32;
    window.set_from_bottom(!top);
    window.set_room((platform::screen_size(Some(&screen())).1 - reach - MARGIN) as f32);
    platform::update_spec(window.window(), |s| {
        s.anchor = Anchor::LEFT | if top { Anchor::TOP } else { Anchor::BOTTOM };
        s.margin = if top { (reach, 0, 0, left) } else { (0, 0, reach, left) };
        s.size = (0, 0);
        s.room = (room, room, room, room);
    });
}

/// Lays the dashboard out for a screen and the text's size, and for nothing else, so that nothing
/// in it moves by itself: its strip has more rows where one has no room for its short forms now.
fn fit(window: &PanelWindow, screen: &str) {
    let (width, height) = platform::screen_size(Some(screen));
    let scale = window.global::<crate::Theme>().get_text_scale().max(1.0);
    let around = AROUND.max(super::reach() + MARGIN);
    let fitted = Some((width, height, scale, around, settings::get().bar.widgets.clone()));
    if FITTED.replace(fitted.clone()) == fitted {
        return;
    }
    // Even, as the compositor centers the window.
    let even = |length: f32| (length / 2.0).floor() * 2.0;
    let control = even(CONTROL_WIDTH * scale);
    let wide = CLOCK_WIDTH + GAP + control + SIDES <= width as f32;
    let lay = |rows: usize| {
        let strip = STRIP + STRIP_ROW * (rows - 1) as f32;
        let column = even((height as f32 - 2.0 * around as f32 - strip - GAP).min(COLUMN * scale));
        let control = if wide { control } else { even(control.min(width as f32 - NARROW_SIDES)) };
        let size = (if wide { CLOCK_WIDTH + GAP + control } else { control }, strip + GAP + column);
        // Hyprland cuts a window down to its screen, and would move the cards in it.
        let room = |screen: i32, length: f32| ((screen as f32 - length) / 2.0).floor().clamp(0.0, window.global::<crate::Shadow>().get_room());
        window.set_dashboard_layout(DashboardLayout {
            wide,
            rows: rows as i32,
            width: size.0,
            height: size.1,
            clock_width: CLOCK_WIDTH,
            control_width: control,
            strip_height: strip,
            gap: GAP,
            beside: room(width, size.0),
            around: room(height, size.1),
        });
        // The first of its forms that fits, or the shortest, which it follows from here on. Of several
        // rows, one can need the short form alone.
        let bar = window.global::<crate::Bar>();
        bar.set_widgets(super::strip_widgets(rows));
        let holds = |(chips, all): (bool, bool)| {
            bar.set_compact_chips(chips);
            bar.set_compact(all);
            platform::instantiate(window.window());
            window.get_strip_holds()
        };
        let forms = [(false, false), (true, false), (false, true), (true, true)].into_iter().filter(|&form| rows > 1 || form != (false, true));
        let mut shortest = (f32::MAX, (false, false));
        for form in forms {
            let length = holds(form);
            if length <= size.0 {
                return true;
            }
            if length < shortest.0 {
                // Measured, it can have taken a shorter one by itself.
                shortest = (length, (bar.get_compact_chips(), bar.get_compact()));
            }
        }
        holds(shortest.1);
        false
    };
    window.set_dashboard(true);
    // A narrow one always has two at least.
    let _ = (if wide { 1 } else { 2 }..=ROWS).any(lay);
}

/// The bar moved, or the screens or the text's size changed: the window takes its place again.
pub fn follow() {
    let Some(window) = window().filter(|_| is_open()) else { return };
    place(&window);
    if dashboard_open() {
        // Wide now, it has the clock beside the page.
        show_page(&window, &showing());
    }
    dim();
}

/// Where the window is: its screen, and its top-left there, off the bar and the shadow's room.
pub fn placed() -> Option<(String, (f32, f32))> {
    let window = window()?;
    let Open { screen, dashboard, .. } = state()?;
    let room = window.global::<crate::Shadow>().get_room();
    let (width, height) = platform::screen_size(Some(&screen));
    if dashboard {
        let cards = window.get_dashboard_layout();
        let middle = |screen: i32, length: f32, room: f32| (screen as f32 - length) / 2.0 - room;
        return Some((screen, (middle(width, cards.width, cards.beside), middle(height, cards.height, cards.around))));
    }
    let reach = (super::reach() + MARGIN) as f32;
    let top = if super::at_top() {
        reach - room
    } else {
        let own = window.window().size().to_logical(window.window().scale_factor()).height;
        height as f32 - reach + room - own
    };
    Some((screen, (left(&window) as f32 - room, top)))
}

pub fn toggle_on_focused(name: &str) {
    toggle(name, "", None);
}

pub fn open_on_focused(name: &str) {
    let screen = compositor::focused_output();
    if !showing_on(name, &screen) {
        open_at(name, &screen, None);
    }
}

/// Every panel: its name, then what the launcher shows and searches: title, icon, description, more words.
const CATALOG: &[[&str; 5]] = &[
    ["audio", "Speaker", "audio-output", "Volume and output devices", "sound volume output headphones speakers"],
    ["battery", "Battery", "battery", "Battery level and health", "charge health energy"],
    ["bluetooth", "Bluetooth", "bluetooth", "Connect and pair devices", "pair devices headphones"],
    ["clock", "Clock", "calendar", "Clock and calendar", "date time calendar"],
    ["display", "Display settings", "display", "Brightness and display controls", "screen brightness monitors night light"],
    ["keyboard", "Keyboard", "keyboard", "Switch input layouts", "input language layout"],
    ["media", "Now playing", "media", "Playback and track controls", "media music video playback"],
    ["microphone", "Microphone", "audio-input", "Volume and input devices", "input sound mic volume"],
    ["network", "Network", "wifi", "Wi-Fi and VPN connections", "wifi wi-fi vpn ethernet internet"],
    ["notifications", "Notifications", "bell", "History and Do Not Disturb", "alerts history do not disturb dnd"],
    ["power", "Power", "power", "Lock, sign out or shut down", "lock logout restart sleep shutdown session"],
    ["timer", "Active timers", "timer", "Manage running timers", "active countdown"],
    ["weather", "Weather", "weather-partly", "Local conditions and forecast", "forecast temperature"],
];

pub(crate) fn available() -> impl Iterator<Item = &'static [&'static str; 5]> {
    CATALOG.iter().filter(|p| supported(p[0]))
}

/// Check registration and hardware availability before offering a panel.
fn supported(name: &str) -> bool {
    CATALOG.iter().any(|p| p[0] == name)
        && hook(name).is_some()
        && match name {
            "battery" => crate::power::battery::available(),
            "bluetooth" => crate::network::bluetooth_available(),
            "display" => crate::display::available(),
            "keyboard" => crate::input::layouts() > 1,
            "media" => crate::audio::media::has_player(),
            "timer" => crate::clock::timers::any(),
            "weather" => crate::core::settings::get().weather.enabled,
            _ => true,
        }
}

fn unavailable(name: &str) -> String {
    format!("error: no {name} panel here (see speshell panel list)")
}

/// `msg panel`, as `speshell panel` asks it; a NAME alone toggles that panel and says
/// whether it shows.
fn command(args: &str) -> Option<String> {
    let (verb, name) = args.split_once(' ').map_or((args, ""), |(v, n)| (v, n.trim()));
    Some(match verb {
        "open" | "toggle" if name.is_empty() => return None,
        "" | "list" => available().map(|[name, title, ..]| format!("{name}\t{title}")).collect::<Vec<_>>().join("\n"),
        "close" => {
            back();
            String::new()
        }
        _ if crate::lock::engaged() => LOCKED.into(),
        "open" | "toggle" if !supported(name) => unavailable(name),
        name if !matches!(name, "open" | "toggle") && !supported(name) => unavailable(name),
        "open" => {
            open_on_focused(name);
            String::new()
        }
        "toggle" => {
            toggle_on_focused(name);
            String::new()
        }
        name => {
            toggle_on_focused(name);
            if visible(name) { "open" } else { "closed" }.to_string()
        }
    })
}

pub const COMMAND: ipc::Command = ipc::Command::new("panel", "[list | open NAME | toggle NAME | close | NAME]", command).public("");

/// Opens the dashboard on the focused screen, coming from another; closes it where it is open.
fn toggle_dashboard() {
    let screen = compositor::focused_output();
    if state().is_some_and(|o| o.dashboard && o.screen == screen) { close() } else { open_dashboard("", &screen) }
}

fn dashboard_command(args: &str) -> Option<String> {
    let (verb, name) = args.split_once(' ').map_or((args, ""), |(v, n)| (v, n.trim()));
    match (verb, name) {
        ("close", "") if dashboard_open() => close(),
        ("close", "") => {}
        ("open", _) | ("" | "toggle", "") if crate::lock::engaged() => return Some(LOCKED.into()),
        ("open", name) if !name.is_empty() && !supported(name) => return Some(unavailable(name)),
        ("open", name) => open_dashboard(name, &compositor::focused_output()),
        ("" | "toggle", "") => toggle_dashboard(),
        _ => return None,
    }
    Some(String::new())
}

pub const DASHBOARD: ipc::Command = ipc::Command::new("dashboard", "[open [PANEL] | toggle | close]", dashboard_command).public("toggle");

/// Closes the window, whatever it shows.
pub fn close() {
    let Some(window) = window().filter(|_| is_open()) else { return };
    super::tooltip::hide_for(window.window());
    turn(&window, None);
    let _ = window.hide();
    // A hidden window has no frame to let go of the cards in. One of their buttons may be what
    // closes them, so not yet.
    slint::Timer::single_shot(std::time::Duration::ZERO, move || platform::instantiate(window.window()));
    platform::set_dim(None);
}

pub fn start() {
    let window = with_spec(
        LayerSpec {
            namespace: "speshell-panel".into(),
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::LEFT,
            // Placed from the screen's edge, by the bar's place.
            exclusive_zone: -1,
            keyboard: KeyboardInteractivity::Exclusive,
            ..Default::default()
        },
        || PanelWindow::new().expect("panel window"),
    );
    window.on_dismiss(dismiss);
    window.on_resized({
        let window = window.as_weak();
        move || {
            // Only the dropdown is as large as what it shows.
            if let Some(w) = window.upgrade().filter(|_| is_open() && !dashboard_open()) {
                place(&w);
            }
        }
    });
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
            on_toggle => |n, s, x| toggle(&n, &s, Some(x)), on_align => |n, s, x| align(&n, &s, x), on_back => back, on_close => close,
        );
    });
    settings::on_change(|_| follow());
    crate::themes::on_change(dim);
    platform::on_dim_clicked(close);
    platform::on_back(turn_back);
    // Its screen went, and its surface with it.
    platform::on_closed(|closed| {
        if self::window().is_some_and(|w| std::ptr::eq(w.window(), closed)) {
            close();
        }
    });
}
