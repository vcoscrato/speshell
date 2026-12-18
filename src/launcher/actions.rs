//! Contextual results for installed tools, panels, themes and clipboard history.
use slint::{Image, ModelRc, VecModel};
use std::rc::Rc;

use super::apps::Extra;
use super::preview::Picture;
use super::search::{Action, Source, row};
use crate::LauncherScope as Scope;
use crate::clipboard::{self, Kind};
use crate::themes::{self, library::Library, wallpaper};
use crate::tools::ToolRow;

fn tool(t: ToolRow) -> Extra<Source> {
    let (title, detail, primary, keywords) = match t.id {
        "screenshot" => ("Screenshot", "Save to Pictures and copy to the clipboard.", "Select area", "capture print screen snapshot snip"),
        "record" if t.active => ("Stop recording", "Save the screen recording to Videos.", "Stop and save", "record screen video"),
        "record" => ("Record screen", "Record video with sound and save it to Videos.", "Select area", "capture video recording screencast"),
        "ocr" => ("Copy text from screen", "Select an area to read its text into the clipboard.", "Select area", "ocr recognize scan"),
        "color" => ("Pick screen color", "Copy a pixel’s color to the clipboard.", "Pick color", "eyedropper colour hex"),
        "qr" => ("Scan code", "Select a QR code or barcode to copy its contents.", "Select area", "qr barcode scan"),
        "dictate" if t.active => ("Dictation", t.label.as_str(), if t.busy { "Working…" } else { t.primary_label.as_str() }, "dictate voice speech stop"),
        "dictate" => ("Dictation", "Speak, then type the transcript into the focused app.", "Start dictation", "dictate voice speech"),
        _ => (t.label.as_str(), t.detail, t.label.as_str(), ""),
    };
    let screen = t.secondary_mode == "screen";
    let action = Action::Tool { id: t.id.to_string(), mode: t.mode.to_string(), secondary: t.secondary_mode.to_string(), busy: t.busy };
    let (mut result, entry) = row(title, detail, &t.icon, "TOOLS", action);
    result.primary = primary.into();
    result.secondary = if screen { "Entire screen".into() } else { t.secondary_label };
    result.secondary_symbol = t.secondary_icon;
    result.busy = t.busy;
    Extra::new(Source::Row(Scope::Tools, Box::new((result, entry))), format!("tool:{}", t.id), title, "", keywords, 0.0)
}

pub(super) fn tools() -> Vec<Extra<Source>> {
    let mut extras: Vec<_> = crate::tools::rows().into_iter().map(tool).collect();
    let (mut timer, entry) = row("Timer", "Set a countdown and follow it in the bar.", "timer", "TOOLS", Action::Command("timer"));
    timer.primary = "New timer".into();
    extras.push(Extra::new(Source::Row(Scope::Tools, Box::new((timer, entry))), "tool:timer".into(), "Timer", "", "countdown alarm", 0.0));
    extras
}

pub(super) fn panels() -> impl Iterator<Item = Extra<Source>> {
    crate::bar::panels::available().filter_map(|(id, label)| {
        let (icon, description, terms) = match id {
            "audio" => ("audio-output", "Volume and output devices", "sound volume output headphones speakers"),
            "battery" => ("battery", "Battery level and health", "charge health energy"),
            "bluetooth" => ("bluetooth", "Connect and pair devices", "pair devices headphones"),
            "clock" => ("calendar", "Clock and calendar", "date time calendar"),
            "display" => ("display", "Brightness and display controls", "screen brightness monitors night light"),
            "keyboard" => ("keyboard", "Switch input layouts", "input language layout"),
            "media" => ("media", "Playback and track controls", "media music video playback"),
            "microphone" => ("audio-input", "Volume and input devices", "input sound mic volume"),
            "network" => ("wifi", "Wi-Fi and VPN connections", "wifi wi-fi vpn ethernet internet"),
            "notes" => ("notes", "Read and edit notes", "notepad scratchpad"),
            "notifications" => ("bell", "History and Do Not Disturb", "alerts history do not disturb dnd"),
            "power" => ("power", "Lock, sign out or shut down", "lock logout restart sleep shutdown session"),
            "timer" => ("timer", "Manage running timers", "active countdown"),
            "weather" => ("weather-partly", "Local conditions and forecast", "forecast temperature"),
            _ => return None,
        };
        let title = match id {
            "display" => "Display settings",
            "timer" => "Active timers",
            _ => label,
        };
        let pair = row(title, description, icon, "PANELS", Action::Panel(id));
        Some(Extra::new(Source::Row(Scope::All, Box::new(pair)), format!("panel:{id}"), title, id, terms, 0.0))
    })
}

