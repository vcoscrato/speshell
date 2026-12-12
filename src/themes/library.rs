//! The themes there are, found as ThemeService finds them: folders holding a theme.ini
//! and wallpapers, shipped under the shell's themes/ and added or overridden under the
//! user's (a folder of pictures alone is a theme, in Cosmos's colors); and the selection
//! theme.json keeps, which the login screen reads too.

use std::path::{Path, PathBuf};

use crate::core::{files, paths, settings::Ini};
use crate::themes::fx;

pub const DEFAULT: &str = "cosmos";

/// The palette's colors, as a theme.ini's [Colors] names them.
pub const COLOR_KEYS: [&str; 20] = [
    "base",
    "mantle",
    "crust",
    "surface0",
    "surface1",
    "surface2",
    "overlay0",
    "text",
    "subtext0",
    "subtext1",
    "red",
    "peach",
    "yellow",
    "green",
    "teal",
    "sky",
    "blue",
    "pink",
    "rosewater",
    "accent",
];

/// A theme, read from its theme.ini: what it is called and says of itself, the effects it
/// wears, its colors, and the problems in its theme.ini (it applies without the keys at fault).
#[derive(Clone)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub description: String,
    /// The theme whose effects it wears, "" for none; and their folder, "" when there are none.
    pub effects: String,
    pub effects_dir: String,
    /// Its good [Colors], in theme.ini's order, as written there.
    pub colors: Vec<(String, String)>,
    pub errors: Vec<String>,
    /// The theme.ini it was read from.
    pub ini: Option<PathBuf>,
}

impl Theme {
    /// A theme folder's theme.ini text (perhaps empty) as a theme, as parseTheme reads it.
    fn parse(id: &str, text: &str, ini_path: Option<PathBuf>) -> Theme {
        let ini = Ini::read(text);
        let mut errors = ini.errors();
        let named = ini.value("Theme", "effects");
        let name = ini.value("Theme", "name");
        let mut effects = if named.is_empty() { id.to_string() } else { named.to_string() };
        if named == "none" {
            effects.clear();
        } else if !named.is_empty() && !named.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
            errors.push("effects must be a theme's folder name, or none".into());
            effects = id.to_string();
        }
        // Only the effects built into the shell draw: a theme's own QML effects don't.
        let effects_dir = match fx::Theme::named(&effects) {
            Some(theme) => paths::shell_dir().join("themes").join(theme.id()).display().to_string(),
            None => String::new(),
        };
        if !effects.is_empty() && effects_dir.is_empty() && effects != id {
            errors.push(format!("theme '{effects}' has no effects"));
        }
        let mut colors = Vec::new();
        for (key, value, line) in ini.section("Colors") {
            if !COLOR_KEYS.contains(&key) {
                errors.push(format!("line {line}: unknown color '{key}'"));
            } else if !(value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit())) {
                errors.push(format!("line {line}: {key} must be #rrggbb"));
            } else {
                colors.push((key.to_owned(), value.to_owned()));
            }
        }
        Theme {
            id: id.to_string(),
            name: if name.is_empty() { title(id) } else { name.to_string() },
            description: ini.value("Theme", "description").to_string(),
            effects_dir: if effects.is_empty() { String::new() } else { effects_dir },
            effects,
            colors,
            errors,
            ini: ini_path,
        }
    }

    /// Stands in for Cosmos when its folder is missing, as in a broken install.
    fn fallback() -> Theme {
        Theme {
            id: DEFAULT.into(),
            name: "Cosmos".into(),
            description: String::new(),
            effects: String::new(),
            effects_dir: String::new(),
            colors: Vec::new(),
            errors: Vec::new(),
            ini: None,
        }
    }

    /// Its palette by Theme.qml's names, as its effects take it.
    pub fn fx_palette(&self) -> fx::palette::Palette {
        self.ini.as_ref().and_then(|i| fx::palette::Palette::load(i).ok()).unwrap_or_default()
    }

    /// Its effects, when the shell has them.
    pub fn fx(&self) -> Option<fx::Theme> {
        fx::Theme::named(&self.effects).filter(|_| !self.effects_dir.is_empty())
    }
}

pub struct Wallpaper {
    pub theme: String,
    /// Its place in its theme, "theme/file", by which a user's folder replaces a shipped one.
    place: String,
    pub path: PathBuf,
    pub title: String,
}

pub struct Library {
    /// By name, Cosmos among them even when its folder is missing.
    pub themes: Vec<Theme>,
    /// By theme, then by title.
    pub wallpapers: Vec<Wallpaper>,
    /// The themes folders: the shipped one, then the user's.
    pub dirs: [PathBuf; 2],
}

