//! Speshell's icon names, each an SVG under shell/icons/: a pinned Tabler outline icon, or one
//! of Speshell's own in Tabler's style; and their images, loaded once each, behind every
//! window's Icons global. Apps' and tray items' icons come from the icon theme instead.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use slint::Image;

use crate::core::paths;

/// Each name and its file under icons/, without the extension, sorted by name.
const FILES: &[(&str, &str)] = &[
    ("airplane", "tabler/plane"),
    ("alert", "tabler/alert-triangle"),
    ("apps", "tabler/apps"),
    ("audio-input", "tabler/microphone"),
    ("audio-input-muted", "tabler/microphone-off"),
    ("audio-output", "tabler/volume"),
    ("audio-output-high", "tabler/volume"),
    ("audio-output-low", "tabler/volume-2"),
    ("audio-output-muted", "tabler/volume-off"),
    ("awake", "tabler/coffee"),
    ("back", "tabler/arrow-back-up"),
    ("battery", "tabler/battery"),
    ("battery-charging", "tabler/battery-charging"),
    ("battery-empty", "tabler/battery"),
    ("battery-full", "tabler/battery-4"),
    ("battery-health", "tabler/heartbeat"),
    ("battery-high", "tabler/battery-3"),
    ("battery-low", "tabler/battery-1"),
    ("battery-medium", "tabler/battery-2"),
    ("bell", "tabler/bell"),
    ("bell-clear", "tabler/bell-x"),
    ("bell-off", "tabler/bell-off"),
    ("bluetooth", "tabler/bluetooth"),
    ("bluetooth-off", "tabler/bluetooth-off"),
    ("brightness", "tabler/sun"),
    ("calculator", "tabler/calculator"),
    ("calendar", "tabler/calendar"),
    ("check", "tabler/check"),
    ("chevron-down", "tabler/chevron-down"),
    ("chevron-left", "tabler/chevron-left"),
    ("chevron-right", "tabler/chevron-right"),
    ("clipboard", "tabler/clipboard-text"),
    ("close", "tabler/x"),
    ("cloud", "tabler/cloud"),
    ("color-picker", "tabler/color-picker"),
    ("config", "tabler/adjustments-horizontal"),
    ("copy", "tabler/copy"),
    ("device-gamepad", "tabler/device-gamepad-2"),
    ("device-headphones", "tabler/headphones"),
    ("device-keyboard", "tabler/keyboard"),
    ("device-laptop", "tabler/device-laptop"),
    ("device-mouse", "tabler/mouse"),
    ("device-phone", "tabler/device-mobile"),
    ("device-speaker", "tabler/device-speaker"),
    ("device-watch", "tabler/device-watch"),
    ("dictation", "tabler/microphone"),
    ("display", "tabler/device-desktop"),
    ("folder-open", "tabler/folder-open"),
    ("hibernate", "tabler/zzz"),
    ("info", "tabler/info-circle"),
    ("keyboard", "tabler/keyboard"),
    ("loader", "tabler/loader-2"),
    ("location", "tabler/map-pin"),
    ("lock", "tabler/shield-lock"),
    ("logout", "tabler/logout"),
    ("media", "tabler/music"),
    ("media-next", "tabler/player-track-next"),
    ("media-pause", "tabler/player-pause"),
    ("media-play", "tabler/player-play"),
    ("media-previous", "tabler/player-track-prev"),
    ("missing", "tabler/help-circle"),
    ("network-wired", "tabler/network"),
    ("night-light", "tabler/sunset"),
    ("notes", "tabler/pencil"),
    ("palette", "tabler/palette"),
    ("photo", "tabler/photo"),
    ("plug", "tabler/plug"),
    ("plus", "tabler/plus"),
    ("power", "tabler/power"),
    ("qrcode", "tabler/qrcode"),
    ("record", "tabler/player-record"),
    ("record-stop", "tabler/player-stop"),
    ("refresh", "tabler/refresh"),
    ("relaunch", "tabler/rotate-clockwise-2"),
    ("restart", "tabler/reload"),
    ("screen-recording", "tabler/video"),
    ("screenshot", "tabler/screenshot"),
    ("search", "tabler/search"),
    ("shuffle", "tabler/arrows-shuffle"),
    ("sleep", "tabler/moon"),
    ("text-scan", "tabler/text-scan-2"),
    ("timer", "tabler/hourglass-high"),
    ("tools", "tabler/tool"),
    ("touchpad", "tabler/hand-finger"),
    ("touchpad-off", "tabler/hand-finger-off"),
    ("trash", "tabler/trash"),
    ("tray-fallback", "tabler/circle-dashed"),
    ("vpn", "tabler/shield-lock"),
    ("weather-clear", "tabler/sun"),
    ("weather-cloudy", "tabler/cloud"),
    ("weather-fog", "tabler/cloud-fog"),
    ("weather-humidity", "tabler/droplet"),
    ("weather-night", "tabler/moon"),
    ("weather-partly", "speshell/cloud-sun"),
    ("weather-partly-night", "speshell/cloud-moon"),
    ("weather-rain", "tabler/cloud-rain"),
    ("weather-rain-chance", "tabler/umbrella"),
    ("weather-snow", "tabler/cloud-snow"),
    ("weather-storm", "tabler/cloud-storm"),
    ("weather-sunrise", "tabler/sunrise"),
    ("weather-sunset", "tabler/sunset"),
    ("weather-wind", "tabler/wind"),
    ("web-search", "tabler/world-search"),
    ("wifi", "tabler/wifi"),
    ("wifi-empty", "tabler/wifi-0"),
    ("wifi-low", "tabler/wifi-1"),
    ("wifi-medium", "tabler/wifi-2"),
    ("wifi-off", "tabler/wifi-off"),
];

/// The file of the icon `name`, or of "missing".
fn file_of(name: &str) -> &'static str {
    let find = |name: &str| FILES.binary_search_by(|(n, _)| n.cmp(&name)).ok().map(|i| FILES[i].1);
    find(name).or_else(|| find("missing")).unwrap_or_default()
}

#[derive(Default)]
pub struct Icons {
    cache: RefCell<HashMap<String, Image>>,
}

/// Answers every window's Icons.get.
pub fn start() {
    let icons = Rc::new(Icons::default());
    crate::core::windows::publish("icons", move |w| {
        let icons = icons.clone();
        w.global::<crate::Icons>().on_get(move |name| icons.get(&name))
    });
}

impl Icons {
    fn get(&self, name: &str) -> Image {
        if let Some(image) = self.cache.borrow().get(name) {
            return image.clone();
        }
        let path = paths::shell_dir().join("icons").join(format!("{}.svg", file_of(name)));
        let image = Image::load_from_path(&path).unwrap_or_default();
        self.cache.borrow_mut().insert(name.to_string(), image.clone());
        image
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table is sorted for the search, and every file it names is in the checkout.
    #[test]
    fn names_files_that_exist() {
        assert!(FILES.windows(2).all(|w| w[0].0 < w[1].0), "FILES is not sorted by name");
        let icons = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("shell/icons");
        for (name, file) in FILES {
            assert!(icons.join(format!("{file}.svg")).is_file(), "{name}: no {file}.svg");
        }
        assert_eq!(file_of("no such icon"), "tabler/help-circle");
    }
}
