//! Contextual results share the Tools panel's availability and live action modes.
use slint::{ModelRc, VecModel};
use std::rc::Rc;

use super::apps::Extra;
use super::search::{Action, Source, row};
use crate::ToolRow;
use crate::themes::{self, library::Library, wallpaper};

fn tool(t: ToolRow) -> Extra<Source> {
    let (title, detail, primary, keywords) = match t.id.as_str() {
        "screenshot" => ("Screenshot", "Save to Pictures and copy to the clipboard.", "Select area", "capture print screen snapshot snip"),
        "record" if t.active => ("Stop recording", "Save the screen recording to Videos.", "Stop and save", "record screen video"),
        "record" => ("Record screen", "Record video with sound and save it to Videos.", "Select area", "capture video recording screencast"),
        "ocr" => ("Copy text from screen", "Select an area to read its text into the clipboard.", "Select area", "ocr recognize scan"),
        "color" => ("Pick screen color", "Copy a pixel’s color to the clipboard.", "Pick color", "eyedropper colour hex"),
        "qr" => ("Scan code", "Select a QR code or barcode to copy its contents.", "Select area", "qr barcode scan"),
        "dictate" if t.active => ("Dictation", t.label.as_str(), if t.busy { "Working…" } else { t.primary_label.as_str() }, "dictate voice speech stop"),
        "dictate" => ("Dictation", "Speak, then type the transcript into the focused app.", "Start dictation", "dictate voice speech"),
        _ => (t.label.as_str(), t.detail.as_str(), t.label.as_str(), ""),
    };
    let screen = t.secondary_mode == "screen";
    let action = Action::Tool { id: t.id.to_string(), mode: t.mode.to_string(), secondary: t.secondary_mode.to_string(), busy: t.busy };
    let (mut result, entry) = row(title, detail, &t.icon, "TOOLS", action);
    result.primary = primary.into();
    result.secondary = if screen { "Entire screen".into() } else { t.secondary_label };
    result.secondary_symbol = t.secondary_icon;
    result.region = screen || matches!(t.id.as_str(), "ocr" | "qr");
    result.busy = t.busy;
    Extra::new(Source::Tool(Box::new((result, entry))), format!("tool:{}", t.id), title, "", keywords, 0.0)
}

pub(super) fn tools() -> Vec<Extra<Source>> {
    let mut extras: Vec<_> = crate::tools::rows().into_iter().map(tool).collect();
    let (mut timer, entry) = row("Timer", "Set a countdown and follow it in the bar.", "timer", "TOOLS", Action::Command("timer"));
    timer.primary = "New timer".into();
    extras.push(Extra::new(Source::Tool(Box::new((timer, entry))), "tool:timer".into(), "Timer", "", "countdown alarm", 0.0));
    extras
}

pub(super) fn panels() -> impl Iterator<Item = Extra<Source>> {
    crate::bar::panels::available().filter_map(|(id, label)| {
        let (icon, description, terms) = match id {
            "audio" => ("audio-output", "Volume and output devices", "sound volume output headphones speakers"),
            "battery" => ("battery", "Battery level and health", "charge health energy"),
            "bluetooth" => ("bluetooth", "Connect and pair devices", "pair devices headphones"),
            "clipboard" => ("clipboard", "Browse clipboard history", "paste history copied"),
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
            // Tools has its own section and retains the legacy panel over IPC.
            _ => return None,
        };
        let title = match id {
            "display" => "Display settings",
            "timer" => "Active timers",
            _ => label,
        };
        let pair = row(title, description, icon, "PANELS", Action::Panel(id));
        Some(Extra::new(Source::Panel(Box::new(pair)), format!("panel:{id}"), title, id, terms, 0.0))
    })
}

pub(super) fn themes(library: &Library) -> Vec<Extra<Source>> {
    let active = themes::active();
    let saved = themes::saved();
    let mut themes: Vec<_> = library.themes.iter().collect();
    themes.sort_by_key(|t| t.id != active.id);
    themes
        .into_iter()
        .map(|t| {
            let path = library.wallpaper_for(&t.id, &saved);
            let wallpaper = library.wallpapers_of(&t.id).find(|w| Some(&w.path) == path.as_ref());
            let detail = if !themes::draws_wallpaper() {
                "Palette only · Shell wallpaper disabled".to_string()
            } else if let Some(w) = wallpaper {
                format!("{}   ·   Wallpaper and palette", w.title)
            } else {
                "Default wallpaper and palette".to_string()
            };
            let (mut result, mut entry) = row(&t.name, &detail, "check", "THEMES", Action::Theme(t.id.clone()));
            result.in_use = t.id == active.id;
            result.primary = format!("Apply {}", t.name).into();
            result.secondary = "Open gallery".into();
            result.secondary_symbol = "photo".into();
            let colors = ["surface2", "accent", "peach", "yellow", "text"].map(|key| t.palette.get(key));
            result.swatches = ModelRc::from(Rc::new(VecModel::from(colors.to_vec())));
            entry.wallpaper = Some(path.map_or_else(|| wallpaper::Source::default_for(&t.palette), wallpaper::Source::File));
            Extra::new(Source::Theme(Box::new((result, entry))), format!("theme:{}", t.id), &t.name, &t.id, "theme palette", 0.0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_targets_and_live_modes_follow_the_tools_panel() {
        let capture = tool(ToolRow { id: "screenshot".into(), secondary_mode: "screen".into(), ..Default::default() });
        let Source::Tool(pair) = capture.item else { panic!() };
        assert!(pair.0.region);
        assert!(matches!(pair.1.action, Action::Tool { ref secondary, .. } if secondary == "screen"));
        let recording = tool(ToolRow { id: "record".into(), active: true, mode: "stop".into(), ..Default::default() });
        let Source::Tool(pair) = recording.item else { panic!() };
        assert!(pair.0.secondary.is_empty() && !pair.0.region);
        assert!(matches!(pair.1.action, Action::Tool { ref mode, .. } if mode == "stop"));
        let dictation = tool(ToolRow { id: "dictate".into(), active: true, busy: true, secondary_mode: "cancel".into(), ..Default::default() });
        let Source::Tool(pair) = dictation.item else { panic!() };
        assert!(pair.0.busy);
        assert!(matches!(pair.1.action, Action::Tool { ref secondary, .. } if secondary == "cancel"));
    }
}
