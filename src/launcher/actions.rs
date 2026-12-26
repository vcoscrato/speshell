//! Contextual results for installed tools, panels, themes and clipboard history.
use slint::{ModelRc, VecModel};
use std::rc::Rc;

use super::apps::Extra;
use super::preview::Picture;
use super::search::{Action, row};
use crate::LauncherScope as Scope;
use crate::clipboard::{self, Kind};
use crate::themes::{
    self,
    library::{Library, Theme},
    wallpaper,
};
use crate::tools::{ToolRow, dictation::recent};

fn tool(t: ToolRow) -> Extra {
    let action = Action::Tool { id: t.id.into(), mode: t.mode.into(), secondary: t.secondary_mode.into(), busy: t.busy };
    let (mut result, entry) = row(t.title, t.about, t.icon, "TOOLS", action);
    result.primary = t.primary.into();
    result.secondary = t.secondary_label.into();
    result.secondary_symbol = t.secondary_icon.into();
    result.busy = t.busy;
    Extra::new(Scope::Tools, (result, entry), format!("tool:{}", t.id), t.title, "", t.keywords, 0.0)
}

pub(super) fn tools() -> Vec<Extra> {
    let mut extras: Vec<_> = crate::tools::rows().into_iter().map(tool).collect();
    let (mut timer, entry) = row("Timer", "Set a countdown and follow it as it runs.", "timer", "TOOLS", Action::NewTimer);
    timer.primary = "New timer".into();
    extras.push(Extra::new(Scope::Tools, (timer, entry), "tool:timer".into(), "Timer", "", "countdown alarm", 0.0));
    extras
}

/// The last dictations, which only a search for dictation finds, after the tool.
pub(super) fn dictations() -> impl Iterator<Item = Extra> {
    recent::all().into_iter().enumerate().map(|(n, d)| {
        let about = format!("Dictated {}", crate::notifications::ago(d.at));
        let (mut result, entry) = row(&crate::tools::preview(&d.text), &about, "text", "DICTATION", Action::Dictation(d.text));
        (result.secondary, result.secondary_symbol) = ("Copy".into(), "copy".into());
        Extra::new(Scope::All, (result, entry), format!("dictation:{n}"), "", "dictation", "dictate voice speech", -(n as f64))
    })
}

pub(super) fn notes() -> impl Iterator<Item = Extra> {
    let pair = row("Notes", "Resume writing", "notes", "NOTES", Action::Note(String::new()));
    let drawer = Extra::new(Scope::All, pair, "notes".into(), "Notes", "", "notepad scratchpad", 0.0);
    std::iter::once(drawer).chain(crate::notes::titles().into_iter().map(|name| {
        let pair = row(&name, "Open in Notes", "notes", "NOTES", Action::Note(name.clone()));
        Extra::new(Scope::All, pair, format!("note:{name}"), &name, "", "", -5.0)
    }))
}

pub(super) fn panels() -> impl Iterator<Item = Extra> {
    let pair = row("Dashboard", "The clock, controls and notifications in one place", "apps", "PANELS", Action::Dashboard);
    let dashboard = Extra::new(Scope::All, pair, "dashboard".into(), "Dashboard", "", "overview control center", 0.0);
    std::iter::once(dashboard).chain(crate::bar::panels::available().map(|&[id, title, icon, description, terms]| {
        let pair = row(title, description, icon, "PANELS", Action::Panel(id));
        Extra::new(Scope::All, pair, format!("panel:{id}"), title, id, terms, 0.0)
    }))
}

/// What a theme's description opens with, to name it by.
fn summary(t: &Theme) -> Option<&str> {
    t.description.split('.').next().filter(|s| !s.is_empty())
}

fn swatches(t: &Theme) -> ModelRc<slint::Color> {
    let p = t.palette(themes::version_of(t));
    let colors = [p.surface2, p.accent, p.peach, p.yellow, p.text];
    ModelRc::from(Rc::new(VecModel::from(colors.to_vec())))
}

/// Each theme to find from the main search, where Enter opens it in Themes. The main search
/// ranks them after apps and windows that match as well.
pub(super) fn theme_finds(library: &Library) -> Vec<Extra> {
    library
        .themes
        .iter()
        .map(|t| {
            let about = summary(t).map_or_else(|| "Theme".to_string(), |s| format!("Theme  ·  {s}"));
            let (mut find, show) = row(&t.name, &about, "check", "THEMES", Action::ShowTheme(t.id.clone()));
            (find.icon, find.swatches) = (themes::emblem(&t.id), swatches(t));
            find.primary = "Preview".into();
            Extra::new(Scope::All, (find, show), format!("show-theme:{}", t.id), &t.name, &t.id, "theme", -50.0)
        })
        .collect()
}

