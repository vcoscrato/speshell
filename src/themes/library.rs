//! Shipped and user themes, their light and dark versions, wallpaper discovery and the selection
//! saved for the greeter.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::core::{files, paths, settings::Ini};
use crate::themes::{fx, palette};

pub const DEFAULT: &str = "cosmos";

/// What a theme wears by day and by night.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Version {
    Light,
    Dark,
}

impl Version {
    /// Also the name of the folder its pictures go in.
    pub fn name(self) -> &'static str {
        match self {
            Version::Light => "light",
            Version::Dark => "dark",
        }
    }

    pub fn named(name: &str) -> Option<Version> {
        [Version::Light, Version::Dark].into_iter().find(|v| v.name() == name)
    }

    pub fn other(self) -> Version {
        if self == Version::Light { Version::Dark } else { Version::Light }
    }
}

/// A version's colors as the theme names them, and all of them.
#[derive(Clone)]
struct Colors {
    named: BTreeMap<String, String>,
    palette: palette::Palette,
}

impl Colors {
    fn new(named: BTreeMap<String, String>) -> Colors {
        Colors { palette: palette::from_colors(named.iter().map(|(k, v)| (k.as_str(), v.as_str()))), named }
    }
}

#[derive(Clone)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub description: String,
    pub effects: String,
    /// The family of its titles and numbers; empty for the interface's own.
    pub font: String,
    pub errors: Vec<String>,
    dark: Colors,
    light: Option<Colors>,
}

/// The colors a section names, with what is wrong in it.
fn colors(ini: &Ini, section: &str, errors: &mut Vec<String>) -> BTreeMap<String, String> {
    let mut colors = BTreeMap::new();
    for (key, value, line) in ini.section(section) {
        if !palette::known(key) {
            errors.push(format!("line {line}: unknown color '{key}'"));
        } else if palette::parse_hex(value).is_none() {
            errors.push(format!("line {line}: {key} must be #rrggbb"));
        } else {
            colors.insert(key.to_owned(), value.to_owned());
        }
    }
    colors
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
        let named = colors(&ini, "Colors", &mut errors);
        let light = colors(&ini, "Light", &mut errors);
        // What [Light] leaves out stays as it is by night, but for the two made to read on the panel.
        let light = (!light.is_empty()).then(|| {
            let mut all: BTreeMap<_, _> =
                named.iter().filter(|(name, _)| !["highlight", "mark"].contains(&name.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
            all.extend(light);
            Colors::new(all)
        });
        Theme {
            id: id.to_string(),
            name: if name.is_empty() { title(id) } else { name.to_string() },
            description: ini.value("Theme", "description").to_string(),
            font: ini.value("Theme", "font").to_string(),
            dark: Colors::new(named),
            light,
            effects,
            errors,
        }
    }

    fn fallback() -> Theme {
        Theme {
            id: DEFAULT.into(),
            name: "Cosmos".into(),
            description: String::new(),
            effects: String::new(),
            font: String::new(),
            dark: Colors::new(BTreeMap::new()),
            light: None,
            errors: Vec::new(),
        }
    }

    pub fn fx(&self) -> Option<fx::Theme> {
        fx::Theme::named(&self.effects)
    }

    pub fn has_light(&self) -> bool {
        self.light.is_some()
    }

    /// The version it wears when this one is asked for: its only one, without a [Light].
    pub fn wears(&self, asked: Version) -> Version {
        if self.has_light() { asked } else { Version::Dark }
    }

    fn colors(&self, version: Version) -> &Colors {
        self.light.as_ref().filter(|_| version == Version::Light).unwrap_or(&self.dark)
    }

    pub fn palette(&self, version: Version) -> palette::Palette {
        self.colors(version).palette
    }

    /// How its effects look; None without them.
    pub fn look(&self, version: Version) -> Option<fx::Look> {
        self.fx().map(|theme| fx::Look { theme, palette: self.palette(version) })
    }
}

pub struct Wallpaper {
    pub theme: String,
    place: String,
    pub path: PathBuf,
    pub title: String,
    /// The version its folder, light or dark, is for; None fits both.
    pub version: Option<Version>,
}

impl Wallpaper {
    pub fn fits(&self, version: Version) -> bool {
        self.version.is_none_or(|v| v == version)
    }
}

/// A version switched to by hand, until the sun next rises or sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub version: Version,
    pub until: i64,
}

#[derive(Default)]
pub struct Library {
    pub themes: Vec<Theme>,
    pub wallpapers: Vec<Wallpaper>,
    pub dirs: [PathBuf; 2],
}

#[derive(Default, Clone, PartialEq)]
pub struct Saved {
    pub theme: String,
    pub wallpaper: String,
    /// The last wallpaper of each theme, by its id, or by id/light and id/dark for one of a version.
    pub chosen: BTreeMap<String, String>,
    pub held: Option<Held>,
}

