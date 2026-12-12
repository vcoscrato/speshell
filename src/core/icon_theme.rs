//! Icons by name, from the icon theme the desktop is set to, as the freedesktop icon theme spec
//! finds them: in that theme, the themes it inherits, hicolor, then the loose pixmaps; and the
//! decoding of what is found. The tray, the launcher and the notifications all look here.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

use super::paths;

/// What an icon file can be: Slint and image read these.
const EXTENSIONS: [&str; 2] = ["svg", "png"];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Fixed,
    Scalable,
    Threshold,
}

/// One of a theme's directories, as its index.theme describes it.
struct Dir {
    /// Where it is, relative to the theme's folder.
    path: String,
    size: u32,
    scale: u32,
    kind: Kind,
    min: u32,
    max: u32,
    threshold: u32,
}

impl Dir {
    /// DirectoryMatchesSize.
    fn matches(&self, size: u32) -> bool {
        self.scale == 1
            && match self.kind {
                Kind::Fixed => self.size == size,
                Kind::Scalable => (self.min..=self.max).contains(&size),
                Kind::Threshold => self.size.abs_diff(size) <= self.threshold,
            }
    }

    /// DirectorySizeDistance.
    fn distance(&self, size: u32) -> u32 {
        let (low, high) = match self.kind {
            Kind::Fixed => (self.size, self.size),
            Kind::Scalable => (self.min, self.max),
            Kind::Threshold => (self.size.saturating_sub(self.threshold), self.size + self.threshold),
        };
        let (low, high) = (low * self.scale, high * self.scale);
        if size < low { low - size } else { size.saturating_sub(high) }
    }
}

/// A theme: its name, its directories, and the folders it is in.
struct Theme {
    name: String,
    dirs: Vec<Dir>,
    roots: Vec<PathBuf>,
}

/// The themes to look in, in order: the desktop's, what it inherits, and hicolor.
struct Chain {
    themes: Vec<Theme>,
}

struct Known {
    /// The desktop's theme, once asked ("" for none); None until it has answered.
    name: Option<String>,
    /// The chain last made, and the theme it was made for.
    chain: Option<(String, Arc<Chain>)>,
}

static KNOWN: Mutex<Known> = Mutex::new(Known { name: None, chain: None });
static ANSWERED: Condvar = Condvar::new();

/// The folders icon themes are in: ~/.icons, then XDG_DATA_HOME's and each XDG_DATA_DIRS's.
fn bases() -> Vec<PathBuf> {
    let mut bases = vec![paths::home().join(".icons")];
    bases.extend(paths::data_dirs().into_iter().map(|d| d.join("icons")));
    bases
}

/// The icon theme the desktop is set to: GNOME's setting (which GTK and the portal follow),
/// else GTK's settings.ini, else KDE's; "" for none.
async fn desktop_theme() -> String {
    if super::launch::has_command("gsettings") {
        let asked = super::command("gsettings").args(["get", "org.gnome.desktop.interface", "icon-theme"]).stderr(std::process::Stdio::null()).output();
        if let Some(Ok(out)) = super::within(Duration::from_secs(2), asked).await {
            let name = String::from_utf8_lossy(&out.stdout).trim().trim_matches('\'').to_string();
            if out.status.success() && !name.is_empty() {
                return name;
            }
        }
    }
    toolkit_theme()
}

/// The icon theme GTK's settings.ini names, else KDE's kdeglobals; "" for none.
fn toolkit_theme() -> String {
    let config = paths::config_home();
    let setting = |file: &str, section: &str, key: &str| {
        let text = std::fs::read_to_string(config.join(file)).ok()?;
        let mut inside = false;
        text.lines().map(str::trim).find_map(|line| {
            if line.starts_with('[') {
                inside = line == section;
                return None;
            }
            let (k, v) = line.split_once('=')?;
            (inside && k.trim() == key).then(|| v.trim().to_string()).filter(|v| !v.is_empty())
        })
    };
    setting("gtk-4.0/settings.ini", "[Settings]", "gtk-icon-theme-name")
        .or_else(|| setting("gtk-3.0/settings.ini", "[Settings]", "gtk-icon-theme-name"))
        .or_else(|| setting("kdeglobals", "[Icons]", "Theme"))
        .unwrap_or_default()
}

