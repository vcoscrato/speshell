//! Speshell glyphs on a 24-unit grid. Slint supplies the tint and rasterizes at
//! the output scale. Apps and tray items use the desktop icon theme separately.

use slint::Image;
use std::{cell::OnceCell, collections::HashMap, rc::Rc};

const MISSING: &str = "M12 2A10 10 0 1 1 12 22A10 10 0 1 1 12 2 M8.8 9C9 4.8 16 5.3 15.3 9.5C15 11.4 12 11.4 12 14 M12 17.4v.2";

// Space-separated names share one outline. Round caps also form the dot accents.
const GLYPHS: &[(&str, &str)] = &[
    // Navigation and actions
    ("command", "M3 5H21V19H3Z M7 9L10 12L7 15 M13 15H17"),
    ("apps", "M4 3H9V9H3V4Q3 3 4 3Z M17 2L21 6L17 10L13 6Z M3 14H9V20H4Q3 20 3 19Z M14 14H20V19Q20 20 19 20H14Z"),
    ("back", "M8 5L3 10L8 15 M4 10H15A5.5 5.5 0 0 1 15 21H11"),
    ("check", "M4 12L9 17L20 6"),
    ("chevron-down", "M5 9L12 16L19 9"),
    ("chevron-left", "M15 5L8 12L15 19"),
    ("chevron-right", "M9 5L16 12L9 19"),
    ("close", "M5 5L19 19 M19 5L5 19"),
    ("plus", "M4 12H20 M12 4V20"),
    ("search", "M10 2.5A7.5 7.5 0 1 1 10 17.5A7.5 7.5 0 1 1 10 2.5 M15.5 15.5L21 21"),
    ("web-search", "M10 18A8 8 0 1 1 18 10M2 10H14 M10 2Q4 10 10 18M10 2Q14 6 13.6 9 M16 12A4 4 0 1 1 16 20A4 4 0 1 1 16 12 M19 19L22 22"),
    ("alert", "M10.3 4Q12 1 13.7 4L22 18Q23 20.5 20 20.5H4Q1 20.5 2 18Z M12 9V13 M12 16.7V17"),
    ("info", "M12 2A10 10 0 1 1 12 22A10 10 0 1 1 12 2 M10 11H12V17H14 M12 6.7V7.2"),
    ("config", "M3 6H7 M13 6H21 M3 18H11 M17 18H21 M7 6A3 3 0 1 0 13 6A3 3 0 1 0 7 6 M11 18A3 3 0 1 0 17 18A3 3 0 1 0 11 18"),
    ("tray-fallback", "M12 2L22 12L12 22L2 12Z M8 12H8.2 M12 12H12.2 M16 12H16.2"),
    ("copy", "M8 9Q8 7 10 7H19Q21 7 21 9V19Q21 21 19 21H10Q8 21 8 19Z M15 3H5Q3 3 3 5V15"),
    ("clipboard", "M7 5H5Q4 5 4 7V19Q4 21 6 21H18Q20 21 20 19V7Q20 5 18 5H17 M8 3H16V7H8Z M8 12H16 M8 16H13"),
    ("text", "M4 6H20 M4 10H20 M4 14H20 M4 18H13"),
    ("link", "M10 14A5 5 0 0 0 17.1 14L20.5 10.6A5 5 0 0 0 13.4 3.5L11.7 5.2 M14 10A5 5 0 0 0 6.9 10L3.5 13.4A5 5 0 0 0 10.6 20.5L12.3 18.8"),
    ("folder-open", "M2 18V6Q2 4 4 4H9L12 7H19Q21 7 21 9 M2 20L5.5 11H22L18.5 20Z"),
    ("notes", "M18 12V19Q18 21 16 21H5Q3 21 3 19V6Q3 4 5 4H12 M9 15L10 11L19 2L22 5L13 14Z"),
    ("more", "M5 12h.2 M12 12h.2 M19 12h.2 M5 11.5v1 M12 11.5v1 M19 11.5v1"),
    ("preview", "M2 12Q12 -3 22 12Q12 27 2 12Z M9 12A3 3 0 1 0 15 12A3 3 0 1 0 9 12"),
    ("trash", "M3 6H21 M9 5V3H15V5 M5 7L6 19Q6 21 8 21H16Q18 21 18 19L19 7 M10 10V17 M14 10V17"),
    ("loader", "M12 2A10 10 0 1 1 2 12 M3.5 7V7.2 M7 3.5V3.7"),
    ("refresh", "M3 11A9 9 0 0 1 19 6L21 9 M21 4V9H16 M21 13A9 9 0 0 1 5 18L3 15 M3 20V15H8"),
    // Sound and media
    ("audio-input", "M8 6A4 4 0 0 1 16 6V10A4 4 0 0 1 8 10Z M4 10A8 8 0 0 0 20 10 M12 18V22"),
    ("audio-input-muted", "M4 3L21 20 M8 7V10Q8 14 12 14 M9 3Q16 0 16 6V10 M4 10Q4 20 15 18 M20 10L19 13 M12 18V22"),
    ("audio-output audio-output-high", "M3 9H7L12 4V20L7 15H3Z M15 8Q19 12 15 16 M18.5 5Q25 12 18.5 19"),
    ("audio-output-low", "M4 9H8L13 4V20L8 15H4Z M16.5 8Q21 12 16.5 16"),
    ("audio-output-muted", "M2 9H6L11 4V20L6 15H2Z M16 9L22 15 M22 9L16 15"),
    ("dictation", "M2 11V14 M6 7V18 M10 3V21 M14 6V18 M18 9V16 M22 11V13"),
    ("media", "M9 17.5A3.5 3 0 1 1 2 17.5A3.5 3 0 1 1 9 17.5V5L21 2.5V15 M9 9L21 6.5 M21 15A3.5 3 0 1 1 14 15A3.5 3 0 1 1 21 15"),
    ("media-next", "M5 5L15 12L5 19Z M19 5V19"),
    ("media-previous", "M19 5L9 12L19 19Z M5 5V19"),
    ("media-pause", "M5.5 4H9V20H5.5Z M15 4H18.5V20H15Z"),
    ("media-play", "M6 4Q6 2 8 3L21 11Q22 12 21 13L8 21Q6 22 6 20Z"),
    ("shuffle", "M2 6H5Q8 6 10 10L14 16Q15 18 18 18H22 M2 18H5Q8 18 9 15 M14 8Q15 6 18 6H22 M19 3L22 6L19 9 M19 15L22 18L19 21"),
    // Connectivity
    ("airplane", "M2 12L10 8V5Q12 -1 14 5V8L22 12V15L14 13L13.5 18L16 20V22L12 21L8 22V20L10.5 18L10 13L2 15Z"),
    ("network-wired", "M7 3H17V7H21V21H3V7H7Z M7 17V13 M10.3 17V13 M13.7 17V13 M17 17V13"),
    ("vpn", "M12 2Q16 5 21 5V11Q21 18 12 22Q3 18 3 11V5Q8 5 12 2Z M8 12L11 15L16 9"),
    ("bluetooth", "M5 6L18 17L11 22V2L18 7L5 18"),
    ("bluetooth-off", "M3 3L21 21 M11 6V2L18 7L15 10 M5 18L11 13V22L17 18"),
    ("wifi", "M2 8Q12 0 22 8 M5 12Q12 6 19 12 M8.5 16Q12 13 15.5 16 M11.5 20H12.5"),
    ("wifi-medium", "M5 12Q12 6 19 12 M8.5 16Q12 13 15.5 16 M11.5 20H12.5"),
    ("wifi-low", "M8.5 16Q12 13 15.5 16 M11.5 20H12.5"),
    ("wifi-empty", "M10.5 19A1.5 1.5 0 1 0 13.5 19A1.5 1.5 0 1 0 10.5 19"),
    ("wifi-off", "M3 3L21 21 M2 8L4 6.6 M9 4.4Q16 3 22 8 M5 12L8 10 M14 9.4Q17 10 19 12 M8.5 16Q11 14 13 15 M11.5 20H12.5"),
    // Power
    ("battery battery-empty", "M2 6H19V18H2Z M22 10V14"),
    ("battery-low", "M2 6H19V18H2Z M22 10V14 M5.3 9.5V14.5"),
    ("battery-medium", "M2 6H19V18H2Z M22 10V14 M5.3 9.5V14.5 M8.8 9.5V14.5"),
    ("battery-high", "M2 6H19V18H2Z M22 10V14 M5.3 9.5V14.5 M8.8 9.5V14.5 M12.3 9.5V14.5"),
    ("battery-full", "M2 6H19V18H2Z M22 10V14 M5.3 9.5V14.5 M8.8 9.5V14.5 M12.3 9.5V14.5 M15.8 9.5V14.5"),
    ("battery-charging", "M7 6H2V18H5 M14 6H19V18H14 M22 10V14 M12 3L7 13H13L8 21"),
    ("battery-health", "M3 12C-1 4 7 0 12 7C17 0 25 4 21 12Q18 17 12 21L6 16 M2 12H8L10 9L13 15L15 12H18"),
    ("awake", "M3 8H17V14Q17 19 12 19H8Q3 19 3 14Z M17 9H19A3 3 0 0 1 19 15H17 M7 5L8 2 M12 5L13 2 M3 22H19"),
    ("hibernate", "M2 5H12L2 18H12 M15 2H22L15 11H22 M16 15H21L16 21H21"),
    ("lock", "M7 10V7A5 5 0 0 1 17 7V10 M5 10H19Q21 10 21 12V19Q21 21 19 21H5Q3 21 3 19V12Q3 10 5 10Z M12 14V17"),
    ("logout", "M12 3H5Q3 3 3 5V19Q3 21 5 21H12 M10 12H22 M17 7L22 12L17 17"),
    ("plug", "M8 2V8 M16 2V8 M4 8H20 M6 8V12A6 6 0 0 0 18 12V8 M12 18V22"),
    ("power", "M12 2V12 M6.5 5.5A9 9 0 1 0 17.5 5.5"),
    ("restart", "M5 7A9 9 0 1 1 3 15 M5 2V8H11 M12 9V14"),
    ("relaunch", "M20 13A8 8 0 1 1 11 4 M14 5H20V11 M20 5L11 14"),
    ("sleep weather-night", "M20.5 15Q9 17 9 3A9.4 9.4 0 1 0 20.5 15Z"),
    // Devices
    ("display", "M4 3H20Q22 3 22 5V15Q22 17 20 17H4Q2 17 2 15V5Q2 3 4 3Z M12 17V21 M7 21H17"),
    ("screen-share", "M4 3H20Q22 3 22 5V15Q22 17 20 17H4Q2 17 2 15V5Q2 3 4 3Z M12 17V21 M7 21H17 M12 13V7 M9 10L12 7L15 10"),
    ("camera", "M12 2A7 7 0 1 1 12 16A7 7 0 1 1 12 2 M12 6.5A2.5 2.5 0 1 1 12 11.5A2.5 2.5 0 1 1 12 6.5 M9 15.3L7 21H17L15 15.3"),
    ("device-laptop", "M4 16V6Q4 4 6 4H18Q20 4 20 6V16 M2 16H22L20 20H4Z"),
    ("device-speaker", "M5 2H19V22H5Z M12 6V6.5 M8 14A4 4 0 1 0 16 14A4 4 0 1 0 8 14Z"),
    ("device-gamepad", "M9 6H15C21 3 23 18 21 19Q19 21 15 16H9Q5 21 3 19C1 18 3 3 9 6Z M6 11H10 M8 9V13 M15 12H15.2 M17 10H17.2"),
    ("device-headphones", "M3 16V12A9 9 0 0 1 21 12V16 M3 13H8V21H6Q3 21 3 18Z M21 13H16V21H18Q21 21 21 18Z"),
    ("device-keyboard keyboard", "M2 5H22V19H2Z M5.5 9H6 M9.6 9H10 M14 9H14.4 M18 9H18.5 M6 12H6.5 M10 12H10.5 M14 12H14.5 M18 12H18.5 M8 15.5H16"),
    ("device-mouse", "M5 9A7 7 0 0 1 19 9V15A7 7 0 0 1 5 15Z M12 6V10"),
    ("device-phone", "M7 2H17Q19 2 19 4V20Q19 22 17 22H7Q5 22 5 20V4Q5 2 7 2Z M10 18H14"),
    ("device-watch", "M5 9Q5 5 9 5H15Q19 5 19 9V15Q19 19 15 19H9Q5 19 5 15Z M8 5L9 2H15L16 5 M8 19L9 22H15L16 19 M12 9V12L15 14"),
    ("touchpad", "M2 5H22V20H2Z M2 15H22 M12 15V20 M8 11L12 8L16 11"),
    ("touchpad-off", "M3 2L22 21 M3 6H2V20H16 M11 5H22V15 M2 15H11 M10 15V20"),
    // Tools and notifications
    ("bell", "M4 17Q6 14 6 10V9A6 6 0 0 1 18 9V10Q18 14 20 17Z M9.5 20Q12 23 14.5 20"),
    ("bell-off", "M3 3L21 21 M6 7Q6 14 4 17H16 M9 4Q18 0 18 10L19 14 M9.5 20Q12 23 14.5 20"),
    ("bell-clear", "M12 17H3Q5 14 5 9A6.5 6.5 0 0 1 18 9 M9 20Q10 22 12 21 M15 13L22 20 M22 13L15 20"),
    ("calculator", "M4 2H20V22H4Z M4 9H20 M8 13H8.2 M12 13H12.2 M16 13V18 M8 18H8.2 M12 18H12.2"),
    ("calendar", "M3 5H21V21H3Z M3 10H21 M8 2V7 M16 2V7 M8 15H8.5 M12 15H12.5 M16 15H16.5"),
    ("color-picker", "M5 15L14 6L18 10L9 19H5Z M5 19L2 22 M11 4L20 13 M15 6L18 3Q22 1 21 6L18 9"),
    ("palette", "M12 2C-2 2 -1 22 11 22Q15 22 13 18Q11 14 17 14C25 14 22 2 12 2Z M6 12V12.6 M9 7V7.6 M15 7V7.6"),
    ("photo", "M2 4H22V20H2Z M2 17L8 11L12 15L15 12L22 19 M16 8H16.5"),
    ("qrcode", "M3 3H9V9H3Z M15 3H21V9H15Z M3 15H9V21H3Z M14 14H17V17H21 M21 13V13.4 M14 18V21H17 M21 21H21.3"),
    ("record", "M12 3A9 9 0 1 1 12 21A9 9 0 1 1 12 3 M12 8A4 4 0 1 1 12 16A4 4 0 1 1 12 8"),
    ("record-stop", "M5 5H19V19H5Z M8 8H16V16H8Z"),
    ("screen-recording", "M2 5H15V19H2Z M15 10L22 6V18L15 14 M6 9H7"),
    ("screenshot", "M3 8V3H8 M16 3H21V8 M21 16V21H16 M8 21H3V16 M8 12A4 4 0 1 0 16 12A4 4 0 1 0 8 12"),
    ("text-scan", "M2 8V4H6 M18 4H22V8 M22 16V20H18 M6 20H2V16 M7 9V8H17V9 M12 8V16 M9 16H15"),
    ("timer", "M5 3H19 M5 21H19 M7 3V7L12 12L17 7V3 M7 21V17L12 12L17 17V21 M10 7H14"),
    ("tools", "M16.5 2.5C11.6 1.6 8 5.6 9.2 10.2L3.3 16.1A3.25 3.25 0 0 0 7.9 20.7L13.8 14.8C18.4 16 22.4 12.4 21.5 7.5L17.7 11.3L12.7 6.3Z"),
    // Weather and light
    ("location", "M12 22Q4 14 4 10A8 8 0 1 1 20 10Q20 14 12 22Z M9 10A3 3 0 1 0 15 10A3 3 0 1 0 9 10"),
    (
        "brightness weather-clear",
        "M7 12A5 5 0 1 0 17 12A5 5 0 1 0 7 12 M12 2V3.5 M12 20.5V22 M2 12H3.5 M20.5 12H22 M5 5L6 6 M18 18L19 19 M5 19L6 18 M18 6L19 5",
    ),
    ("night-light", "M18 14Q9 14 10 4Q2 7 6 16 M2 17H22 M7 21H17 M18 3V9 M15 6H21"),
    ("cloud weather-cloudy", "M6 19C1 19 0 11 6 10C8 2 18 4 18 11C24 11 23 19 18 19Z"),
    ("weather-partly", "M6 20C1 20 1 13 6 13C7 6 17 7 17 13C23 13 22 20 17 20Z M11 8Q14 1 20 8 M15 2V3 M21 4L20 5 M9 4L10 5"),
    ("weather-partly-night", "M6 20C1 20 1 13 6 13C7 6 16 7 16 13C23 13 22 20 17 20Z M11 8Q11 3 16 2Q14 9 22 9L19 13"),
    ("weather-fog", "M2 12H22 M5 12Q4 9 8 8C11 1 20 5 19 12 M3 16H16 M20 16H21 M6 20H19"),
    ("weather-humidity", "M12 2Q5 11 5 15A7 7 0 0 0 19 15Q19 11 12 2Z M9 15Q9 17 11 18"),
    ("weather-rain", "M6 14C1 14 1 7 6 7C9 0 18 2 18 8C23 8 23 14 18 14H6 M8 17L6 21 M13 17L11 21 M18 17L16 21"),
    ("weather-rain-chance", "M2 12A10 9 0 1 1 22 12Q20 10 17 12Q14 10 12 12Q9 10 7 12Q4 10 2 12Z M12 12V19Q11 23 8 20"),
    ("weather-snow", "M12 2V22 M3 7L21 17 M3 17L21 7 M9 4L12 7L15 4 M9 20L12 17L15 20 M3 11L7 9L6 5 M21 11L17 9L18 5 M3 13L7 15L6 19 M21 13L17 15L18 19"),
    ("weather-storm", "M6 16C1 16 0 8 6 8C9 0 18 3 18 9C23 9 23 16 18 16 M13 10L9 16H15L10 22"),
    ("weather-sunrise", "M2 17H22 M6 21H18 M5 17A7 7 0 0 1 19 17 M12 7V2 M9 5L12 2L15 5 M3 9L5 11 M19 11L21 9"),
    ("weather-sunset", "M2 17H22 M6 21H18 M5 17A7 7 0 0 1 19 17 M12 2V7 M9 4L12 7L15 4 M3 9L5 11 M19 11L21 9"),
    ("weather-wind", "M2 8H12C18 8 14 0 11 4 M5 12H19C23 12 22 6 19 7 M2 16H13C19 16 16 24 12 20"),
];