fn version_key(id: &str, version: Version) -> String {
    format!("{id}/{}", version.name())
}

impl Saved {
    fn chosen(&self, id: &str, version: Version) -> impl Iterator<Item = &str> {
        [self.chosen.get(&version_key(id, version)), self.chosen.get(id)].into_iter().flatten().map(String::as_str)
    }

    pub fn remember(&mut self, wallpaper: &Wallpaper) {
        let (id, path) = (&wallpaper.theme, wallpaper.path.display().to_string());
        if let Some(version) = wallpaper.version {
            self.chosen.insert(version_key(id, version), path);
        } else {
            [Version::Light, Version::Dark].iter().for_each(|v| _ = self.chosen.remove(&version_key(id, *v)));
            self.chosen.insert(id.clone(), path);
        }
    }
}

pub fn state_path() -> PathBuf {
    paths::data_dir().join("theme.json")
}

#[derive(Deserialize)]
struct RawSaved {
    #[serde(default)]
    theme: String,
    #[serde(default)]
    wallpaper: String,
    #[serde(default)]
    wallpapers: Option<BTreeMap<String, String>>,
    #[serde(default)]
    held: Option<Held>,
}

pub fn read_saved(mut s: Saved) -> Saved {
    let Ok(raw) = std::fs::read_to_string(state_path()) else { return s };
    let Ok(v) = serde_json::from_str::<RawSaved>(&raw) else { return s };
    if !v.theme.is_empty() {
        s.theme = v.theme;
        s.wallpaper = v.wallpaper;
    }
    if let Some(wallpapers) = v.wallpapers {
        s.chosen = wallpapers;
    }
    s.held = v.held;
    s
}

#[derive(Serialize)]
struct SavedFile<'a> {
    theme: &'a str,
    wallpaper: &'a str,
    wallpapers: &'a BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    held: Option<Held>,
    snapshot: Snapshot<'a>,
}

#[derive(Serialize)]
struct Snapshot<'a> {
    effects: &'a str,
    font: &'a str,
    colors: &'a BTreeMap<String, String>,
}

pub fn save(saved: &Saved, theme: &Theme, version: Version) -> std::io::Result<bool> {
    let file = SavedFile {
        theme: &saved.theme,
        wallpaper: &saved.wallpaper,
        wallpapers: &saved.chosen,
        held: saved.held,
        snapshot: Snapshot { effects: &theme.effects, font: &theme.font, colors: &theme.colors(version).named },
    };
    let text = serde_json::to_string(&file).map_err(std::io::Error::other)?;
    if std::fs::read_to_string(state_path()).is_ok_and(|old| old == text) {
        return Ok(false);
    }
    files::write_atomic(&state_path(), &text).map(|_| true)
}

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

/// The folder of a theme with the pictures its panels show, which are no wallpapers.
const SKIES: &str = "skies";

fn images(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        if meta.is_dir() {
            if depth < 6 && !(depth == 0 && path.ends_with(SKIES)) {
                images(&path, depth + 1, out);
            }
        } else if is_image(&path) {
            out.push(path);
        }
    }
}

impl Library {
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
                    inis.entry(id.clone()).or_default();
                }
                for path in found {
                    let within = path.strip_prefix(&folder).unwrap_or(&path);
                    let version = within.parent().and_then(|p| p.iter().next()).and_then(|first| Version::named(first.to_str()?));
                    let place = format!("{id}/{}", within.display());
                    wallpapers.retain(|w| w.place != place);
                    wallpapers.push(Wallpaper { theme: id.clone(), title: title(&path.to_string_lossy()), place, path, version });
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

    pub fn theme(&self, id: &str) -> &Theme {
        self.themes.iter().find(|t| t.id == id).or_else(|| self.themes.iter().find(|t| t.id == DEFAULT)).expect("Cosmos is always there")
    }

    pub fn ids(&self) -> Vec<&str> {
        self.themes.iter().map(|t| t.id.as_str()).collect()
    }

    pub fn wallpapers_of<'a>(&'a self, id: &str) -> impl Iterator<Item = &'a Wallpaper> {
        self.wallpapers.iter().filter(move |w| w.theme == id)
    }

    pub fn own<'a>(&'a self, id: &str, path: &str) -> Option<&'a Wallpaper> {
        if path.is_empty() {
            return None;
        }
        self.wallpapers_of(id).find(|w| w.path.as_os_str() == path || path.ends_with(&format!("/{}", w.place)))
    }

    /// What a theme's version shows: the last one chosen for it, its first, or any there is.
    pub fn wallpaper_for<'a>(&'a self, id: &str, version: Version, saved: &Saved) -> Option<&'a Wallpaper> {
        saved
            .chosen(id, version)
            .find_map(|p| self.own(id, p).filter(|w| w.fits(version)))
            .or_else(|| self.wallpapers_of(id).find(|w| w.fits(version)))
            .or_else(|| self.wallpapers_of(id).next())
    }

    /// The picture a theme's version has for a panel: skies/PLACE-VERSION.jpg, or skies/PLACE.jpg.
    pub fn sky(&self, id: &str, version: Version, place: &str) -> Option<PathBuf> {
        let names = [format!("{place}-{}", version.name()), place.to_string()];
        let within = |dir: &PathBuf, name: &String| dir.join(id).join(SKIES).join(name).with_extension("jpg");
        self.dirs.iter().rev().flat_map(|dir| names.iter().map(move |name| within(dir, name))).find(|path| path.is_file())
    }

    pub fn theme_for(&self, path: &Path) -> Option<String> {
        let relative = self.dirs.iter().find_map(|dir| path.strip_prefix(dir).ok())?;
        let mut parts = relative.components();
        let folder = parts.next()?.as_os_str().to_string_lossy().into_owned();
        parts.next().map(|_| folder)
    }

    pub fn random_theme(&self, current: &str) -> Option<String> {
        let pool: Vec<&Theme> = self.themes.iter().filter(|t| t.id != current).collect();
        (!pool.is_empty()).then(|| pool[random_index(pool.len())].id.clone())
    }

    pub fn random_wallpaper<'a>(&'a self, id: &str, version: Version, current: Option<&Path>) -> Option<&'a Wallpaper> {
        let pool: Vec<&Wallpaper> = self.wallpapers_of(id).filter(|w| w.fits(version) && Some(w.path.as_path()) != current).collect();
        (!pool.is_empty()).then(|| pool[random_index(pool.len())])
    }
}