/// Asks the desktop for its icon theme, on the loop.
pub fn start() {
    let _ = slint::spawn_local(async {
        let name = desktop_theme().await;
        KNOWN.lock().unwrap().name = Some(name);
        ANSWERED.notify_all();
    });
}

/// Reads theme `name`'s index.theme from the first folder that has it.
fn read_theme(name: &str, bases: &[PathBuf]) -> Option<(Theme, Vec<String>)> {
    let roots: Vec<PathBuf> = bases.iter().map(|b| b.join(name)).filter(|r| r.is_dir()).collect();
    let text = roots.iter().find_map(|r| std::fs::read_to_string(r.join("index.theme")).ok())?;
    let mut sections: HashMap<&str, HashMap<&str, &str>> = HashMap::new();
    let mut section = "";
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name;
        } else if let Some((k, v)) = line.split_once('=') {
            sections.entry(section).or_default().insert(k.trim(), v.trim());
        }
    }
    let head = sections.get("Icon Theme")?;
    let list = |key| head.get(key).map(|v| v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()).unwrap_or_else(Vec::new);
    let mut names: Vec<String> = list("Directories");
    names.extend(list("ScaledDirectories"));
    let dirs = names
        .into_iter()
        .filter_map(|path| {
            let s = sections.get(path.as_str())?;
            let num = |key, default| s.get(key).and_then(|v| v.parse().ok()).unwrap_or(default);
            let size = num("Size", 0);
            let kind = match s.get("Type").copied() {
                Some("Fixed") => Kind::Fixed,
                Some("Scalable") => Kind::Scalable,
                _ => Kind::Threshold,
            };
            // Only the directories some folder has.
            roots.iter().any(|r| r.join(&path).is_dir()).then(|| Dir {
                size,
                scale: num("Scale", 1),
                kind,
                min: num("MinSize", size),
                max: num("MaxSize", size),
                threshold: num("Threshold", 2),
                path,
            })
        })
        .collect();
    Some((Theme { name: name.to_string(), dirs, roots }, list("Inherits")))
}

/// The theme `name`, what it inherits (depth first, each once), and hicolor last.
fn chain(name: &str) -> Chain {
    let bases = bases();
    let mut themes = Vec::new();
    let mut seen = vec!["hicolor".to_string()];
    let mut todo = vec![name.to_string()];
    while let Some(name) = todo.pop() {
        if name.is_empty() || seen.contains(&name) {
            continue;
        }
        seen.push(name.clone());
        if let Some((theme, inherits)) = read_theme(&name, &bases) {
            themes.push(theme);
            todo.extend(inherits.into_iter().rev());
        }
    }
    themes.extend(read_theme("hicolor", &bases).map(|(theme, _)| theme));
    Chain { themes }
}

/// The chain for the desktop's theme. A thread waits a little for the desktop's answer at
/// start; the loop never waits, and makes do with GTK's and KDE's files until it comes.
fn current() -> Arc<Chain> {
    let mut known = KNOWN.lock().unwrap();
    if known.name.is_none() && std::thread::current().name() != Some("main") {
        known = ANSWERED.wait_timeout_while(known, Duration::from_secs(1), |k| k.name.is_none()).unwrap().0;
    }
    let name = match (&known.name, &known.chain) {
        (Some(name), _) => name.clone(),
        (None, Some((_, chain))) => return chain.clone(),
        (None, None) => toolkit_theme(),
    };
    if let Some((made_for, chain)) = &known.chain
        && *made_for == name
    {
        return chain.clone();
    }
    let made = Arc::new(chain(&name));
    known.chain = Some((name, made.clone()));
    made
}

