//! Index desktop entries, rank search results and launch apps in their own systemd scopes.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use crate::core::{files, launch, paths};

/// The size an app's icon is looked up at.
pub const ICON_PX: u32 = 48;

pub struct App {
    pub id: String,
    pub name: String,
    pub subtitle: String,
    pub icon: String,
    /// StartupWMClass: the window class its windows have, where it isn't its id.
    pub wm_class: String,
    exec: String,
    terminal: bool,
    /// The working directory, "" for the shell's.
    path: String,
    terms: Terms,
}

fn lower(text: &str) -> String {
    // Fold common Latin accents before matching.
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

fn words(text: &str) -> Vec<String> {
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

/// Count the gaps in a fuzzy match without allocating a copy of the name.
fn subsequence_spread(text: &str, word: &str) -> Option<i32> {
    let mut chars = text.chars();
    let mut needle = word.chars();
    let first = needle.next()?;
    chars.find(|&c| c == first)?;
    needle.try_fold(0, |gaps, ch| Some(gaps + chars.position(|c| c == ch)? as i32))
}

fn find(hay: &str, needle: &str) -> Option<usize> {
    hay.find(needle).map(|b| hay[..b].chars().count())
}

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

    fn score(&self, words: &[String]) -> i32 {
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
            } else if len >= 3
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

/// Non-app item (open window, hidden tray app, built-in command) ranked alongside apps
/// when a non-empty query is typed.
pub(super) struct Extra<T> {
    pub item: T,
    id: String,
    bonus: f64,
    terms: Terms,
}

impl<T> Extra<T> {
    pub fn new(item: T, id: String, title: &str, detail: &str, keywords: &str, bonus: f64) -> Self {
        let searchable = format!("{title} {detail} {keywords}");
        Self { item, id, bonus, terms: Terms::new(title, detail, &searchable) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    App(usize),
    Extra(usize),
}

impl App {
    /// Use the configured terminal for terminal applications.
    pub fn launch(&self) {
        let mut argv = exec_argv(&self.exec);
        if argv.is_empty() {
            return;
        }
        if self.terminal {
            argv.insert(0, paths::shell_dir().join("core/terminal.sh").to_string_lossy().into_owned());
        }
        launch::run(&self.id, &argv, Some(self.path.as_str()).filter(|p| !p.is_empty()));
    }
}

/// Exec's argv with field codes dropped, quoting per the desktop entry spec.
fn exec_argv(exec: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = exec.chars();
    let mut has = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                has = true;
            }
            '\\' if quoted => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            ' ' | '\t' if !quoted => {
                if has || !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            '%' => {
                if let Some('%') = chars.next() {
                    cur.push('%')
                }
            }
            c => cur.push(c),
        }
    }
    if has || !cur.is_empty() {
        args.push(cur);
    }
    args.into_iter().filter(|a| !a.is_empty()).collect()
}

fn desktop() -> String {
    std::env::var("XDG_CURRENT_DESKTOP")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| if crate::core::hyprland::running() { "Hyprland".into() } else { String::new() })
}

fn scan(dir: &Path, prefix: &str, desktop: &str, seen: &mut HashSet<String>, out: &mut Vec<App>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            scan(&path, &format!("{prefix}{name}-"), desktop, seen, out);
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
    let mut in_entry = false;
    let mut f: HashMap<&str, &str> = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if in_entry && let Some((k, v)) = line.split_once('=') {
            f.entry(k.trim()).or_insert(v.trim());
        }
    }
    if f.get("Type").copied() != Some("Application") || f.get("NoDisplay") == Some(&"true") || f.get("Hidden") == Some(&"true") {
        return None;
    }
    let matches_desktop = |list: &&str| desktop.split(':').filter(|d| !d.is_empty()).any(|d| list.split(';').any(|name| name == d));
    if f.get("OnlyShowIn").is_some_and(|list| !matches_desktop(list)) || f.get("NotShowIn").is_some_and(matches_desktop) {
        return None;
    }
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
        exec: f.get("Exec").unwrap_or(&"").to_string(),
        terminal: f.get("Terminal") == Some(&"true"),
        path: f.get("Path").unwrap_or(&"").to_string(),
        terms: Terms::new(&name, &generic, &searchable),
        id,
        name,
    })
}