fn random_index(n: usize) -> usize {
    ((fx::random() * n as f64) as usize).min(n - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_accent_follows_peach_in_the_shell_and_greeter() {
        let theme = Theme::parse("custom", "[Theme]\neffects = cosmos\n[Colors]\npeach = #4080ff");
        assert!(theme.errors.is_empty());
        assert_eq!(theme.fx(), Some(fx::Theme::Cosmos));
        let greeter = palette::from_colors([("peach", "#4080ff")]);
        assert_eq!(theme.palette(Version::Dark).accent, slint::Color::from_rgb_u8(64, 128, 255));
        assert_eq!(theme.palette(Version::Dark), greeter);
    }

    #[test]
    fn rejected_overrides_do_not_reach_effects_or_the_greeter_snapshot() {
        let theme = Theme::parse("custom", "[Colors]\nbase = #ff000000\naccent = #00ff00\naccent = #ff0000\nunknown = #abcdef");
        assert_eq!(theme.errors.len(), 3);
        assert_eq!(theme.dark.named, BTreeMap::from([("accent".to_string(), "#00ff00".to_string())]));
        assert_eq!(theme.dark.palette.base, Theme::fallback().dark.palette.base);
        assert_eq!(theme.dark.palette.accent, slint::Color::from_rgb_u8(0, 255, 0));
    }

    #[test]
    fn a_light_version_keeps_the_colors_it_does_not_name() {
        let theme = Theme::parse("custom", "[Colors]\nbase = #101010\nred = #ff0000\nhighlight = #ffeecc\n[Light]\nbase = #f0f0f0\ntext = #101010");
        let (light, dark) = (theme.palette(Version::Light), theme.palette(Version::Dark));
        assert!(light.is_light() && !dark.is_light());
        assert_eq!(light.red, dark.red);
        assert_ne!(light.highlight, dark.highlight);
        assert_eq!(Theme::parse("custom", "[Colors]\nbase = #101010").wears(Version::Light), Version::Dark);
    }

    #[test]
    fn each_version_keeps_its_own_wallpaper_until_one_for_both_is_chosen() {
        let picture = |name: &str, version| Wallpaper {
            theme: "air".into(),
            place: format!("air/{name}"),
            path: format!("/t/air/{name}").into(),
            title: String::new(),
            version,
        };
        let library = Library {
            wallpapers: vec![
                picture("light/sea.jpg", Some(Version::Light)),
                picture("dark/moon.jpg", Some(Version::Dark)),
                picture("dark/storm.jpg", Some(Version::Dark)),
                picture("own.png", None),
            ],
            ..Library::default()
        };
        let shown = |saved: &Saved, version| library.wallpaper_for("air", version, saved).unwrap().path.clone();
        let mut saved = Saved::default();
        assert_eq!(shown(&saved, Version::Light), PathBuf::from("/t/air/light/sea.jpg"));
        saved.remember(&library.wallpapers[2]);
        assert_eq!(shown(&saved, Version::Light), PathBuf::from("/t/air/light/sea.jpg"));
        assert_eq!(shown(&saved, Version::Dark), PathBuf::from("/t/air/dark/storm.jpg"));
        saved.remember(&library.wallpapers[3]);
        assert_eq!(shown(&saved, Version::Light), PathBuf::from("/t/air/own.png"));
        assert_eq!(shown(&saved, Version::Dark), PathBuf::from("/t/air/own.png"));
    }
}
