//! The dropdown from the bar: one window holding one panel at a time, hung under the button
//! that opened it, or over it on a bottom bar. A part registers its panel by name (and lists it
//! in PanelWindow); opening another swaps it in place, and a click outside or Escape closes it.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use slint::{ComponentHandle, SharedString};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::PanelWindow;
use crate::core::{compositor, ipc, windows};
use crate::platform::{self, LayerSpec, with_spec};

/// The room kept between the dropdown and the bar, and the screen's sides.
const MARGIN: i32 = 8;

/// Told when its panel shows (true) and when it goes (false).
type Shown = Rc<dyn Fn(bool)>;

thread_local! {
    static WINDOW: RefCell<Option<PanelWindow>> = const { RefCell::new(None) };
    static PANELS: RefCell<Vec<(&'static str, Shown)>> = const { RefCell::new(Vec::new()) };
    /// The panel shown and its screen; "" while none is.
    static OPEN: RefCell<(String, String)> = const { RefCell::new((String::new(), String::new())) };
    /// Bar-local button center. Without a visible button, use the middle of the bar.
    static CENTER: Cell<Option<f32>> = const { Cell::new(None) };
}

/// The dropdown's window, for a part that draws into it (the clock's face).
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

/// The panel shown, "" for none.
pub fn showing() -> String {
    OPEN.with(|o| o.borrow().0.clone())
}

fn showing_on(name: &str, screen: &str) -> bool {
    OPEN.with(|o| {
        let open = o.borrow();
        open.0 == name && open.1 == screen
    })
}

fn publish() {
    let (open, screen) = OPEN.with(|o| o.borrow().clone());
    let (open, screen): (SharedString, SharedString) = (open.into(), screen.into());
    windows::publish("panels", move |w| {
        crate::slint_set!(w.global::<crate::Panels>(), set_open => open.clone(), set_screen => screen.clone());
    });
}

/// Close an existing dropdown on this output or open it at its button.
fn toggle(name: &str, screen: &str, x: Option<f32>) {
    let target = if screen.is_empty() { compositor::focused_output() } else { screen.to_string() };
    if showing_on(name, &target) {
        return close();
    }
    open_at(name, &target, x);
}

/// Clicks supply a bar-local center immediately. For shortcuts, the highlighted
/// button reports its center after layout, including newly created timer chips.
pub fn open_at(name: &str, screen: &str, x: Option<f32>) {
    let Some(window) = window() else { return };
    let Some(shown) = hook(name) else { return };
    crate::launcher::close();
    crate::notes::close();
    super::tooltip::hide_for(window.window());
    let screen = if screen.is_empty() { compositor::focused_output() } else { screen.to_string() };
    let (was, was_screen) = OPEN.with(|o| o.replace((name.to_string(), screen.clone())));
    if was != name
        && let Some(went) = hook(&was)
    {
        went(false);
    }
    CENTER.set(x);
    publish();
    window.set_panel(name.into());
    shown(true);
    window.invoke_focus_panel();
    let output = (!screen.is_empty()).then_some(screen.clone());
    platform::update_spec(window.window(), |s| s.output = output.clone());
    place(&window);
    // Swapped on the same screen, the new panel shows at once; else the dropdown comes in.
    if was.is_empty() || was_screen != screen {
        window.set_entered(false);
        let _ = window.show();
        window.set_entered(true);
        dim();
    }
}

// A button can move as the bar reflows. Ignore events from a previous panel or output.
fn align(name: &str, screen: &str, x: f32) {
    if showing_on(name, screen)
        && CENTER.replace(Some(x)) != Some(x)
        && let Some(window) = window()
    {
        place(&window);
    }
}

/// The clear dim behind the dropdown, which closes it on a click outside, with a hole for
/// the bar, so a click on another button swaps the panel.
pub(super) fn dim() {
    let screen = OPEN.with(|o| o.borrow().1.clone());
    if showing().is_empty() {
        return;
    }
    let (x, y, width, height) = super::rect(&screen);
    let output = (!screen.is_empty()).then_some(screen);
    platform::set_dim(Some(([0.0; 4], output, Some((x as i32, y as i32, width as i32, height as i32)))));
}

/// The dropdown's left edge: centred on its button, kept on the screen; at the left on a
/// screen too narrow for it.
fn left(window: &PanelWindow) -> i32 {
    let width = window.get_want_width();
    let screen = OPEN.with(|o| o.borrow().1.clone());
    let screen_width = platform::screen_size(Some(&screen)).0 as f32;
    let (start, _, bar_width, _) = super::rect(&screen);
    let center = CENTER.get().map_or(start + bar_width / 2.0, |x| super::origin(&screen).0 + x);
    (center - width / 2.0).clamp(MARGIN as f32, (screen_width - MARGIN as f32 - width).max(MARGIN as f32)).round() as i32
}

/// Hangs the dropdown from the bar: under it, or over it on a bottom bar, its left edge
/// where left() puts it.
fn place(window: &PanelWindow) {
    let left = left(window);
    let (top, reach) = (super::at_top(), super::reach() + MARGIN);
    window.set_from_bottom(!top);
    let screen = OPEN.with(|o| o.borrow().1.clone());
    window.set_room((platform::screen_size(Some(&screen)).1 - reach - MARGIN) as f32);
    platform::update_spec(window.window(), |s| {
        s.anchor = Anchor::LEFT | if top { Anchor::TOP } else { Anchor::BOTTOM };
        s.margin = if top { (reach, 0, 0, left) } else { (0, 0, reach, left) };
    });
}

/// The bar moved: the dropdown hangs from it again, and its tooltip goes.
pub fn follow_bar() {
    if let Some(window) = window().filter(|_| !showing().is_empty()) {
        super::tooltip::hide_for(window.window());
        place(&window);
        dim();
    }
}

/// Where the dropdown's window is: its screen, and its top-left there, off the bar and the shadow's room.
pub fn placed() -> Option<(String, (f32, f32))> {
    let window = window().filter(|_| !showing().is_empty())?;
    let screen = OPEN.with(|o| o.borrow().1.clone());
    let reach = (super::reach() + MARGIN) as f32;
    let room = window.global::<crate::Shadow>().get_room();
    let top = if super::at_top() {
        reach - room
    } else {
        let height = window.window().size().to_logical(window.window().scale_factor()).height;
        platform::screen_size(Some(&screen)).1 as f32 - reach + room - height
    };
    Some((screen, (left(&window) as f32 - room, top)))
}

pub fn toggle_on_focused(name: &str) {
    toggle(name, "", None);
}

fn open_on_focused(name: &str) {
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

/// `msg panel`, as `speshell panel` asks it; a NAME alone toggles that panel and says
/// whether it shows.
fn command(args: &str) -> Option<String> {
    let (verb, name) = args.split_once(' ').map_or((args, ""), |(v, n)| (v, n.trim()));
    Some(match verb {
        "open" | "toggle" if name.is_empty() => return None,
        "" | "list" => available().map(|[name, title, ..]| format!("{name}\t{title}")).collect::<Vec<_>>().join("\n"),
        "close" => {
            close();
            String::new()
        }
        "open" | "toggle" if !supported(name) => format!("error: no {name} panel here (see speshell panel list)"),
        "open" => {
            open_on_focused(name);
            String::new()
        }
        "toggle" => {
            toggle_on_focused(name);
            String::new()
        }
        name if !supported(name) => format!("error: no {name} panel here (see speshell panel list)"),
        name => {
            toggle_on_focused(name);
            if showing() == name { "open" } else { "closed" }.to_string()
        }
    })
}

pub const COMMAND: ipc::Command = ipc::Command::new("panel", "[list | open NAME | toggle NAME | close | NAME]", command).public("");

pub fn close() {
    let was = OPEN.with(|o| std::mem::take(&mut o.borrow_mut().0));
    if was.is_empty() {
        return;
    }
    publish();
    if let Some(window) = window() {
        super::tooltip::hide_for(window.window());
        window.set_panel(SharedString::new());
        let _ = window.hide();
    }
    if let Some(went) = hook(&was) {
        went(false);
    }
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
    let room = window.global::<crate::Shadow>().get_room() as i32;
    platform::update_spec(window.window(), |s| s.room = (room, room, room, room));
    window.on_dismiss(close);
    window.on_resized({
        let window = window.as_weak();
        move || {
            if let Some(w) = window.upgrade() {
                place(&w);
            }
        }
    });
    windows::add("panel", windows::Win::Panel(window.clone_strong()));
    WINDOW.set(Some(window));
    windows::publish("panels.actions", |w| {
        crate::slint_set!(w.global::<crate::Panels>(), on_toggle => |n, s, x| toggle(&n, &s, Some(x)), on_align => |n, s, x| align(&n, &s, x));
    });
    publish();
    platform::on_dim_clicked(close);
    // Its screen went, and its surface with it.
    platform::on_closed(|closed| {
        if self::window().is_some_and(|w| std::ptr::eq(w.window(), closed)) {
            close();
        }
    });
}
