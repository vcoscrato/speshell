//! The displays: the screen's brightness and the keyboard's backlight, the night light, and
//! the monitors as the compositor arranges them, with the Displays panel and the bar's
//! display button.
pub mod backlight;
pub mod monitors;
mod night;

use crate::bar::panels;
use crate::core::{compositor, ipc, windows};
use crate::{platform, themes};
use backlight::Kind;
use slint::{ComponentHandle, Image, Model, Rgba8Pixel, SharedPixelBuffer};

pub const BRIGHTNESS: ipc::Command = ipc::Command::new("brightness", "[get | up | down | set PERCENT | keyboard]", backlight::command).public("").early();
pub const NIGHTLIGHT: ipc::Command = ipc::Command::new("nightlight", ipc::SWITCH, night::command).public("").early();
pub const DISPLAY: ipc::Command = ipc::Command::new("display", "[status | mirror]", |args| {
    Some(match args {
        "" | "status" => format!("{}\nbacklight: {}\nnight light: {}", monitors::describe(), backlight::describe(), night::describe()),
        "mirror" if compositor::available() => monitors::toggle_mirror(),
        "mirror" => "error: the compositor can't mirror displays".into(),
        _ => return None,
    })
});

/// What works with an invalid config.ini too, as the laptop's keys need: the backlights, the
/// night light and their commands.
pub fn start_early() {
    backlight::start();
    night::start();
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

// Decode a single thumbnail for all tiles, only while the monitor map is visible.
fn load_wallpaper() {
    let Some(window) = panels::window() else { return };
    let display = window.global::<crate::Display>();
    display.set_wallpaper(Image::default());
    if !themes::draws_wallpaper() || panels::showing() != "display" || display.get_tab_names().row_count() < 2 {
        return;
    }
    let source = themes::wallpaper_source(&themes::active());
    std::thread::spawn(move || {
        let Some(pixels) = source.pixels(480, 270) else { return };
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(window) = panels::window()
                && panels::showing() == "display"
                && themes::draws_wallpaper()
                && themes::wallpaper_source(&themes::active()) == source
            {
                let image = Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&pixels, 480, 270));
                window.global::<crate::Display>().set_wallpaper(image);
            }
        });
    });
}

pub fn start() {
    themes::on_worn(load_wallpaper);
    monitors::start();
    windows::publish("display.actions", |w| {
        crate::slint_set!(w.global::<crate::Display>(),
            on_load_wallpaper => load_wallpaper,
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
    publish_bar();
}
