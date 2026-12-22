//! Icons by name, from the desktop's icon theme (freedesktop icon theme spec) and decoding.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

use super::{paths, settings::Ini};

const EXTENSIONS: [&str; 2] = ["svg", "png"];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Fixed,
    Scalable,
    Threshold,
}

struct Dir {
    path: String,
    size: u32,
    scale: u32,
    kind: Kind,
    min: u32,
    max: u32,
    threshold: u32,
}

impl Dir {
    fn matches(&self, size: u32) -> bool {
        self.scale == 1
            && match self.kind {
                Kind::Fixed => self.size == size,
                Kind::Scalable => (self.min..=self.max).contains(&size),
                Kind::Threshold => self.size.abs_diff(size) <= self.threshold,
            }
    }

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

struct Theme {
    name: String,
    dirs: Vec<Dir>,
    roots: Vec<PathBuf>,
}

/// A theme, those it inherits from, then hicolor.
type Chain = Arc<[Theme]>;

struct Known {
    name: Option<String>,
    chain: Option<(String, Chain)>,
}

static KNOWN: Mutex<Known> = Mutex::new(Known { name: None, chain: None });
static ANSWERED: Condvar = Condvar::new();

fn bases() -> Vec<PathBuf> {
    let mut bases = vec![paths::home().join(".icons")];
    bases.extend(paths::data_dirs().into_iter().map(|d| d.join("icons")));
    bases
}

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

fn toolkit_theme() -> String {
    let config = paths::config_home();
    [("gtk-4.0/settings.ini", "Settings", "gtk-icon-theme-name"), ("gtk-3.0/settings.ini", "Settings", "gtk-icon-theme-name"), ("kdeglobals", "Icons", "Theme")]
        .into_iter()
        .find_map(|(file, section, key)| {
            let text = std::fs::read_to_string(config.join(file)).ok()?;
            let val = Ini::read(&text).value(section, key).to_string();
            (!val.is_empty()).then_some(val)
        })
        .unwrap_or_default()
}

pub fn start() {
    let _ = slint::spawn_local(async {
        let name = desktop_theme().await;
        KNOWN.lock().unwrap().name = Some(name);
        ANSWERED.notify_all();
    });
}

fn read_theme(name: &str, bases: &[PathBuf]) -> Option<(Theme, Vec<String>)> {
    let roots: Vec<PathBuf> = bases.iter().map(|b| b.join(name)).filter(|r| r.is_dir()).collect();
    let text = roots.iter().find_map(|r| std::fs::read_to_string(r.join("index.theme")).ok())?;
    let ini = Ini::read(&text);
    ini.section("Icon Theme").next()?;
    let list = |key| ini.value("Icon Theme", key).split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect::<Vec<_>>();
    let mut names = list("Directories");
    names.extend(list("ScaledDirectories"));
    let dirs = names
        .into_iter()
        .filter_map(|path| {
            if ini.section(&path).next().is_none() || !roots.iter().any(|r| r.join(&path).is_dir()) {
                return None;
            }
            let num = |key, default| ini.value(&path, key).parse().unwrap_or(default);
            let size = num("Size", 0);
            let kind = match ini.value(&path, "Type") {
                "Fixed" => Kind::Fixed,
                "Scalable" => Kind::Scalable,
                _ => Kind::Threshold,
            };
            Some(Dir { size, scale: num("Scale", 1), kind, min: num("MinSize", size), max: num("MaxSize", size), threshold: num("Threshold", 2), path })
        })
        .collect();
    Some((Theme { name: name.to_string(), dirs, roots }, list("Inherits")))
}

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
    themes.into()
}

fn current() -> Chain {
    let name = {
        let mut known = KNOWN.lock().unwrap();
        if known.name.is_none() && std::thread::current().name() != Some("main") {
            known = ANSWERED.wait_timeout_while(known, Duration::from_secs(1), |k| k.name.is_none()).unwrap().0;
        }
        match (&known.name, &known.chain) {
            (Some(n), Some((made_for, c))) if made_for == n => return c.clone(),
            (Some(n), _) => Some(n.clone()),
            (None, Some((_, c))) => return c.clone(),
            (None, None) => None,
        }
    };
    // Perform directory/INI I/O without holding KNOWN so the UI thread never blocks.
    let name = name.unwrap_or_else(toolkit_theme);
    let made = chain(&name);
    let mut known = KNOWN.lock().unwrap();
    if let Some((made_for, c)) = &known.chain
        && *made_for == name
    {
        return c.clone();
    }
    known.chain = Some((name, made.clone()));
    made
}

fn find_in(theme: &Theme, roots: &[PathBuf], name: &str, size: u32) -> Option<PathBuf> {
    let (mut exact, mut nearest): (Option<PathBuf>, Option<(u32, PathBuf)>) = (None, None);
    for dir in &theme.dirs {
        let matches = dir.matches(size);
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
        let found = loose(extra).or_else(|| chain.iter().find_map(|t| find_in(t, &[extra.join(&t.name), extra.to_path_buf()], name, size)));
        if found.is_some() {
            return found;
        }
    }
    chain.iter().find_map(|t| find_in(t, &t.roots, name, size)).or_else(|| loose(Path::new("/usr/share/pixmaps")))
}

pub enum Decoded {
    Svg(PathBuf),
    Pixels(SharedPixelBuffer<Rgba8Pixel>),
}

impl Decoded {
    pub fn into_image(self) -> Option<Image> {
        match self {
            Self::Svg(path) => Image::load_from_path(&path).ok(),
            Self::Pixels(pixels) => Some(Image::from_rgba8(pixels)),
        }
    }
}

pub fn pixels(image: image::RgbaImage, max: u32) -> Decoded {
    let image = if image.width() > max || image.height() > max { image::DynamicImage::ImageRgba8(image).thumbnail(max, max).to_rgba8() } else { image };
    Decoded::Pixels(SharedPixelBuffer::clone_from_slice(image.as_raw(), image.width(), image.height()))
}

pub fn decode_file(path: &Path, max: u32) -> Option<Decoded> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz")) {
        return Some(Decoded::Svg(path.to_path_buf()));
    }
    Some(pixels(image::open(path).ok()?.into_rgba8(), max))
}

/// Finds an icon and decodes it, at most `max` pixels wide and high; slow, for a thread.
pub fn load(name: &str, size: u32, extra: Option<&Path>, max: u32) -> Option<Decoded> {
    decode_file(&find(name, size, extra)?, max)
}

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