/// The selection theme.json keeps: the theme, its wallpaper, and the wallpaper last set for
/// each theme, in the order they were first set.
#[derive(Default, Clone, PartialEq)]
pub struct Saved {
    pub theme: String,
    pub wallpaper: String,
    pub chosen: Vec<(String, String)>,
}

impl Saved {
    pub fn chosen(&self, id: &str) -> Option<&str> {
        self.chosen.iter().find(|c| c.0 == id).map(|c| c.1.as_str())
    }

    /// Records `wallpaper` as the one last set for theme `id`.
    pub fn remember(&mut self, id: &str, wallpaper: &str) {
        match self.chosen.iter_mut().find(|c| c.0 == id) {
            Some(c) => c.1 = wallpaper.to_string(),
            None => self.chosen.push((id.to_string(), wallpaper.to_string())),
        }
    }
}

pub fn state_path() -> PathBuf {
    paths::data_dir().join("theme.json")
}

/// theme.json read over `current`, as finishStateLoad does: the selection only when it names
/// a theme, the wallpapers chosen only when they are there; a file that doesn't read (half
/// written, say) changes nothing.
pub fn read_saved(current: Saved) -> Saved {
    let raw = std::fs::read_to_string(state_path()).unwrap_or_default();
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else { return current };
    let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
    let mut s = current;
    if let Some(theme) = v["theme"].as_str().filter(|t| !t.is_empty()) {
        s.theme = theme.into();
        s.wallpaper = text(&v["wallpaper"]);
    }
    if let Some(o) = v["wallpapers"].as_object() {
        // serde_json's maps keep keys sorted: the order they were set in is read from the text.
        let mut chosen: Vec<(String, String)> = o.iter().map(|(k, v)| (k.clone(), text(v))).collect();
        let after = raw.find("\"wallpapers\"").map_or("", |i| &raw[i..]);
        chosen.sort_by_key(|(k, _)| after.find(&quoted(k)).unwrap_or(usize::MAX));
        s.chosen = chosen;
    }
    s
}

/// A JSON string.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into())
}

/// Writes theme.json as ThemeService does, compact: the selection, with a snapshot of the
/// theme for the login screen, which takes its effects and colors from it. Whether it
/// changed: the same text isn't written again.
pub fn save(saved: &Saved, theme: &Theme) -> std::io::Result<bool> {
    let pairs = |list: &[(String, String)]| list.iter().map(|(k, v)| format!("{}:{}", quoted(k), quoted(v))).collect::<Vec<_>>().join(",");
    let text = format!(
        r#"{{"theme":{},"wallpaper":{},"wallpapers":{{{}}},"snapshot":{{"id":{},"name":{},"effects":{},"effectsDir":{},"colors":{{{}}},"errors":[]}}}}"#,
        quoted(&saved.theme),
        quoted(&saved.wallpaper),
        pairs(&saved.chosen),
        quoted(&theme.id),
        quoted(&theme.name),
        quoted(&theme.effects),
        quoted(&theme.effects_dir),
        pairs(&theme.colors),
    );
    if std::fs::read_to_string(state_path()).is_ok_and(|old| old == text) {
        return Ok(false);
    }
    files::write_atomic(&state_path(), &text).map(|_| true)
}

