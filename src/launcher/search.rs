//! Search providers, `!` commands, configured bangs, `?` web search, and async icon loading.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
    path::PathBuf,
    rc::Rc,
    time::SystemTime,
};

use slint::{Image, Model, ModelRc, VecModel};

use super::{actions, apps, calc, preview::Picture};
use crate::core::{compositor, icon_theme, settings};
use crate::themes::{self, library::Library};
use crate::{LauncherResult, LauncherScope as Scope, LauncherSection, LauncherWindow};

const ICON_CACHE_MAX: usize = 512;

#[derive(Clone)]
pub(super) enum Action {
    Tool { id: String, mode: String, secondary: String, busy: bool },
    Theme(String),
    ShowTheme(String),
    Wallpaper(PathBuf),
    Clipboard(u64),
    Terminal(String),
    Note(String),
    Panel(&'static str),
    App(usize),
    Hidden(usize),
    Window(usize),
    CalcCopy(String),
    Command(&'static str),
    Web(String),
    Complete(String),
    NonActivatable,
}

#[derive(Clone)]
pub(super) struct Entry {
    /// What the preview shows large.
    pub picture: Option<Picture>,
    pub face: Option<Rc<super::preview::Face>>,
    /// The picture of the row's thumbnail.
    pub thumbnail: Option<PathBuf>,
    pub action: Action,
    pub completion: Option<String>,
    icon_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CommandSpec {
    bang: &'static str,
    title: String,
    detail: String,
    icon: &'static str,
    keywords: &'static str,
}

pub(super) enum Source {
    Row(Scope, Box<ResultRow>),
    Bang(String),
    Window { index: usize, title: String, subtitle: String, icon: String },
    Hidden(usize),
}

impl Source {
    fn scope(&self) -> Scope {
        match self {
            Self::Row(scope, _) => *scope,
            Self::Bang(_) => Scope::All,
            Self::Hidden(_) | Self::Window { .. } => Scope::Windows,
        }
    }
}

pub(super) type ResultRow = (LauncherResult, Entry);

#[derive(Default)]
pub(super) struct Search {
    pub apps: Vec<apps::App>,
    pub windows: Vec<compositor::Window>,
    pub usage: HashMap<String, f64>,
    pub shown: Vec<Entry>,
    pub model: Rc<VecModel<LauncherResult>>,
    apps_stamp: Vec<(PathBuf, Option<SystemTime>)>,
    query: String,
    // Only set while choosing a wallpaper from a theme result.
    parent: Option<(Scope, String, String)>,
    commands: Vec<CommandSpec>,
    extras: Vec<apps::Extra<Source>>,
    icons: HashMap<String, Option<Image>>,
    pending_icons: HashSet<String>,
}

fn encode_uri_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn url_from_template(template: &str, query: &str) -> String {
    template.replace("{query}", &encode_uri_component(query))
}

pub(super) fn row(title: &str, subtitle: &str, symbol: &str, badge: &str, action: Action) -> ResultRow {
    let result = LauncherResult {
        title: title.into(),
        subtitle: subtitle.into(),
        symbol: symbol.into(),
        badge: badge.into(),
        bold: matches!(action, Action::CalcCopy(_)),
        error: matches!(action, Action::NonActivatable),
        activatable: !matches!(action, Action::NonActivatable),
        ..Default::default()
    };
    (result, Entry { action, face: None, picture: None, thumbnail: None, completion: None, icon_name: String::new() })
}

// Keep context for duplicates, commands, failures and results with a destination.
fn simplify_rows(rows: &mut [LauncherResult]) {
    let mut titles = HashSet::new();
    let mut duplicates = HashSet::new();
    for row in rows.iter() {
        if !titles.insert(row.title.clone()) {
            duplicates.insert(row.title.clone());
        }
    }
    for row in rows {
        if row.activatable
            && !row.busy
            && !row.error
            && !duplicates.contains(&row.title)
            && matches!(row.badge.as_str(), "APP" | "TOOLS" | "PANELS" | "NOTES" | "THEMES")
        {
            row.subtitle = Default::default();
        }
    }
}

fn command_row(spec: &CommandSpec) -> ResultRow {
    let (res, mut entry) = row(&spec.title, &format!("!{} · {}", spec.bang, spec.detail), spec.icon, "ACTION", Action::Command(spec.bang));
    entry.completion = Some(format!("!{}", spec.bang));
    (res, entry)
}

fn command_entries(config: &settings::Launcher, commands: &[CommandSpec]) -> Vec<apps::Extra<Source>> {
    let mut extras = Vec::new();
    for cmd in commands {
        let (scope, pair) = if matches!(cmd.bang, "apply" | "update") {
            (Scope::Commands, row(&cmd.title, &cmd.detail, cmd.icon, "COMMAND", Action::Command(cmd.bang)))
        } else {
            (Scope::All, command_row(cmd))
        };
        extras.push(apps::Extra::new(Source::Row(scope, Box::new(pair)), format!("command:{}", cmd.bang), &cmd.title, cmd.bang, cmd.keywords, 0.0));
    }
    for (name, command) in &config.commands {
        let pair = row(name, command, "command", "COMMAND", Action::Terminal(command.clone()));
        extras.push(apps::Extra::new(Source::Row(Scope::Commands, Box::new(pair)), format!("terminal:{name}"), name, "", "terminal", 0.0));
    }
    extras
}

fn web_row(title: &str, subtitle: &str, url: String) -> ResultRow {
    row(title, subtitle, "web-search", "WEB", Action::Web(url))
}

fn bang_row(name: &str) -> ResultRow {
    let completion = format!("!{name} ");
    let (res, mut entry) = row(&format!("!{name}"), "Type a search for this site · Tab to complete", "web-search", "WEB", Action::Complete(completion.clone()));
    entry.completion = Some(completion);
    (res, entry)
}

fn bang_results(query: &str, config: &settings::Launcher, commands: &[CommandSpec]) -> Vec<ResultRow> {
    let raw = query.trim_start();
    let trimmed = raw.trim();
    let body = raw.strip_prefix('!').unwrap_or(raw);
    let space = body.find(char::is_whitespace);
    let alias = space.map_or(body, |i| &body[..i]).to_ascii_lowercase();
    let terms = space.map_or("", |i| body[i..].trim());

    if space.is_none() {
        let mut out: Vec<ResultRow> = commands.iter().filter(|c| c.bang.starts_with(&alias)).map(command_row).collect();
        let mut bangs: Vec<&str> = config.bangs.iter().map(|(k, _)| k.as_str()).filter(|k| k.starts_with(&alias)).collect();
        bangs.sort_unstable();
        out.extend(bangs.into_iter().map(bang_row));
        if !out.is_empty() || alias.is_empty() {
            return out;
        }
    }
    if let Some(cmd) = commands.iter().find(|c| c.bang == alias) {
        return vec![command_row(cmd)];
    }
    if let Some((_, tpl)) = config.bangs.iter().find(|(k, _)| k == &alias) {
        let title = if terms.is_empty() { format!("Search !{alias}") } else { format!("Search !{alias} for “{terms}”") };
        return vec![web_row(&title, "Your search shortcut", url_from_template(tpl, terms))];
    }
    vec![web_row(&format!("Search “{trimmed}”"), "No shortcut by that name, so search the web for it", url_from_template(&config.search_url, trimmed))]
}

fn web_search_result(query: &str, config: &settings::Launcher) -> Vec<ResultRow> {
    let terms = query.trim().strip_prefix('?').unwrap_or(query.trim()).trim();
    if terms.is_empty() {
        return Vec::new();
    }
    vec![web_row(&format!("Search the web for “{terms}”"), "Open in your search engine", url_from_template(&config.search_url, terms))]
}

fn empty_message(query: &str) -> &'static str {
    let trimmed = query.trim();
    if trimmed.starts_with('?') {
        "Type a web search after ?"
    } else if trimmed.starts_with('!') {
        "No matching commands"
    } else {
        "No applications found"
    }
}

fn built_in_commands(lib: &Library) -> Vec<CommandSpec> {
    let mut cmds = vec![
        CommandSpec {
            bang: "theme",
            title: "Themes".into(),
            detail: "Preview palettes and wallpapers".into(),
            icon: "palette",
            keywords: "wallpaper background color scheme palette appearance speshell",
        },
        CommandSpec { bang: "tools", title: "Tools".into(), detail: "Browse tools and targets".into(), icon: "tools", keywords: "speshell" },
        CommandSpec {
            bang: "apply",
            title: "Apply system".into(),
            detail: "Bring this machine to what its modules declare".into(),
            icon: "check",
            keywords: "speshell modules packages install services dotfiles config sync pacman paru",
        },
        CommandSpec {
            bang: "update",
            title: "Update system".into(),
            detail: "Update every package, then apply your modules".into(),
            icon: "refresh",
            keywords: "speshell upgrade packages pacman paru aur",
        },
    ];
    if settings::get().launcher.bangs.iter().any(|(name, _)| name == "tools") {
        cmds.retain(|c| c.bang != "tools");
    }
    if crate::clipboard::available() {
        cmds.push(CommandSpec {
            bang: "clipboard",
            title: "Clipboard".into(),
            detail: "Paste what you copied before".into(),
            icon: "clipboard",
            keywords: "paste history copied copy",
        });
    }
    if settings::get().appearance.draw_wallpaper {
        let active_id = themes::active().id.clone();

        if lib.wallpapers_of(&active_id).count() > 1 {
            cmds.push(CommandSpec {
                bang: "wallpaper",
                title: "Wallpapers".into(),
                detail: format!("Pick another wallpaper of {}", lib.theme(&active_id).name),
                icon: "photo",
                keywords: "background picture image appearance",
            });
        }
    }
    if compositor::available() && crate::display::monitors::can_mirror() {
        let (title, detail) = if crate::display::monitors::mirrored() {
            ("Stop mirroring", "Extend the displays again")
        } else {
            ("Mirror displays", "Show this display on all of them")
        };
        cmds.push(CommandSpec { bang: "mirror", title: title.into(), detail: detail.into(), icon: "display", keywords: "display monitor screen" });
    }
    cmds
}

fn fetch_icons(names: Vec<String>) {
    if names.is_empty() {
        return;
    }
    thread_local! {
        static WORKER: std::sync::mpsc::Sender<Vec<String>> = {
            let (tx, rx) = std::sync::mpsc::channel::<Vec<String>>();
            let _ = std::thread::Builder::new().name("launcher-icons".into()).spawn(move || {
                for batch in rx {
                    let decoded: Vec<(String, Option<icon_theme::Decoded>)> = batch
                        .into_iter()
                        .map(|name| {
                            let d = icon_theme::find(&name, apps::ICON_PX, None).and_then(|p| icon_theme::decode_file(&p, apps::ICON_PX));
                            (name, d)
                        })
                        .collect();
                    let _ = slint::invoke_from_event_loop(move || super::icons_ready(decoded));
                }
            });
            tx
        };
    }
    WORKER.with(|tx| {
        let _ = tx.send(names);
    });
}

impl Search {
    pub fn open(&mut self, window: &LauncherWindow) {
        let stamp = apps::apps_stamp();
        if self.apps.is_empty() || self.apps_stamp != stamp {
            self.apps = apps::load();
            self.apps_stamp = stamp;
            self.icons.clear();
            self.pending_icons.clear();
        }
        self.usage = apps::usage();
        self.windows.clear();
        self.extras.clear();
        self.parent = None;
        self.query.clear();
        self.refresh(window);
    }

    pub fn refresh(&mut self, window: &LauncherWindow) {
        let library = Library::scan();
        self.commands = built_in_commands(&library);
        self.extras.retain(|e| e.item.scope() == Scope::Windows);
        self.extras.extend(actions::tools());
        self.extras.extend(actions::panels());
        self.extras.extend(actions::notes());
        self.extras.extend(actions::themes(&library));
        self.add_clipboard(window);
        let has = |bang| self.commands.iter().any(|c| c.bang == bang);
        let sections = [
            (Scope::Apps, "Apps", "apps", true),
            (Scope::Windows, "Windows", "copy", true),
            (Scope::Clipboard, "Clipboard", "clipboard", has("clipboard")),
            (Scope::Tools, "Tools", "tools", true),
            (Scope::Themes, "Themes", "palette", true),
            (Scope::Commands, "Commands", "command", true),
        ];
        let sections: Vec<_> =
            sections.into_iter().filter(|s| s.3).map(|(scope, name, icon, _)| LauncherSection { scope, name: name.into(), icon: icon.into() }).collect();
        window.set_sections(ModelRc::from(Rc::new(VecModel::from(sections))));
        window.set_nested(self.parent.is_some());
        if themes::draws_wallpaper() && window.get_scope() == Scope::Wallpapers {
            let active = themes::active();
            let id = self.parent.as_ref().map_or(&active.id, |(_, _, id)| id);
            self.extras.extend(actions::wallpapers(&library, id));
        }
        for (name, _) in &settings::get().launcher.bangs {
            self.extras.push(apps::Extra::new(Source::Bang(name.clone()), format!("bang:{name}"), name, "", "web shortcut", 0.0));
        }
        self.extras.extend(command_entries(&settings::get().launcher, &self.commands));
        self.publish(window);
    }

    pub fn navigate(&mut self, window: &LauncherWindow, scope: Scope, theme: Option<String>, query: &str) {
        let previous = self.parent.take();
        let mut restore = None;
        if let Some(id) = theme {
            self.parent = Some((window.get_scope(), std::mem::take(&mut self.query), id));
        } else if let Some((parent, query, id)) = previous
            && scope == Scope::All
        {
            restore = Some((parent, query, id));
        }
        let reload = self.parent.is_some() || restore.is_some() || window.get_scope() == Scope::Wallpapers || scope == Scope::Wallpapers;
        window.set_scope(restore.as_ref().map_or(scope, |(parent, _, _)| *parent));
        self.query = restore.as_ref().map_or_else(|| query.to_owned(), |(_, query, _)| query.clone());
        window.invoke_set_query(self.query.as_str().into());
        if reload {
            self.refresh(window);
        } else {
            self.publish(window);
        }
        if let Some((_, _, id)) = restore {
            self.select_theme(window, &id);
        }
    }

    /// Opens Themes on one theme, to look before applying it.
    pub fn show_theme(&mut self, window: &LauncherWindow, id: &str) {
        self.navigate(window, Scope::Themes, None, "");
        self.select_theme(window, id);
    }

    fn select_theme(&self, window: &LauncherWindow, id: &str) {
        if let Some(i) = self.shown.iter().position(|e| matches!(&e.action, Action::Theme(t) if t == id)) {
            window.invoke_select(i as i32);
        }
    }

    /// The section a main search names with its `!` command and a space, and the filter after it.
    pub fn section(&self, text: &str) -> Option<(Scope, String)> {
        let (name, filter) = text.trim_start().strip_prefix('!')?.split_once(char::is_whitespace)?;
        let name = name.to_ascii_lowercase();
        let scope = match name.as_str() {
            "theme" => Scope::Themes,
            "tools" => Scope::Tools,
            "wallpaper" => Scope::Wallpapers,
            "clipboard" => Scope::Clipboard,
            _ => return None,
        };
        self.commands.iter().any(|c| c.bang == name).then(|| (scope, filter.trim_start().to_owned()))
    }

    pub fn refresh_tools(&mut self, window: &LauncherWindow) {
        self.extras.retain(|e| e.item.scope() != Scope::Tools);
        self.extras.extend(actions::tools());
        self.publish(window);
    }

    pub fn refresh_clipboard(&mut self, window: &LauncherWindow) {
        self.extras.retain(|e| e.item.scope() != Scope::Clipboard);
        self.add_clipboard(window);
        self.publish(window);
    }

    fn add_clipboard(&mut self, window: &LauncherWindow) {
        let history = actions::clipboard();
        window.set_can_clear(!history.is_empty());
        self.extras.extend(history);
    }

    /// Whether the window focused before the launcher opened is a terminal.
    pub fn focused_terminal(&self) -> bool {
        self.windows.first().and_then(|w| apps::match_entry(&self.apps, &w.app_id)).is_some_and(|i| self.apps[i].terminal_emulator)
    }

    pub fn update_windows(&mut self, windows: Vec<compositor::Window>, window: &LauncherWindow) {
        self.windows = windows;
        self.extras.retain(|e| e.item.scope() != Scope::Windows);
        for (index, w) in self.windows.iter().enumerate() {
            let app = apps::match_entry(&self.apps, &w.app_id).map(|i| &self.apps[i]);
            let name = app.map(|a| a.name.as_str()).unwrap_or(&w.app_id);
            let workspace = if w.scratchpad { "Scratchpad".into() } else { format!("Workspace {}", w.workspace) };
            let id = app.map(|a| a.id.clone()).unwrap_or_else(|| format!("window:{}", w.app_id));
            let source = Source::Window {
                index,
                icon: app.map(|a| a.icon.clone()).unwrap_or_else(|| w.app_id.clone()),
                title: if w.title.is_empty() { name.to_owned() } else { w.title.clone() },
                subtitle: if w.title.is_empty() { workspace } else { format!("{name}  ·  {workspace}") },
            };
            self.extras.push(apps::Extra::new(source, id, name, &w.title, &w.app_id, 1.0 + 1.0 / (index as f64 + 1.0)));
        }
        for index in crate::bar::tray::hidden_apps(&self.apps, &self.windows) {
            let app = &self.apps[index];
            self.extras.push(apps::Extra::new(Source::Hidden(index), app.id.clone(), &app.name, "", "", 1.0));
        }
        self.publish(window);
    }

    pub fn finish_icons(&mut self, decoded: Vec<(String, Option<icon_theme::Decoded>)>) -> bool {
        if self.icons.len() + decoded.len() > ICON_CACHE_MAX {
            self.icons.clear();
        }
        let mut arrived = HashMap::new();
        for (name, dec) in decoded {
            self.pending_icons.remove(&name);
            let img = dec.and_then(icon_theme::Decoded::into_image);
            self.icons.insert(name.clone(), img.clone());
            if let Some(img) = img {
                arrived.insert(name, img);
            }
        }
        if arrived.is_empty() {
            return false;
        }
        let mut updated = false;
        for (i, entry) in self.shown.iter().enumerate() {
            if let Some(img) = arrived.get(&entry.icon_name)
                && let Some(mut row) = self.model.row_data(i)
            {
                row.icon = img.clone();
                self.model.set_row_data(i, row);
                updated = true;
            }
        }
        updated
    }

    fn hit(&mut self, hit: apps::Hit, to_fetch: &mut Vec<String>) -> ResultRow {
        let (title, subtitle, icon, badge, action) = match hit {
            apps::Hit::App(i) => {
                let app = &self.apps[i];
                (app.name.as_str(), app.subtitle.as_str(), &app.icon, "APP", Action::App(i))
            }
            apps::Hit::Extra(i) => match &self.extras[i].item {
                Source::Row(_, pair) => return (**pair).clone(),
                Source::Bang(name) => return bang_row(name),
                Source::Window { index, title, subtitle, icon } => (title.as_str(), subtitle.as_str(), icon, "WINDOW", Action::Window(*index)),
                Source::Hidden(i) => {
                    let app = &self.apps[*i];
                    (app.name.as_str(), "Hidden in the tray", &app.icon, "WINDOW", Action::Hidden(*i))
                }
            },
        };
        let (mut result, mut entry) = row(title, subtitle, "apps", badge, action);
        if !icon.is_empty() {
            entry.icon_name = icon.clone();
            match self.icons.get(icon) {
                Some(Some(img)) => result.icon = img.clone(),
                Some(None) => {}
                None if self.pending_icons.insert(icon.clone()) => to_fetch.push(icon.clone()),
                None => {}
            }
        }
        (result, entry)
    }

    fn matches(&mut self, scope: Scope, query: &str, to_fetch: &mut Vec<String>) -> Vec<ResultRow> {
        let apps = if matches!(scope, Scope::All | Scope::Apps) { self.apps.as_slice() } else { &[] };
        let hits = if scope == Scope::Clipboard {
            // Content searches keep the history's order, newest first.
            let words = apps::words(query);
            self.extras.iter().enumerate().filter(|(_, e)| e.item.scope() == scope && e.contains(&words)).map(|(i, _)| apps::Hit::Extra(i)).collect()
        } else if query.is_empty() && !matches!(scope, Scope::All | Scope::Apps) {
            // Browsing keeps catalog order (including the active theme first).
            self.extras.iter().enumerate().filter(|(_, e)| e.item.scope() == scope).map(|(i, _)| apps::Hit::Extra(i)).collect()
        } else {
            apps::search_with_extras(apps, &self.extras, query, &self.usage, 100, |item| {
                if scope == Scope::All {
                    !query.is_empty() && !matches!(item.scope(), Scope::Clipboard | Scope::Themes | Scope::Wallpapers)
                } else {
                    item.scope() == scope
                }
            })
        };
        hits.into_iter().map(|hit| self.hit(hit, to_fetch)).collect()
    }

    fn results(&mut self, scope: Scope, config: &settings::Launcher, to_fetch: &mut Vec<String>) -> Vec<ResultRow> {
        let query = self.query.clone();
        let trimmed = query.trim();
        // Scopes never interpret a query as another provider or fall back to the web.
        if scope != Scope::All {
            return self.matches(scope, trimmed, to_fetch);
        }
        if trimmed.starts_with('!') {
            return bang_results(&self.query, config, &self.commands);
        }
        if trimmed.starts_with('?') {
            return web_search_result(trimmed, config);
        }
        match calc::evaluate(trimmed) {
            calc::CalcResult::Ok { expression, result } => {
                return vec![row(&result, &format!("{expression}  ·  Enter to copy"), "calculator", "CALC", Action::CalcCopy(result.clone()))];
            }
            calc::CalcResult::Err { error, .. } => return vec![row("Invalid expression", &error, "alert", "CALC", Action::NonActivatable)],
            calc::CalcResult::NotCandidate => {}
        }
        let hits = self.matches(scope, trimmed, to_fetch);
        if hits.is_empty() && !trimmed.is_empty() {
            return web_search_result(trimmed, config);
        }
        hits
    }

    pub fn run(&mut self, query: &str, window: &LauncherWindow) {
        query.clone_into(&mut self.query);
        self.publish(window);
    }

    fn publish(&mut self, window: &LauncherWindow) {
        let mut to_fetch = Vec::new();
        let scope = window.get_scope();
        let (mut rows, shown): (Vec<_>, Vec<_>) = self.results(scope, &settings::get().launcher, &mut to_fetch).into_iter().unzip();
        if !matches!(scope, Scope::Themes | Scope::Wallpapers | Scope::Clipboard) {
            simplify_rows(&mut rows);
        }
        window.set_empty_message(
            match scope {
                Scope::All => empty_message(&self.query),
                Scope::Windows if self.query.trim().is_empty() => "No windows available",
                Scope::Clipboard if self.query.trim().is_empty() => "Nothing copied yet",
                _ => "No matches in this section",
            }
            .into(),
        );
        self.shown = shown;
        self.model.set_vec(rows);
        super::preview_selected(self, window.get_selected());
        fetch_icons(to_fetch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_results_keep_disambiguation_and_errors() {
        let mut rows = [
            row("Files", "Browse files", "folder", "APP", Action::App(0)).0,
            row("Editor", "Text", "apps", "APP", Action::App(1)).0,
            row("Editor", "Code", "apps", "APP", Action::App(2)).0,
            row("Unavailable", "Missing executable", "alert", "TOOLS", Action::NonActivatable).0,
            row("Run", "echo 42", "command", "COMMAND", Action::Terminal("echo 42".into())).0,
        ];
        simplify_rows(&mut rows);
        assert_eq!(rows.map(|r| r.subtitle.to_string()), ["", "Text", "Code", "Missing executable", "echo 42"]);
    }

    fn cfg() -> settings::Launcher {
        settings::Launcher {
            width: 540,
            visible_rows: 5,
            search_url: "https://duckduckgo.com/?q={query}".into(),
            commands: Vec::new(),
            bangs: vec![
                ("yt".into(), "https://youtube.com/results?search_query={query}".into()),
                ("arch".into(), "https://wiki.archlinux.org/index.php?search={query}".into()),
            ],
        }
    }

    #[test]
    fn sections_use_the_global_index_without_leaking_other_results() {
        let tool = row("Screenshot", "", "screenshot", "TOOLS", Action::Command("capture"));
        let panel = row("Display settings", "", "display", "PANELS", Action::Panel("display"));
        let theme = row("Fire", "", "palette", "THEMES", Action::Theme("fire".into()));
        let mut search = Search {
            extras: vec![
                apps::Extra::new(Source::Row(Scope::Tools, Box::new(tool)), "capture".into(), "Screenshot", "", "snapshot", 0.0),
                apps::Extra::new(Source::Row(Scope::All, Box::new(panel)), "display".into(), "Display settings", "", "screen", 0.0),
                apps::Extra::new(Source::Row(Scope::Themes, Box::new(theme)), "fire".into(), "Fire", "", "theme", 0.0),
            ],
            ..Default::default()
        };
        let mut titles = |scope, query: &str| {
            search.query = query.into();
            search.results(scope, &cfg(), &mut Vec::new()).into_iter().map(|(r, _)| r.title.to_string()).collect::<Vec<_>>()
        };
        assert!(titles(Scope::All, "").is_empty());
        assert_eq!(titles(Scope::All, "screen"), ["Screenshot", "Display settings"]);
        assert_eq!(titles(Scope::Tools, "screen"), ["Screenshot"]);
        assert!(titles(Scope::Commands, "screen").is_empty());
        assert_eq!(titles(Scope::Themes, ""), ["Fire"]);
        assert_eq!(titles(Scope::All, "fire"), ["Search the web for “fire”"]);
        for query in ["fire", "unknown", "?missing", "!theme", "=2+3"] {
            assert!(titles(Scope::Tools, query).is_empty());
        }
    }

    #[test]
    fn a_command_and_a_space_open_its_section_with_the_rest_as_filter() {
        let commands = ["theme", "clipboard"].map(|bang| CommandSpec { bang, title: bang.into(), detail: String::new(), icon: "command", keywords: "" });
        let search = Search { commands: commands.to_vec(), ..Default::default() };
        assert!(matches!(search.section("!Theme  wa"), Some((Scope::Themes, ref filter)) if filter == "wa"));
        assert!(matches!(search.section(" !clipboard "), Some((Scope::Clipboard, ref filter)) if filter.is_empty()));
        // Without the space the command is still being typed; without the command, the section is off.
        for text in ["!theme", "!themes x", "!tools x", "theme x", "!wallpaper x"] {
            assert!(search.section(text).is_none(), "{text}");
        }
    }

    #[test]
    fn commands_only_list_system_actions_and_configured_terminal_programs() {
        let mut config = cfg();
        config.commands.push(("Watch logs".into(), "journalctl -f".into()));
        let commands = ["theme", "tools", "apply", "update", "wallpaper", "mirror"].map(|bang| CommandSpec {
            bang,
            title: bang.into(),
            detail: "test".into(),
            icon: "command",
            keywords: "",
        });
        let mut search = Search { extras: command_entries(&config, &commands), commands: commands.to_vec(), ..Default::default() };
        search.extras.push(apps::Extra::new(Source::Bang("yt".into()), "yt".into(), "yt", "", "", 0.0));
        let results = search.results(Scope::Commands, &config, &mut vec![]);
        assert_eq!(results.iter().map(|(r, _)| r.title.as_str()).collect::<Vec<_>>(), ["apply", "update", "Watch logs"]);
        assert!(results.iter().all(|(r, e)| !r.subtitle.starts_with('!') && e.completion.is_none()));
        search.query = "watch".into();
        for scope in [Scope::Commands, Scope::All] {
            let hits = search.results(scope, &config, &mut vec![]);
            assert!(matches!(hits[0].1.action, Action::Terminal(ref command) if command == "journalctl -f"));
        }
        search.query = "!mirror".into();
        assert!(search.results(Scope::Commands, &config, &mut vec![]).is_empty());
        assert!(matches!(search.results(Scope::All, &config, &mut vec![])[0].1.action, Action::Command("mirror")));
    }

    #[test]
    fn configured_tools_bang_still_searches_the_web() {
        let mut config = cfg();
        config.bangs.push(("tools".into(), "https://example.org/{query}".into()));
        let mut search = Search { query: "!tools test".into(), ..Default::default() };
        let results = search.results(Scope::All, &config, &mut vec![]);
        assert!(matches!(results[0].1.action, Action::Web(ref url) if url == "https://example.org/test"));
    }

    #[test]
    fn encodes_uri_and_resolves_bangs() {
        let cmds = vec![
            CommandSpec { bang: "theme", title: "Themes".into(), detail: "Pick a theme".into(), icon: "palette", keywords: "" },
            CommandSpec { bang: "apply", title: "Apply system".into(), detail: "Apply".into(), icon: "check", keywords: "" },
        ];
        assert_eq!(encode_uri_component("rust café & +"), "rust%20caf%C3%A9%20%26%20%2B");
        let all = bang_results("!", &cfg(), &cmds);
        assert_eq!(all.iter().map(|(r, _)| r.title.as_str()).collect::<Vec<_>>(), vec!["Themes", "Apply system", "!arch", "!yt"]);
        assert!(matches!(all[2].1.action, Action::Complete(ref s) if s == "!arch "));
        let ready = bang_results("!arch ", &cfg(), &cmds);
        assert!(matches!(ready[0].1.action, Action::Web(_)) && ready[0].0.title == "Search !arch");
        assert!(matches!(bang_results("!yt lo fi", &cfg(), &cmds)[0].1.action, Action::Web(ref u) if u == "https://youtube.com/results?search_query=lo%20fi"));
        assert!(matches!(bang_results("!g rust", &cfg(), &cmds)[0].1.action, Action::Web(ref u) if u == "https://duckduckgo.com/?q=!g%20rust"));
        assert!(web_search_result("?", &cfg()).is_empty());
        assert!(matches!(web_search_result("?hello world", &cfg())[0].1.action, Action::Web(ref u) if u == "https://duckduckgo.com/?q=hello%20world"));
    }
}
