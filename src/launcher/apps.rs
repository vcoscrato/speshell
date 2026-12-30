//! Index applications once for the whole shell, rank launcher results, and keep decoded
//! pictures in small caches.

use std::{
    borrow::Borrow,
    cell::RefCell,
    collections::{HashMap, HashSet},
    hash::Hash,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    rc::Rc,
    time::SystemTime,
};

use super::search::ResultRow;
use crate::LauncherScope as Scope;
use crate::core::{Task, desktop, files, launch, paths, watch};

pub const ICON_PX: u32 = 72;

#[derive(Clone)]
pub struct App {
    pub id: String,
    pub name: String,
    pub subtitle: String,
    pub icon: String,
    pub wm_class: String,
    exec: String,
    terminal: bool,
    /// A terminal emulator, where Ctrl+Shift+V pastes.
    pub terminal_emulator: bool,
    path: String,
    /// The id and name lowercased, as `match_entry` compares them.
    id_lower: String,
    name_lower: String,
    terms: Terms,
}

/// A map that keeps the `CAP` entries used last.
pub(crate) struct Lru<K, V, const CAP: usize> {
    map: HashMap<K, (V, u64)>,
    clock: u64,
}

impl<K, V, const CAP: usize> Default for Lru<K, V, CAP> {
    fn default() -> Self {
        Self { map: HashMap::new(), clock: 0 }
    }
}

impl<K: Hash + Eq, V, const CAP: usize> Lru<K, V, CAP> {
    pub fn get<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        self.clock += 1;
        let clock = self.clock;
        self.map.get_mut(key).map(|(value, used)| {
            *used = clock;
            &*value
        })
    }

    pub fn insert(&mut self, key: K, value: V) {
        if self.map.len() >= CAP
            && !self.map.contains_key(&key)
            && let Some(oldest) = self.map.values().map(|(_, used)| *used).min()
        {
            self.map.retain(|_, (_, used)| *used != oldest);
        }
        self.clock += 1;
        self.map.insert(key, (value, self.clock));
    }

    pub fn clear(&mut self) {
        self.map.clear();
    }
}