/// Looks for `name` in `theme`'s directories under `roots`: one at `size`, an SVG first, as it
/// draws sharp at any scale; else the nearest size.
fn find_in(theme: &Theme, roots: &[PathBuf], name: &str, size: u32) -> Option<PathBuf> {
    let (mut exact, mut nearest): (Option<PathBuf>, Option<(u32, PathBuf)>) = (None, None);
    for dir in &theme.dirs {
        let matches = dir.matches(size);
        // Once one at the size is found, only a scalable one at the size can do better.
        if exact.is_some() && !(matches && dir.kind == Kind::Scalable) {
            continue;
        }
        let distance = dir.distance(size);
        if !matches && nearest.as_ref().is_some_and(|(d, _)| *d <= distance) {
            continue;
        }
        let Some(file) = roots.iter().flat_map(|r| EXTENSIONS.map(|e| r.join(&dir.path).join(format!("{name}.{e}")))).find(|p| p.is_file()) else { continue };
        match matches {
            true if dir.kind == Kind::Scalable => return Some(file),
            true => exact = Some(file),
            false => nearest = Some((distance, file)),
        }
    }
    exact.or(nearest.map(|(_, file)| file))
}

/// The file of icon `name` at about `size` pixels: a path as it is; else from the desktop's
/// icon theme. `extra` is a folder its app adds to the search, as a tray item's
/// IconThemePath: its loose files first, then the themes' layout inside it.
pub fn find(name: &str, size: u32, extra: Option<&Path>) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    if name.starts_with('/') {
        return Some(PathBuf::from(name)).filter(|p| p.is_file());
    }
    let loose = |dir: &Path| EXTENSIONS.map(|e| dir.join(format!("{name}.{e}"))).into_iter().find(|p| p.is_file());
    let chain = current();
    if let Some(extra) = extra.filter(|e| !e.as_os_str().is_empty()) {
        let found = loose(extra).or_else(|| chain.themes.iter().find_map(|t| find_in(t, &[extra.join(&t.name), extra.to_path_buf()], name, size)));
        if found.is_some() {
            return found;
        }
    }
    chain.themes.iter().find_map(|t| find_in(t, &t.roots, name, size)).or_else(|| loose(Path::new("/usr/share/pixmaps")))
}

/// An icon read from its file, ready to show.
pub enum Decoded {
    /// Drawn by Slint at whatever size it shows.
    Svg(PathBuf),
    Pixels(SharedPixelBuffer<Rgba8Pixel>),
}

impl Decoded {
    /// The image, made on the loop.
    pub fn into_image(self) -> Option<Image> {
        match self {
            Self::Svg(path) => Image::load_from_path(&path).ok(),
            Self::Pixels(pixels) => Some(Image::from_rgba8(pixels)),
        }
    }
}

/// Pixels no larger than `max` on a side.
pub fn pixels(image: image::RgbaImage, max: u32) -> Decoded {
    let image = if image.width() > max || image.height() > max { image::DynamicImage::ImageRgba8(image).thumbnail(max, max).to_rgba8() } else { image };
    Decoded::Pixels(SharedPixelBuffer::clone_from_slice(image.as_raw(), image.width(), image.height()))
}

/// Reads an icon file, off the loop: an SVG as it is, else its pixels no larger than `max`.
pub fn decode_file(path: &Path, max: u32) -> Option<Decoded> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz")) {
        return Some(Decoded::Svg(path.to_path_buf()));
    }
    Some(pixels(image::open(path).ok()?.into_rgba8(), max))
}

/// Reads an icon from its encoded bytes (a PNG an app sends), no larger than `max`.
pub fn decode_bytes(raw: &[u8], max: u32) -> Option<Decoded> {
    Some(pixels(image::load_from_memory(raw).ok()?.into_rgba8(), max))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_and_measures_directories() {
        let dir = |kind, size, min, max| Dir { path: String::new(), size, scale: 1, kind, min, max, threshold: 2 };
        assert!(dir(Kind::Fixed, 48, 48, 48).matches(48) && !dir(Kind::Fixed, 48, 48, 48).matches(32));
        assert!(dir(Kind::Scalable, 64, 16, 256).matches(48) && dir(Kind::Scalable, 64, 16, 256).distance(8) == 8);
        assert!(dir(Kind::Threshold, 24, 24, 24).matches(22) && dir(Kind::Threshold, 24, 24, 24).distance(32) == 6);
        assert_eq!(dir(Kind::Fixed, 16, 16, 16).distance(24), 8);
    }
}