fn emblem(id: &str) -> Image {
    thread_local! {
        static EMBLEMS: [(&'static str, Image); 8] = [
            ("air", Image::load_from_svg_data(include_bytes!("../themes/air/emblem.svg")).expect("built-in emblem")),
            ("christmas", Image::load_from_svg_data(include_bytes!("../themes/christmas/emblem.svg")).expect("built-in emblem")),
            ("cosmos", Image::load_from_svg_data(include_bytes!("../themes/cosmos/emblem.svg")).expect("built-in emblem")),
            ("earth", Image::load_from_svg_data(include_bytes!("../themes/earth/emblem.svg")).expect("built-in emblem")),
            ("fire", Image::load_from_svg_data(include_bytes!("../themes/fire/emblem.svg")).expect("built-in emblem")),
            ("relampago", Image::load_from_svg_data(include_bytes!("../themes/relampago/emblem.svg")).expect("built-in emblem")),
            ("sugar", Image::load_from_svg_data(include_bytes!("../themes/sugar/emblem.svg")).expect("built-in emblem")),
            ("water", Image::load_from_svg_data(include_bytes!("../themes/water/emblem.svg")).expect("built-in emblem")),
        ];
    }
    EMBLEMS.with(|icons| icons.iter().find(|(name, _)| *name == id).map(|(_, image)| image.clone()).unwrap_or_default())
}

/// Each theme twice: to apply in Themes, and to find from the main search, where Enter opens
/// it in Themes first. The main search ranks them after apps and windows that match as well.
pub(super) fn themes(library: &Library) -> Vec<Extra<Source>> {
    let active = themes::active();
    let saved = themes::saved();
    let mut themes: Vec<_> = library.themes.iter().collect();
    themes.sort_by_key(|t| t.id != active.id);
    themes
        .into_iter()
        .flat_map(|t| {
            let path = library.wallpaper_for(&t.id, &saved);
            let wallpaper = library.wallpapers_of(&t.id).find(|w| Some(&w.path) == path.as_ref());
            let summary = t.description.split('.').next().filter(|s| !s.is_empty());
            let detail = if !themes::draws_wallpaper() {
                "Colors and effects · Keep current wallpaper".to_string()
            } else if let Some(w) = wallpaper {
                format!("{}   ·   {}", w.title, summary.unwrap_or("Wallpaper and palette"))
            } else {
                "Default wallpaper and palette".to_string()
            };
            let (mut result, mut entry) = row(&t.name, &detail, "check", "THEMES", Action::Theme(t.id.clone()));
            result.in_use = t.id == active.id;
            result.palette_only = !themes::draws_wallpaper();
            result.primary = if result.palette_only { "Apply colors and effects".into() } else { format!("Apply {}", t.name).into() };
            result.icon = emblem(&t.id);
            if themes::draws_wallpaper() && library.wallpapers_of(&t.id).nth(1).is_some() {
                result.secondary = "Choose wallpaper".into();
                result.secondary_symbol = "photo".into();
            }
            result.sample_base = t.palette.get("base");
            let colors = ["surface2", "accent", "peach", "yellow", "text"].map(|key| t.palette.get(key));
            result.swatches = ModelRc::from(Rc::new(VecModel::from(colors.to_vec())));
            if !result.palette_only {
                entry.picture = Some(Picture::Wallpaper(path.map_or_else(|| wallpaper::Source::default_for(&t.palette), wallpaper::Source::File)));
            }
            let about = summary.map_or_else(|| "Theme".to_string(), |s| format!("Theme  ·  {s}"));
            let (mut find, show) = row(&t.name, &about, "check", "THEMES", Action::ShowTheme(t.id.clone()));
            (find.icon, find.swatches) = (result.icon.clone(), result.swatches.clone());
            find.primary = "Preview".into();
            [
                Extra::new(Source::Row(Scope::Themes, Box::new((result, entry))), format!("theme:{}", t.id), &t.name, &t.id, "theme palette", 0.0),
                Extra::new(Source::Row(Scope::All, Box::new((find, show))), format!("show-theme:{}", t.id), &t.name, &t.id, "theme", -50.0),
            ]
        })
        .collect()
}

pub(super) fn wallpapers(library: &Library, id: &str) -> Vec<Extra<Source>> {
    let active = themes::active();
    let theme = library.theme(id);
    let chosen = library.wallpaper_for(id, &themes::saved());
    let mut pictures: Vec<_> = library.wallpapers_of(id).collect();
    pictures.sort_by_key(|w| Some(&w.path) != chosen.as_ref());
    pictures
        .into_iter()
        .map(|w| {
            let (mut result, mut entry) =
                row(&w.title, &format!("Wallpaper · {} colors", theme.name), "photo", "WALLPAPERS", Action::Wallpaper(w.path.clone()));
            result.in_use = active.wallpaper.as_ref() == Some(&w.path);
            result.primary = if active.id == id { "Set wallpaper".into() } else { "Apply both".into() };
            result.thumbnail = true;
            entry.picture = Some(Picture::Wallpaper(wallpaper::Source::File(w.path.clone())));
            entry.thumbnail = Some(w.path.clone());
            Extra::new(
                Source::Row(Scope::Wallpapers, Box::new((result, entry))),
                format!("wallpaper:{}", w.path.display()),
                &w.title,
                "",
                "background wallpaper",
                0.0,
            )
        })
        .collect()
}

/// The clipboard history, newest first, and a command that clears it.
pub(super) fn clipboard() -> Vec<Extra<Source>> {
    if !clipboard::available() {
        return Vec::new();
    }
    let paste = clipboard::can_paste();
    clipboard::with_entries(|entries| {
        let mut extras: Vec<_> = entries
            .iter()
            .map(|e| {
                let symbol = match e.kind {
                    Kind::Text => "text",
                    Kind::Link => "link",
                    Kind::Files => "folder-open",
                    Kind::Image => "photo",
                    Kind::Data => "clipboard",
                };
                let (mut result, mut entry) = row(&e.title, &e.about(), symbol, "CLIPBOARD", Action::Clipboard(e.id));
                result.primary = if paste { "Paste" } else { "Copy" }.into();
                result.primary_symbol = "clipboard".into();
                if paste {
                    result.secondary = "Copy".into();
                    result.secondary_symbol = "copy".into();
                }
                result.body = e.body.clone();
                result.removable = true;
                if let Some(path) = &e.picture {
                    (result.thumbnail, result.whole) = (true, true);
                    entry.picture = Some(Picture::Whole(path.clone()));
                    entry.thumbnail = Some(path.clone());
                }
                Extra::new(Source::Row(Scope::Clipboard, Box::new((result, entry))), format!("clipboard:{}", e.id), &e.title, "", &e.search, 0.0)
            })
            .collect();
        if !entries.is_empty() {
            let detail = if entries.len() == 1 { "Forget the copied item".into() } else { format!("Forget all {} copied items", entries.len()) };
            let pair = row("Clear clipboard history", &detail, "trash", "COMMAND", Action::Command("clear-clipboard"));
            let terms = "delete erase forget wipe copied";
            extras.push(Extra::new(Source::Row(Scope::Commands, Box::new(pair)), "clipboard:clear".into(), "Clear clipboard history", "", terms, 0.0));
        }
        extras
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_themes_have_emblems_and_other_ids_use_palette_swatches() {
        for id in ["air", "christmas", "cosmos", "earth", "fire", "relampago", "sugar", "water"] {
            assert_eq!(emblem(id).size().width, 24);
        }
        assert_eq!(emblem("custom").size().width, 0);
    }

    #[test]
    fn capture_targets_and_live_modes_in_the_launcher() {
        let capture = tool(ToolRow { id: "screenshot", secondary_mode: "screen", ..Default::default() });
        let Source::Row(Scope::Tools, pair) = capture.item else { panic!() };
        assert!(matches!(pair.1.action, Action::Tool { ref secondary, .. } if secondary == "screen"));
        let recording = tool(ToolRow { id: "record", active: true, mode: "stop", ..Default::default() });
        let Source::Row(Scope::Tools, pair) = recording.item else { panic!() };
        assert!(pair.0.secondary.is_empty());
        assert!(matches!(pair.1.action, Action::Tool { ref mode, .. } if mode == "stop"));
        let dictation = tool(ToolRow { id: "dictate", active: true, busy: true, secondary_mode: "cancel", ..Default::default() });
        let Source::Row(Scope::Tools, pair) = dictation.item else { panic!() };
        assert!(pair.0.busy);
        assert!(matches!(pair.1.action, Action::Tool { ref secondary, .. } if secondary == "cancel"));
    }
}
