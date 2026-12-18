//! The displays: the screen's brightness and the keyboard's backlight, the night light, and
//! the monitors as the compositor arranges them, with the Displays panel and the bar's
//! display button.
pub mod backlight;
pub mod monitors;
mod night;

use crate::bar::panels;
use crate::core::{compositor, ipc, windows};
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

/// Whether the panel has anything to show: the compositor's monitors, a backlight or the night
/// light.
pub(crate) fn available() -> bool {
    compositor::available() || backlight::available() || platform::gamma_supported()
}

pub fn publish_bar() {
    let (available, icon) = (available(), if backlight::available() { "brightness" } else { "display" });
    windows::publish("display.bar", move |w| {
        crate::slint_set!(w.global::<crate::Display>(), set_available => available, set_bar_icon => icon.into());
    });
}

pub fn start() {
    monitors::start();
    windows::publish("display.actions", |w| {
        crate::slint_set!(w.global::<crate::Display>(),
            on_set_brightness => |v| backlight::set(Kind::Screen, v.round() as i32),
            on_step_brightness => backlight::step,
            on_set_keyboard => |level| backlight::set(Kind::Keyboard, level),
            on_toggle_night => night::toggle,
        );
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
        "mirror" if compositor::available() => monitors::toggle_mirror(),
        "mirror" => "error: the compositor can't mirror displays".into(),
        other => format!("error: unknown display command: {other}"),
    });
    publish_bar();
}
