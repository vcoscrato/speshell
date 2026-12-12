//! The displays: the screen's brightness and the keyboard's backlight, the night light, and
//! under Hyprland the monitors, with the Displays panel and the bar's display button.
pub mod backlight;
pub mod monitors;
mod night;

use crate::bar::panels;
use crate::core::{hyprland, ipc, windows};
use crate::platform;
use backlight::Kind;

/// What works with an invalid config.ini too, as the laptop's keys need: the backlights, the
/// night light and their commands.
pub fn start_early() {
    backlight::start();
    night::start();
    ipc::register("brightness", "[get|up|down|set PERCENT|keyboard]", backlight::command);
    ipc::register("nightlight", "[get|on|off|toggle]", night::command);
}

/// Whether the panel has anything to show: Hyprland's monitors, a backlight or the night light.
fn available() -> bool {
    hyprland::running() || backlight::available() || platform::gamma_supported()
}

/// The bar's button: the sun with a backlight to step with the wheel, else a display.
pub fn publish_bar() {
    let (available, icon) = (available(), if backlight::available() { "brightness" } else { "display" });
    windows::publish("display.bar", move |w| {
        let g = w.global::<crate::Display>();
        g.set_available(available);
        g.set_bar_icon(icon.into());
    });
}

/// The panel, the monitors and the panel's command, once config.ini reads valid.
pub fn start() {
    monitors::start();
    windows::publish("display.actions", |w| {
        let g = w.global::<crate::Display>();
        g.on_set_brightness(|v| backlight::set(Kind::Screen, v.round() as i32));
        g.on_step_brightness(backlight::step);
        g.on_set_keyboard(|level| backlight::set(Kind::Keyboard, level));
        g.on_toggle_night(night::toggle);
    });
    // Opening reads the displays and the backlights again, for changes no event tells of.
    panels::register("display", |shown| {
        if shown {
            backlight::refresh();
            monitors::refresh();
        }
    });
    ipc::register("display", "[status|mirror]", |args| match args {
        "" | "status" => format!("{}\nbacklight: {}\nnight light: {}", monitors::describe(), backlight::describe(), night::describe()),
        "mirror" if hyprland::running() => monitors::toggle_mirror(),
        "mirror" => "error: mirroring needs Hyprland".into(),
        other => format!("error: unknown display command: {other}"),
    });
    publish_bar();
}