/// "Fir village" for "fir-village.jpg", or for a folder "fir_village".
fn title(name: &str) -> String {
    let stem = Path::new(name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let spaced = stem.split(['-', '_']).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ");
    let spaced = if spaced.trim().is_empty() { stem } else { spaced.trim().to_string() };
    let mut chars = spaced.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn is_image(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| ["jpg", "jpeg", "png", "webp"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// The images under a theme folder, following links, but for its compiled shaders.
fn images(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        if meta.is_dir() {
            if depth < 6 && !(depth == 0 && path.file_name().is_some_and(|n| n == "qsb")) {
                images(&path, depth + 1, out);
            }
        } else if is_image(&path) {
            out.push(path);
        }
    }
}

impl Library {
    /// The shipped themes, then the user's, a later theme.ini or wallpaper replacing one of
    /// the same theme or place.
    pub fn scan() -> Library {
        let dirs = [paths::shell_dir().join("themes"), paths::config_dir().join("themes")];
        let mut inis: Vec<(String, String, Option<PathBuf>)> = Vec::new();
        let mut wallpapers: Vec<Wallpaper> = Vec::new();
        for dir in &dirs {
            let Ok(entries) = std::fs::read_dir(dir) else { continue };
            let mut folders: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir() && !p.ends_with("common")).collect();
            folders.sort();
            for folder in folders {
                let id = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let ini_path = folder.join("theme.ini");
                let ini = std::fs::read_to_string(&ini_path).ok();
                let mut found = Vec::new();
                images(&folder, 0, &mut found);
                // A folder of wallpapers is a theme even without a theme.ini.
                if ini.is_none() && found.is_empty() {
                    continue;
                }
                match inis.iter_mut().find(|t| t.0 == id) {
                    Some(theme) => {
                        if let Some(text) = ini {
                            theme.1 = text;
                            theme.2 = Some(ini_path);
                        }
                    }
                    None => {
                        let path = ini.is_some().then_some(ini_path);
                        inis.push((id.clone(), ini.unwrap_or_default(), path));
                    }
                }
                for path in found {
                    let place = format!("{id}/{}", path.strip_prefix(&folder).unwrap_or(&path).display());
                    wallpapers.retain(|w| w.place != place);
                    wallpapers.push(Wallpaper { theme: id.clone(), title: title(&path.to_string_lossy()), place, path });
                }
            }
        }
        wallpapers.sort_by(|a, b| a.theme.to_lowercase().cmp(&b.theme.to_lowercase()).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase())));
        let mut themes: Vec<Theme> = inis.into_iter().map(|(id, text, path)| Theme::parse(&id, &text, path)).collect();
        if !themes.iter().any(|t| t.id == DEFAULT) {
            themes.push(Theme::fallback());
        }
        themes.sort_by_key(|t| t.name.to_lowercase());
        Library { themes, wallpapers, dirs }
    }

    pub fn has(&self, id: &str) -> bool {
        self.themes.iter().any(|t| t.id == id)
    }

    /// Theme `id`, or Cosmos for one that isn't there.
    pub fn theme(&self, id: &str) -> &Theme {
        self.themes.iter().find(|t| t.id == id).or_else(|| self.themes.iter().find(|t| t.id == DEFAULT)).expect("Cosmos is always there")
    }

    pub fn ids(&self) -> Vec<&str> {
        self.themes.iter().map(|t| t.id.as_str()).collect()
    }

    /// The wallpapers of theme `id`, by title.
    pub fn wallpapers_of<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Wallpaper> + 'a {
        self.wallpapers.iter().filter(move |w| w.theme == id)
    }

    /// Number of wallpapers belonging to theme `id`.
    pub fn wallpaper_count(&self, id: &str) -> usize {
        self.wallpapers_of(id).count()
    }

    /// Whether `path` is one of a theme's wallpapers: matched by its place in the theme,
    /// so a path into another install of Speshell matches the same wallpaper here.
    pub fn own(&self, id: &str, path: &str) -> Option<PathBuf> {
        if path.is_empty() {
            return None;
        }
        self.wallpapers_of(id).find(|w| w.path.as_os_str() == path || path.ends_with(&format!("/{}", w.place))).map(|w| w.path.clone())
    }

    /// The wallpaper a theme comes with: the one last set for it, otherwise its first.
    pub fn wallpaper_for(&self, id: &str, saved: &Saved) -> Option<PathBuf> {
        saved.chosen(id).and_then(|p| self.own(id, p)).or_else(|| self.wallpapers_of(id).next().map(|w| w.path.clone()))
    }

    /// The theme folder holding `path`: the folder under a themes folder it is inside.
    pub fn theme_for(&self, path: &Path) -> Option<String> {
        let relative = self.dirs.iter().find_map(|dir| path.strip_prefix(dir).ok())?;
        let mut parts = relative.components();
        let folder = parts.next()?.as_os_str().to_string_lossy().into_owned();
        parts.next().map(|_| folder)
    }

    /// A random theme other than `current`.
    pub fn random_theme(&self, current: &str) -> Option<String> {
        let pool: Vec<&Theme> = self.themes.iter().filter(|t| t.id != current).collect();
        (!pool.is_empty()).then(|| pool[random_index(pool.len())].id.clone())
    }

    /// A random wallpaper of theme `id` other than `current`.
    pub fn random_wallpaper(&self, id: &str, current: Option<&Path>) -> Option<PathBuf> {
        let pool: Vec<&Wallpaper> = self.wallpapers_of(id).filter(|w| Some(w.path.as_path()) != current).collect();
        (!pool.is_empty()).then(|| pool[random_index(pool.len())].path.clone())
    }
}

/// A random index below `n`.
fn random_index(n: usize) -> usize {
    ((fx::random() * n as f64) as usize).min(n - 1)
}
