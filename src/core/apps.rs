//! The installed applications, read once for the whole shell: what finds one by the name a window, a sound or a
//! notification has, and what starts it.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    rc::Rc,
    time::SystemTime,
};

use super::{Task, desktop, launch, paths, watch};

pub const ICON_PX: u32 = 72;

#[derive(Clone)]
pub struct App {
    pub id: String,
    pub name: String,
    /// Its generic name, "" without one.
    pub generic: String,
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
    /// All the words that find it.
    pub searchable: String,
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
        generic,
        searchable,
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

#[cfg(test)]
mod tests {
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
}