/// Each theme to apply in Themes, the one in use first.
pub(super) fn themes(library: &Library) -> Vec<Extra> {
    let active = themes::active();
    let saved = themes::saved();
    let mut themes: Vec<_> = library.themes.iter().collect();
    themes.sort_by_key(|t| t.id != active.id);
    themes
        .into_iter()
        .map(|t| {
            let version = themes::version_of(t);
            let palette = t.palette(version);
            let wallpaper = library.wallpaper_for(&t.id, version, &saved);
            let detail = if !themes::draws_wallpaper() {
                "Colors and effects · Keep current wallpaper".to_string()
            } else if let Some(w) = wallpaper {
                format!("{}   ·   {}", w.title, summary(t).unwrap_or("Wallpaper and palette"))
            } else {
                "Default wallpaper and palette".to_string()
            };
            let (mut result, mut entry) = row(&t.name, &detail, "check", "THEMES", Action::Theme(t.id.clone()));
            result.in_use = t.id == active.id;
            result.palette_only = !themes::draws_wallpaper();
            result.primary = if result.palette_only { "Apply colors and effects".into() } else { format!("Apply {}", t.name).into() };
            result.icon = themes::emblem(&t.id);
            if themes::draws_wallpaper() && library.wallpapers_of(&t.id).nth(1).is_some() {
                result.secondary = "Choose wallpaper".into();
                result.secondary_symbol = "photo".into();
            }
            result.sample_base = palette.base;
            result.swatches = swatches(t);
            result.lettering = t.font.as_str().into();
            if !result.palette_only {
                entry.face = t.look(version);
                entry.thumbnail = library.sky(&t.id, version, "clock");
                entry.picture =
                    Some(Picture::Wallpaper(wallpaper.map_or_else(|| wallpaper::Source::default_for(&palette), |w| wallpaper::Source::File(w.path.clone()))));
            }
            Extra::new(Scope::Themes, (result, entry), format!("theme:{}", t.id), &t.name, &t.id, "theme palette", 0.0)
        })
        .collect()
}

pub(super) fn wallpapers(library: &Library, id: &str) -> Vec<Extra> {
    let active = themes::active();
    let theme = library.theme(id);
    let version = themes::version_of(theme);
    let chosen = library.wallpaper_for(id, version, &themes::saved()).map(|w| &w.path);
    let mut pictures: Vec<_> = library.wallpapers_of(id).collect();
    // Those of the version worn first, and the one in use before them.
    pictures.sort_by_key(|w| (Some(&w.path) != chosen, !w.fits(version)));
    pictures
        .into_iter()
        .map(|w| {
            let (mut result, mut entry) = row(
                &w.title,
                &format!("Wallpaper · {} colors", w.version.map_or(theme.name.clone(), |v| format!("{} {}", theme.name, v.name()))),
                "photo",
                "WALLPAPERS",
                Action::Wallpaper(w.path.clone()),
            );
            result.in_use = active.wallpaper.as_ref() == Some(&w.path);
            result.primary = if active.id == id { "Set wallpaper".into() } else { "Apply both".into() };
            result.thumbnail = true;
            entry.picture = Some(Picture::Wallpaper(wallpaper::Source::File(w.path.clone())));
            entry.thumbnail = Some(w.path.clone());
            Extra::new(Scope::Wallpapers, (result, entry), format!("wallpaper:{}", w.path.display()), &w.title, "", "background wallpaper", 0.0)
        })
        .collect()
}

/// The clipboard history, newest first.
pub(super) fn clipboard() -> Vec<Extra> {
    if !clipboard::available() {
        return Vec::new();
    }
    let paste = clipboard::can_paste();
    clipboard::with_entries(|entries| {
        entries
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
                if let Some(color) = themes::palette::parse_hex(e.title.trim()) {
                    (result.colored, result.swatch) = (true, color);
                }
                result.body = e.body.clone();
                result.removable = true;
                if let Some(path) = &e.picture {
                    (result.thumbnail, result.whole) = (true, true);
                    entry.picture = Some(Picture::Whole(path.clone()));
                    entry.thumbnail = Some(path.clone());
                }
                Extra::new(Scope::Clipboard, (result, entry), format!("clipboard:{}", e.id), &e.title, "", &e.search, 0.0)
            })
            .collect()
    })
}