pub fn load() -> Vec<App> {
    let mut seen = HashSet::new();
    let desktop = desktop();
    let mut apps = Vec::new();
    for dir in paths::data_dirs() {
        scan(&dir.join("applications"), "", &desktop, &mut seen, &mut apps);
    }
    apps
}

/// Resolve an application off the UI thread. Try the exact desktop ID first.
pub fn entry_for(name: &str) -> Option<App> {
    let id = name.trim().trim_end_matches(".desktop");
    if id.is_empty() || id.contains('/') {
        return None;
    }
    if let Some(path) = paths::data_dirs().iter().map(|d| d.join("applications").join(format!("{id}.desktop"))).find(|p| p.is_file()) {
        return parse(&path, id.to_owned(), &desktop());
    }
    let mut apps = load();
    let index = match_entry(&apps, id)?;
    Some(apps.swap_remove(index))
}

/// Prefer exact IDs to namespaced IDs, window classes and display names.
pub fn match_entry(apps: &[App], name: &str) -> Option<usize> {
    let id = name.trim().trim_end_matches(".desktop");
    if id.is_empty() {
        return None;
    }
    let display_name = id.to_lowercase();
    let suffix = format!(".{display_name}");
    apps.iter()
        .position(|a| a.id.eq_ignore_ascii_case(id))
        .or_else(|| apps.iter().position(|a| a.id.to_lowercase().ends_with(&suffix)))
        .or_else(|| apps.iter().position(|a| a.wm_class.eq_ignore_ascii_case(id)))
        .or_else(|| apps.iter().position(|a| a.name.to_lowercase() == display_name))
}

pub fn usage() -> HashMap<String, f64> {
    std::fs::read_to_string(paths::data_dir().join("launcher-usage.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.as_object().cloned())
        .map(|o| o.into_iter().map(|(k, v)| (k, v["count"].as_f64().unwrap_or(0.0).max(0.0))).collect())
        .unwrap_or_default()
}

/// Increments `app_id`'s launch count in `launcher-usage.json` atomically.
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

/// Matching apps and non-app extras, best first. Extras only match non-empty queries.
pub(super) fn search_with_extras<T>(apps: &[App], extras: &[Extra<T>], query: &str, usage: &HashMap<String, f64>, limit: usize) -> Vec<Hit> {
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
        push(&app.id, app.terms.score(&words), 0.0, Hit::App(i));
    }
    if !words.is_empty() {
        for (i, extra) in extras.iter().enumerate() {
            push(&extra.id, extra.terms.score(&words), extra.bonus, Hit::Extra(i));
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
    use super::*;
    use std::fs;

    #[test]
    fn respects_desktop_lists_and_user_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("editor.desktop");
        let entry = "[Desktop Entry]\nType=Application\nName=Editor\nExec=edit\n";
        fs::write(&file, format!("{entry}OnlyShowIn=GNOME;Hyprland;")).unwrap();
        assert!(parse(&file, "editor".into(), "sway").is_none());
        assert!(parse(&file, "editor".into(), "GNOME:GNOME-Classic").is_some());
        fs::write(&file, format!("{entry}NotShowIn=GNOME;")).unwrap();
        assert!(parse(&file, "editor".into(), "GNOME:GNOME-Classic").is_none());
        assert!(parse(&file, "editor".into(), "").is_some());

        let user = tempfile::tempdir().unwrap();
        fs::write(user.path().join("editor.desktop"), "[Desktop Entry]\nHidden=true\n").unwrap();
        let mut seen = HashSet::new();
        let mut apps = Vec::new();
        scan(user.path(), "", "sway", &mut seen, &mut apps);
        scan(dir.path(), "", "sway", &mut seen, &mut apps);
        assert!(apps.is_empty());
    }

    #[test]
    fn search_preserves_unicode_and_ranks_matching_results() {
        let entries = [Extra::new((), "a".into(), "Café", "", "", 0.0), Extra::new((), "b".into(), "東京", "", "", 0.0)];
        let search = |query| search_with_extras(&[], &entries, query, &HashMap::new(), 10);
        assert_eq!(search("cafe"), [Hit::Extra(0)]);
        assert_eq!(search("東京"), [Hit::Extra(1)]);
        assert!(search("京都").is_empty());
        assert_eq!(subsequence_spread("visual studio", "vsd"), Some(8));
        assert_eq!(subsequence_spread("editor", "tex"), None);
    }
}
