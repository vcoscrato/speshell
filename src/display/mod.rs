//! The displays: their brightness and the keyboard's backlight, the night light, and the
//! monitors as the compositor arranges them, with the Displays panel and the bar's display
//! button.
mod arrangement;
pub mod backlight;
mod ddc;
pub mod monitors;
mod night;

use crate::bar::panels;
use crate::core::{compositor, ipc, windows};
use crate::{PanelName, platform, themes};
use backlight::Kind;
pub use night::asks;
use slint::{ComponentHandle, Image, Model};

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

pub const PANEL: panels::Panel = panels::Panel {
    name: PanelName::Display,
    id: "display",
    title: "Display settings",
    icon: "display",
    description: "Brightness and display controls",
    words: "screen brightness monitors night light",
    available,
    shown,
};

/// Opening reads the displays and the backlights again, for changes no event tells of.
fn shown(shown: bool) {
    if shown {
        backlight::refresh();
        monitors::refresh();
    } else {
        monitors::refresh_soon();
    }
}

/// Whether the panel has anything to show: the compositor's monitors, a backlight or the night
/// light.
fn available() -> bool {
    compositor::available() || backlight::available() || platform::gamma_supported()
}

pub fn publish_bar() {
    let available = available();
    windows::publish("display.bar", move |w| w.global::<crate::Display>().set_available(available));
}

// Decode a single thumbnail for all tiles, only while the monitor map is visible.
fn load_wallpaper() {
    let Some(window) = panels::window() else { return };
    let display = window.global::<crate::Display>();
    display.set_wallpaper(Image::default());
    if !themes::draws_wallpaper() || panels::showing() != PanelName::Display || display.get_names().row_count() < 2 {
        return;
    }
    let source = themes::wallpaper_source(&themes::active());
    let _ = slint::spawn_local(async move {
        let Some(pixels) = source.pixels(480, 270).await else { return };
        if let Some(window) = panels::window()
            && panels::showing() == PanelName::Display
            && themes::draws_wallpaper()
            && themes::wallpaper_source(&themes::active()) == source
        {
            window.global::<crate::Display>().set_wallpaper(Image::from_rgba8(pixels));
        }
    });
}

pub fn start() {
    themes::on_worn(load_wallpaper);
    monitors::start();
    windows::publish("display.actions", |w| {
        crate::slint_set!(w.global::<crate::Display>(),
            on_load_wallpaper => load_wallpaper,
            on_set_brightness => backlight::set_shown,
            on_set_keyboard => |level| backlight::set(&Kind::Keyboard, level),
            on_toggle_night => night::toggle,
            on_warm => |k| night::warm(k.round() as u32), on_keep_warmth => |k| night::keep_warmth(k.round() as u32),
        );
    });
    publish_bar();
}