fn draw(path: &str) -> Image {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24">
        <path d="{path}" fill="none" stroke="black" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"/>
    </svg>"#
    );
    Image::load_from_svg_data(svg.as_bytes()).expect("built-in icon")
}

pub fn start() {
    let mut icons = HashMap::new();
    for &(names, path) in GLYPHS {
        let image = Rc::new(OnceCell::new());
        for name in names.split_ascii_whitespace() {
            icons.insert(name, (path, image.clone()));
        }
    }
    let icons = Rc::new(icons);
    let missing = (MISSING, Rc::new(OnceCell::new()));
    crate::core::windows::publish("icons", move |w| {
        let (icons, missing) = (icons.clone(), missing.clone());
        w.global::<crate::Icons>().on_get(move |name| {
            let (path, image) = icons.get(name.as_str()).unwrap_or(&missing);
            image.get_or_init(|| draw(path)).clone()
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn icons_have_unique_names_and_render() {
        let mut seen = std::collections::HashSet::new();
        for &(names, path) in GLYPHS {
            for name in names.split_ascii_whitespace() {
                assert!(seen.insert(name), "duplicate icon {name}");
            }
            assert_eq!(draw(path).size().width, 24, "{names}");
        }
        assert_eq!(draw(MISSING).size().height, 24);
    }
}
