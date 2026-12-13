//! Shipped and user themes, wallpaper discovery and the selection saved for the greeter.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::core::{files, paths, settings::Ini};
use crate::themes::{fx, palette};

pub const DEFAULT: &str = "cosmos";

/// A theme, read from its theme.ini: what it is called and says of itself, the effects it
/// wears, its colors, and the problems in its theme.ini (it applies without the keys at fault).
#[derive(Clone)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub description: String,
    /// The name of the built-in effects, empty if disabled.
    pub effects: String,
    pub palette: palette::Palette,
    pub errors: Vec<String>,
    /// Only explicit, valid overrides go into the greeter snapshot.
    colors: Vec<(String, String)>,
}

impl Theme {
    pub(super) fn parse(id: &str, text: &str) -> Theme {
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
        if !effects.is_empty() && effects != id && fx::Theme::named(&effects).is_none() {
            errors.push(format!("theme '{effects}' has no effects"));
        }
        let mut colors = Vec::new();
        for (key, value, line) in ini.section("Colors") {
            if !palette::known(key) {
                errors.push(format!("line {line}: unknown color '{key}'"));
            } else if !palette::valid_hex(value) {
                errors.push(format!("line {line}: {key} must be #rrggbb"));
            } else {
                colors.push((key.to_owned(), value.to_owned()));
            }
        }
        Theme {
            id: id.to_string(),
            name: if name.is_empty() { title(id) } else { name.to_string() },
            description: ini.value("Theme", "description").to_string(),
            palette: palette::from_colors(colors.iter().map(|(k, v)| (k.as_str(), v.as_str()))),
            effects,
            colors,
            errors,
        }
    }

    /// Stands in for Cosmos when its folder is missing, as in a broken install.
    fn fallback() -> Theme {
        Theme {
            id: DEFAULT.into(),
            name: "Cosmos".into(),
            description: String::new(),
            effects: String::new(),
            palette: palette::from_colors([]),
            colors: Vec::new(),
            errors: Vec::new(),
        }
    }

    /// Its effects, when the shell has them.
    pub fn fx(&self) -> Option<fx::Theme> {
        fx::Theme::named(&self.effects)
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

/// Save the selection and greeter snapshot only when their contents change.
pub fn save(saved: &Saved, theme: &Theme) -> std::io::Result<bool> {
    // Keep the legacy effectsDir field for readers of existing snapshots.
    let effects_dir = theme.fx().map(|fx| paths::shell_dir().join("themes").join(fx.id()).display().to_string()).unwrap_or_default();
    let pairs = |list: &[(String, String)]| list.iter().map(|(k, v)| format!("{}:{}", quoted(k), quoted(v))).collect::<Vec<_>>().join(",");
    let text = format!(
        r#"{{"theme":{},"wallpaper":{},"wallpapers":{{{}}},"snapshot":{{"id":{},"name":{},"effects":{},"effectsDir":{},"colors":{{{}}},"errors":[]}}}}"#,
        quoted(&saved.theme),
        quoted(&saved.wallpaper),
        pairs(&saved.chosen),
        quoted(&theme.id),
        quoted(&theme.name),
        quoted(&theme.effects),
        quoted(&effects_dir),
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

/// Follow links when looking for wallpapers, with a depth limit for cycles.
fn images(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        if meta.is_dir() {
            if depth < 6 {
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
        let mut inis = BTreeMap::new();
        let mut wallpapers: Vec<Wallpaper> = Vec::new();
        for dir in &dirs {
            let Ok(entries) = std::fs::read_dir(dir) else { continue };
            let mut folders: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir() && !p.ends_with("common")).collect();
            folders.sort();
            for folder in folders {
                let id = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let ini = std::fs::read_to_string(folder.join("theme.ini")).ok();
                let mut found = Vec::new();
                images(&folder, 0, &mut found);
                if let Some(text) = ini {
                    inis.insert(id.clone(), text);
                } else if !found.is_empty() {
                    // Adding pictures alone keeps the shipped theme's colors and effects.
                    inis.entry(id.clone()).or_default();
                }
                for path in found {
                    let place = format!("{id}/{}", path.strip_prefix(&folder).unwrap_or(&path).display());
                    wallpapers.retain(|w| w.place != place);
                    wallpapers.push(Wallpaper { theme: id.clone(), title: title(&path.to_string_lossy()), place, path });
                }
            }
        }
        wallpapers.sort_by(|a, b| a.theme.to_lowercase().cmp(&b.theme.to_lowercase()).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase())));
        let mut themes: Vec<Theme> = inis.into_iter().map(|(id, text)| Theme::parse(&id, &text)).collect();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_accent_follows_peach_in_the_shell_and_greeter() {
        let theme = Theme::parse("custom", "[Theme]\neffects = fire\n[Colors]\npeach = #4080ff");
        assert!(theme.errors.is_empty());
        assert_eq!(theme.fx(), Some(fx::Theme::Fire));
        let greeter = palette::from_colors([("peach", "#4080ff")]);
        let effects = fx::palette::Palette::from(&theme.palette);
        assert_eq!(theme.palette.get("accent"), slint::Color::from_rgb_u8(64, 128, 255));
        assert_eq!(effects.accent, effects.peach);
        assert_eq!(effects, fx::palette::Palette::from(&greeter));
    }

    #[test]
    fn rejected_overrides_do_not_reach_effects_or_the_greeter_snapshot() {
        let theme = Theme::parse("custom", "[Colors]\nbase = #ff000000\naccent = #00ff00\naccent = #ff0000\nunknown = #abcdef");
        assert_eq!(theme.errors.len(), 3);
        assert_eq!(theme.colors, [("accent".to_string(), "#00ff00".to_string())]);
        let effects = fx::palette::Palette::from(&theme.palette);
        assert_eq!(effects.bg, fx::palette::Palette::from(&Theme::fallback().palette).bg);
        assert_eq!(effects.accent, fx::palette::Color::rgba(0.0, 1.0, 0.0, 1.0));
    }
}