pub(super) fn lower(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

pub(super) fn words(text: &str) -> Vec<String> {
    lower(text).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

fn initials(name: &str) -> String {
    let mut spaced = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if prev_lower && c.is_uppercase() {
            spaced.push(' ');
        }
        prev_lower = c.is_lowercase();
        spaced.push(c);
    }
    words(&spaced).iter().filter_map(|w| w.chars().next()).collect()
}

fn subsequence_spread(text: &str, word: &str) -> Option<i32> {
    let mut chars = text.chars();
    let mut needle = word.chars();
    let first = needle.next()?;
    chars.find(|&c| c == first)?;
    needle.try_fold(0, |gaps, ch| Some(gaps + chars.position(|c| c == ch)? as i32))
}

fn word_starts(text: &str) -> impl Iterator<Item = usize> {
    let mut inside = false;
    text.char_indices().filter_map(move |(at, c)| (!std::mem::replace(&mut inside, c.is_alphanumeric()) && inside).then_some(at))
}

/// Whether each of the words begins one in `text`, which is `lower`.
pub(super) fn begins_each(text: &str, words: &[String]) -> bool {
    words.iter().all(|word| word_starts(text).any(|start| text[start..].starts_with(word.as_str())))
}

fn find(hay: &str, needle: &str) -> Option<usize> {
    hay.find(needle).map(|b| hay[..b].chars().count())
}

#[derive(Clone)]
struct Terms {
    name: String,
    generic: String,
    initials: String,
    search: String,
}

impl Terms {
    fn new(name: &str, generic: &str, search: &str) -> Self {
        Self { name: lower(name), generic: lower(generic), initials: initials(name), search: lower(search) }
    }

    /// How far these words are from it, -1 if they aren't in it. A `loose` one may have letters missing.
    fn score(&self, words: &[String], loose: bool) -> i32 {
        if words.is_empty() {
            return 1000;
        }
        let mut total = 0;
        for word in words {
            let len = word.chars().count();
            let s = if self.name == *word {
                0
            } else if self.name.starts_with(word.as_str()) {
                5 + self.name.chars().count() as i32
            } else if let Some(i) = find(&self.name, word) {
                30 + i as i32
            } else if len >= 2 && self.initials.starts_with(word.as_str()) {
                60 + self.initials.chars().count() as i32
            } else if let Some(i) = find(&self.generic, word) {
                80 + i as i32
            } else if let Some(i) = find(&self.search, word) {
                140 + i as i32
            } else if loose
                && len >= 3
                && let Some(spread) = subsequence_spread(&self.name, word)
            {
                400 + spread
            } else {
                return -1;
            };
            total += s;
        }
        total
    }
}

/// A result besides the apps: its section and row, and what finds and ranks it.
pub(super) struct Extra {
    pub scope: Scope,
    pub row: ResultRow,
    id: String,
    bonus: f64,
    terms: Terms,
    found: Found,
}

/// What it takes to find something.
#[derive(Clone, Copy)]
pub(super) enum Found {
    Easily,
    /// After the apps and windows that match as well, and never by a letter or two or with some missing: an Enter
    /// too soon isn't to put the computer to sleep.
    Asked,
    /// After all that is found by its name or a keyword, by the words that begin in it. Nearly any letters are
    /// somewhere in a long text.
    Written,
}

/// The least letters that find what the shell does or what someone wrote.
pub(super) const ENOUGH: usize = 3;

pub(super) fn letters(words: &[String]) -> usize {
    words.iter().map(|w| w.chars().count()).sum()
}

impl Extra {
    pub fn new(scope: Scope, row: ResultRow, id: String, title: &str, detail: &str, keywords: &str, bonus: f64) -> Self {
        let searchable = format!("{title} {detail} {keywords}");
        Self { scope, row, id, bonus, terms: Terms::new(title, detail, &searchable), found: Found::Easily }
    }

    pub fn when(self, found: Found) -> Self {
        Self { found, ..self }
    }

    fn score(&self, words: &[String]) -> i32 {
        match self.found {
            Found::Easily => self.terms.score(words, true),
            _ if letters(words) < ENOUGH => -1,
            Found::Asked => match self.terms.score(words, false) {
                -1 => -1,
                score => score + 20,
            },
            Found::Written if begins_each(&self.terms.search, words) => 300,
            Found::Written => -1,
        }
    }

    /// Whether its text holds every word, as a search through content wants.
    pub fn contains(&self, words: &[String]) -> bool {
        words.iter().all(|w| self.terms.search.contains(w.as_str()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    App(usize),
    Extra(usize),
}

impl App {
    pub fn launch(&self) {
        let argv = desktop::exec_argv(&self.exec);
        if argv.is_empty() {
            return;
        }
        let dir = Some(self.path.as_str()).filter(|p| !p.is_empty());
        if self.terminal {
            launch::in_terminal(&self.id, &argv, dir);
        } else {
            launch::run(&self.id, &argv, dir);
        }
    }
}

fn desktop() -> String {
    std::env::var("XDG_CURRENT_DESKTOP").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| crate::core::compositor::desktop_name().into())
}

type Directories = HashMap<(u64, u64), PathBuf>;

fn scan(dir: &Path, prefix: &str, desktop: &str, depth: u8, visited: &mut Directories, seen: &mut HashSet<String>, out: &mut Vec<App>) {
    if depth >= 8 {
        return;
    }
    let Ok(meta) = std::fs::metadata(dir) else { return };
    if !meta.is_dir() || visited.contains_key(&(meta.dev(), meta.ino())) {
        return;
    }
    visited.insert((meta.dev(), meta.ino()), dir.to_owned());
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if std::fs::metadata(&path).is_ok_and(|m| m.is_dir()) {
            scan(&path, &format!("{prefix}{name}-"), desktop, depth + 1, visited, seen, out);
        } else if let Some(stem) = name.strip_suffix(".desktop") {
            let id = format!("{prefix}{stem}");
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(app) = parse(&path, id, desktop) {
                out.push(app);
            }
        }
    }
}

fn parse(path: &Path, id: String, desktop: &str) -> Option<App> {
    let text = std::fs::read_to_string(path).ok()?;
    let f = desktop::fields(&text);
    if f.get("Type").copied() != Some("Application") || f.get("NoDisplay") == Some(&"true") || f.get("Hidden") == Some(&"true") {
        return None;
    }
    let matches_desktop = |list: &&str| desktop.split(':').filter(|d| !d.is_empty()).any(|d| list.split(';').any(|name| name == d));
    if f.get("OnlyShowIn").is_some_and(|list| !matches_desktop(list)) || f.get("NotShowIn").is_some_and(matches_desktop) {
        return None;
    }
    if let Some(try_exec) = f.get("TryExec").copied().filter(|t| !t.is_empty())
        && !launch::has_command(try_exec)
    {
        return None;
    }
    let exec = f.get("Exec").copied().filter(|e| !e.is_empty())?.to_string();
    let name = f.get("Name")?.to_string();
    let generic = f.get("GenericName").unwrap_or(&"").to_string();
    let comment = f.get("Comment").unwrap_or(&"").to_string();
    let searchable = [name.as_str(), &generic, &comment, &id, f.get("Categories").unwrap_or(&""), f.get("Keywords").unwrap_or(&"")].join(" ").replace(';', " ");
    Some(App {
        subtitle: if !generic.is_empty() {
            generic.clone()
        } else if !comment.is_empty() {
            comment
        } else {
            id.clone()
        },
        icon: f.get("Icon").unwrap_or(&"").to_string(),
        wm_class: f.get("StartupWMClass").unwrap_or(&"").to_string(),
        exec,
        terminal: f.get("Terminal") == Some(&"true"),
        terminal_emulator: f.get("Categories").is_some_and(|c| c.split(';').any(|c| c == "TerminalEmulator")),
        path: f.get("Path").unwrap_or(&"").to_string(),
        terms: Terms::new(&name, &generic, &searchable),
        id_lower: id.to_lowercase(),
        name_lower: name.to_lowercase(),
        id,
        name,
    })
}

/// When each applications directory last changed.
type Stamp = Vec<(PathBuf, Option<SystemTime>)>;

fn stamp() -> Stamp {
    paths::data_dirs()
        .into_iter()
        .map(|d| {
            let p = d.join("applications");
            let mtime = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
            (p, mtime)
        })
        .collect()
}

fn load() -> (Vec<App>, Directories) {
    let (mut seen, mut visited, desktop, mut apps) = (HashSet::new(), Directories::new(), desktop(), Vec::new());
    for dir in paths::data_dirs() {
        scan(&dir.join("applications"), "", &desktop, 0, &mut visited, &mut seen, &mut apps);
    }
    (apps, visited)
}

#[derive(Default)]
struct Index {
    stamp: Option<Stamp>,
    apps: Rc<Vec<App>>,
    _watches: Vec<Task>,
}

thread_local! {
    static INDEX: RefCell<Index> = RefCell::default();
}

fn keep(stamp: Stamp, (apps, dirs): (Vec<App>, Directories)) -> Rc<Vec<App>> {
    // Editing a file in place or adding one in a subdirectory leaves the root mtime alone.
    let watches = dirs.values().filter_map(|dir| watch::matching_task(dir, |_| true, || INDEX.with_borrow_mut(|i| i.stamp = None))).collect();
    let apps = Rc::new(apps);
    INDEX.set(Index { stamp: Some(stamp), apps: apps.clone(), _watches: watches });
    apps
}

/// The installed applications, read again once an applications directory changed.
pub fn index() -> Rc<Vec<App>> {
    let now = stamp();
    match INDEX.with_borrow(|i| (i.stamp.as_ref() == Some(&now)).then(|| i.apps.clone())) {
        Some(apps) => apps,
        None => keep(now, load()),
    }
}

/// `index`, looking at the disk off the loop.
pub async fn current() -> Rc<Vec<App>> {
    let (known, apps) = INDEX.with_borrow(|i| (i.stamp.clone(), i.apps.clone()));
    let fresh = blocking::unblock(move || {
        let now = stamp();
        (known.as_ref() != Some(&now)).then(|| (now, load()))
    })
    .await;
    match fresh {
        Some((now, fresh)) => keep(now, fresh),
        None => apps,
    }
}

/// The application a window, tray item or notification names by id, class or name.
pub fn match_entry(apps: &[App], name: &str) -> Option<usize> {
    let id = name.trim().trim_end_matches(".desktop");
    if id.is_empty() {
        return None;
    }
    let lowered = id.to_lowercase();
    let suffix = format!(".{lowered}");
    apps.iter()
        .position(|a| a.id.eq_ignore_ascii_case(id))
        .or_else(|| apps.iter().position(|a| a.id_lower.ends_with(&suffix)))
        .or_else(|| apps.iter().position(|a| a.wm_class.eq_ignore_ascii_case(id)))
        .or_else(|| apps.iter().position(|a| a.name_lower == lowered))
}

pub fn usage() -> HashMap<String, f64> {
    std::fs::read_to_string(paths::data_dir().join("launcher-usage.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.as_object().cloned())
        .map(|o| o.into_iter().map(|(k, v)| (k, v["count"].as_f64().unwrap_or(0.0).max(0.0))).collect())
        .unwrap_or_default()
}

pub fn record_launch(app_id: &str) -> HashMap<String, f64> {
    let mut map = usage();
    if app_id.is_empty() {
        return map;
    }
    *map.entry(app_id.to_string()).or_insert(0.0) += 1.0;
    let obj: serde_json::Map<String, serde_json::Value> = map.iter().map(|(k, &v)| (k.clone(), serde_json::json!({ "count": v as u64 }))).collect();
    let path = paths::data_dir().join("launcher-usage.json");
    if let Err(e) = files::write_atomic(&path, serde_json::Value::Object(obj).to_string()) {
        eprintln!("speshell: could not save {}: {e}", path.display());
    }
    map
}

pub(super) fn search_with_extras(
    apps: &[App],
    extras: &[Extra],
    query: &str,
    usage: &HashMap<String, f64>,
    limit: usize,
    include: impl Fn(Scope) -> bool,
) -> Vec<Hit> {
    let words = words(query);
    let cap = if words.is_empty() { 320.0 } else { 25.0 };
    let mut matches: Vec<(f64, f64, i32, Hit)> = Vec::new();
    let mut push = |id: &str, score: i32, bonus: f64, hit: Hit| {
        if score < 0 {
            return;
        }
        let launches = usage.get(id).copied().unwrap_or(0.0);
        let boost = if launches > 0.0 { ((launches + 1.0).ln() * 90.0).min(cap) } else { 0.0 };
        matches.push((score as f64 - boost - bonus, launches, score, hit));
    };
    for (i, app) in apps.iter().enumerate() {
        push(&app.id, app.terms.score(&words, true), 0.0, Hit::App(i));
    }
    for (i, extra) in extras.iter().enumerate() {
        if include(extra.scope) {
            push(&extra.id, extra.score(&words), extra.bonus, Hit::Extra(i));
        }
    }
    let name_of = |hit: Hit| match hit {
        Hit::App(i) => apps[i].terms.name.as_str(),
        Hit::Extra(i) => extras[i].terms.name.as_str(),
    };
    matches.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.total_cmp(&a.1)).then(a.2.cmp(&b.2)).then_with(|| name_of(a.3).cmp(name_of(b.3))));
    matches.into_iter().take(limit).map(|m| m.3).collect()
}

#[cfg(test)]
mod tests {
    use super::super::search::{Action, row};
    use super::*;
    use std::fs;

    #[test]
    fn respects_desktop_lists_try_exec_and_user_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("editor.desktop");
        let entry = "[Desktop Entry]\nType=Application\nName=Editor\nExec=edit\n";
        fs::write(&file, format!("{entry}OnlyShowIn=GNOME;Hyprland;")).unwrap();
        assert!(parse(&file, "editor".into(), "sway").is_none());
        assert!(parse(&file, "editor".into(), "GNOME:GNOME-Classic").is_some());
        fs::write(&file, format!("{entry}NotShowIn=GNOME;")).unwrap();
        assert!(parse(&file, "editor".into(), "GNOME:GNOME-Classic").is_none());
        assert!(parse(&file, "editor".into(), "").is_some());
        fs::write(&file, format!("{entry}TryExec=/nonexistent/speshell-test-bin\n")).unwrap();
        assert!(parse(&file, "editor".into(), "").is_none());
        fs::write(&file, "[Desktop Entry]\nType=Application\nName=NoExec\n").unwrap();
        assert!(parse(&file, "noexec".into(), "").is_none());

        let user = tempfile::tempdir().unwrap();
        fs::write(user.path().join("editor.desktop"), "[Desktop Entry]\nHidden=true\n").unwrap();
        let (mut seen, mut visited, mut apps) = (HashSet::new(), Directories::new(), Vec::new());
        scan(user.path(), "", "sway", 0, &mut visited, &mut seen, &mut apps);
        scan(dir.path(), "", "sway", 0, &mut visited, &mut seen, &mut apps);
        assert!(apps.is_empty());
    }

    #[test]
    fn tracks_nested_application_directories_once() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("vendor");
        fs::create_dir(&nested).unwrap();
        std::os::unix::fs::symlink(dir.path(), nested.join("loop")).unwrap();
        fs::write(nested.join("edit.desktop"), "[Desktop Entry]\nType=Application\nName=Editor\nExec=edit\n").unwrap();
        let (mut dirs, mut apps) = (Directories::new(), Vec::new());
        scan(dir.path(), "", "sway", 0, &mut dirs, &mut HashSet::new(), &mut apps);
        assert_eq!(dirs.len(), 2);
        assert!(dirs.values().any(|path| path == &nested));
        assert_eq!(apps[0].id, "vendor-edit");
    }

    #[test]
    fn search_preserves_unicode_and_ranks_matching_results() {
        let entries = ["Café", "東京"].map(|name| {
            let row = row(name, "", "", "", Action::NewTimer);
            Extra::new(Scope::Tools, row, name.into(), name, "", "", 0.0)
        });
        let search = |query| search_with_extras(&[], &entries, query, &HashMap::new(), 10, |_| true);
        assert_eq!(search("cafe"), [Hit::Extra(0)]);
        assert_eq!(search("東京"), [Hit::Extra(1)]);
        assert!(search("京都").is_empty());
        assert_eq!(subsequence_spread("visual studio", "vsd"), Some(8));
        assert_eq!(subsequence_spread("editor", "tex"), None);
    }
}
