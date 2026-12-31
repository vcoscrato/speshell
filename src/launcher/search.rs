//! Search providers, `!` commands, configured bangs, `?` web search, and async icon loading.

use std::{
    borrow::Borrow,
    collections::{HashMap, HashSet},
    hash::Hash,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use slint::{Image, Model, ModelRc, VecModel};

use super::{
    actions,
    asks::{self, Run},
    calc,
    preview::Picture,
    rank::{self, Extra, Terms},
};
use crate::core::{apps, compositor, icon_theme, paths, pictures::Decoded, settings};
use crate::themes::{
    self,
    fx::Look,
    library::{Library, Version},
};
use crate::tools::{Mode, Tool};
use crate::{LauncherResult, LauncherScope as Scope, LauncherSection, LauncherWindow, PanelName};

const ICON_CACHE_MAX: usize = 512;

#[derive(Clone)]
pub(super) enum Action {
    Tool {
        tool: Tool,
        mode: Mode,
        secondary: Option<Mode>,
        busy: bool,
    },
    Theme(String),
    ShowTheme(String),
    Wallpaper(PathBuf),
    Clipboard(u64),
    Dictation(String),
    Terminal(String),
    Note(String),
    NoteLine(crate::notes::Line),
    Panel(PanelName),
    Dashboard,
    App(usize),
    Hidden(usize),
    Window(usize),
    CalcCopy(String),
    /// Opens a section.
    Browse(Scope),
    /// Runs a Speshell System verb in a terminal.
    System(&'static str),
    Mirror,
    /// Changes between the theme's light and dark versions.
    SwitchVersion,
    NewTimer,
    /// Does what a feature lists in its `asks`, a `sure` one at the second Enter.
    Ask {
        sure: bool,
        run: Run,
    },
    Web(String),
    Complete(String),
    NonActivatable,
}

impl Action {
    /// What its button says, where the row has nothing better.
    fn verb(&self) -> &'static str {
        match self {
            Action::CalcCopy(_) => "Copy",
            Action::Web(_) => "Search",
            Action::Window(_) | Action::Hidden(_) => "Switch",
            Action::Terminal(_) => "Run",
            Action::Complete(_) => "Complete",
            _ => "Open",
        }
    }

    /// Whether a title is enough to know what this opens.
    fn speaks_for_itself(&self) -> bool {
        use Action::{App, Dashboard, NewTimer, Note, Panel, ShowTheme, Theme, Tool};
        matches!(self, App(_) | Tool { .. } | NewTimer | Panel(_) | Dashboard | Note(_) | Theme(_) | ShowTheme(_))
    }
}

#[derive(Clone)]
pub(super) struct Entry {
    /// What the preview shows large.
    pub picture: Option<Picture>,
    pub face: Option<Look>,
    /// The picture of the row's thumbnail, or of a theme's sky.
    pub thumbnail: Option<PathBuf>,
    pub action: Action,
    pub completion: Option<String>,
    /// The icon theme's name for the row's icon, loaded once the row shows.
    icon_name: String,
}

/// A built-in `!` command: what finds it, and what it does.
#[derive(Clone)]
struct CommandSpec {
    bang: &'static str,
    title: String,
    detail: String,
    icon: &'static str,
    keywords: &'static str,
    action: Action,
}

/// A map that keeps the `CAP` entries used last.
struct Lru<K, V, const CAP: usize> {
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

pub(super) type ResultRow = (LauncherResult, Entry);

/// Where to go back to from the wallpapers of a theme result.
struct Parent {
    scope: Scope,
    query: String,
    theme: String,
}

#[derive(Default)]
pub(super) struct Search {
    pub apps: Rc<Vec<apps::App>>,
    /// What finds each of them.
    terms: Vec<Terms>,
    pub windows: Vec<compositor::Window>,
    pub usage: HashMap<String, f64>,
    pub shown: Vec<Entry>,
    pub model: Rc<VecModel<LauncherResult>>,
    query: String,
    parent: Option<Parent>,
    commands: Vec<CommandSpec>,
    extras: Vec<Extra>,
    /// What the notes say, read once a search is long enough to look in them: each line as `rank::lower` has it.
    written: Option<Vec<(String, crate::notes::Line)>>,
    /// The row that waits for a second Enter, and since when.
    asked: Option<(usize, Instant)>,
    library: Library,
    /// The section indexed only while it shows (Clipboard, Themes or Wallpapers), if one is.
    indexed: Option<Scope>,
    icons: Lru<String, Option<Image>, ICON_CACHE_MAX>,
    pending_icons: HashSet<String>,
}

fn url_from_template(template: &str, query: &str) -> String {
    template.replace("{query}", &paths::url_encoded(query))
}

pub(super) fn row(title: &str, subtitle: &str, symbol: &str, action: Action) -> ResultRow {
    let result = LauncherResult {
        title: title.into(),
        subtitle: subtitle.into(),
        symbol: symbol.into(),
        primary: action.verb().into(),
        bold: matches!(action, Action::CalcCopy(_)),
        activatable: !matches!(action, Action::NonActivatable),
        ..Default::default()
    };
    (result, Entry { action, face: None, picture: None, thumbnail: None, completion: None, icon_name: String::new() })
}

/// A row with an icon of the icon theme, or the apps glyph until that loads.
fn themed_row(title: &str, subtitle: &str, icon: &str, action: Action) -> ResultRow {
    let (result, entry) = row(title, subtitle, "apps", action);
    (result, Entry { icon_name: icon.into(), ..entry })
}

// Keep context for duplicates, commands, failures and results with a destination.
fn simplify_rows(rows: &mut [ResultRow]) {
    let mut titles = HashSet::new();
    let mut duplicates = HashSet::new();
    for (row, _) in rows.iter() {
        if !titles.insert(row.title.clone()) {
            duplicates.insert(row.title.clone());
        }
    }
    for (row, entry) in rows {
        if row.activatable && !row.busy && !duplicates.contains(&row.title) && entry.action.speaks_for_itself() {
            row.subtitle = Default::default();
        }
    }
}

fn command_row(spec: &CommandSpec) -> ResultRow {
    let (res, mut entry) = row(&spec.title, &format!("!{} · {}", spec.bang, spec.detail), spec.icon, spec.action.clone());
    entry.completion = Some(format!("!{}", spec.bang));
    (res, entry)
}

fn command_entries(config: &settings::Launcher, commands: &[CommandSpec]) -> Vec<Extra> {
    let mut extras = Vec::new();
    for cmd in commands {
        let (scope, pair) = if matches!(cmd.action, Action::System(_)) {
            let (mut result, entry) = row(&cmd.title, &cmd.detail, cmd.icon, cmd.action.clone());
            result.primary = "Run".into();
            (Scope::Commands, (result, entry))
        } else {
            (Scope::All, command_row(cmd))
        };
        extras.push(Extra::new(scope, pair, format!("command:{}", cmd.bang), &cmd.title, cmd.bang, cmd.keywords, 0.0));
    }
    for (name, command) in &config.commands {
        let pair = row(name, command, "command", Action::Terminal(command.clone()));
        extras.push(Extra::new(Scope::Commands, pair, format!("terminal:{name}"), name, "", "terminal", 0.0));
    }
    extras
}

fn web_row(title: &str, subtitle: &str, url: String) -> ResultRow {
    row(title, subtitle, "web-search", Action::Web(url))
}

fn bang_row(name: &str) -> ResultRow {
    let completion = format!("!{name} ");
    let (res, mut entry) = row(&format!("!{name}"), "Type a search for this site · Tab to complete", "web-search", Action::Complete(completion.clone()));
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

/// The built-in `!` commands this machine offers. What each does follows from its action.
fn built_in_commands(lib: &Library) -> Vec<CommandSpec> {
    let command =
        |bang, title: &str, detail: &str, icon, keywords, action| CommandSpec { bang, title: title.into(), detail: detail.into(), icon, keywords, action };
    let config = settings::get();
    let mut cmds = vec![command(
        "theme",
        "Themes",
        "Preview palettes and wallpapers",
        "palette",
        "wallpaper background color scheme palette appearance speshell",
        Action::Browse(Scope::Themes),
    )];
    if !config.launcher.bangs.iter().any(|(name, _)| name == "tools") {
        cmds.push(command("tools", "Tools", "Browse tools and targets", "tools", "speshell", Action::Browse(Scope::Tools)));
    }
    cmds.push(command(
        "apply",
        "Apply system",
        "Bring this machine to what its modules declare",
        "check",
        "speshell modules packages install services dotfiles config pacman paru",
        Action::System("apply"),
    ));
    cmds.push(command(
        "update",
        "Update system",
        "Update every package, then apply your modules",
        "refresh",
        "speshell upgrade packages pacman paru aur",
        Action::System("update"),
    ));
    cmds.push(command(
        "sync",
        "Sync config",
        "Share your configuration between your computers",
        "sync",
        "speshell git push pull commit save dotfiles modules computers",
        Action::System("sync"),
    ));
    if crate::clipboard::available() {
        cmds.push(command(
            "clipboard",
            "Clipboard",
            "Paste what you copied before",
            "clipboard",
            "paste history copied copy",
            Action::Browse(Scope::Clipboard),
        ));
    }
    let active = themes::active();
    if active.has_light {
        let (title, detail) = match active.version {
            Version::Light => ("Switch to dark", "Wear the theme's night version"),
            Version::Dark => ("Switch to light", "Wear the theme's day version"),
        };
        cmds.push(command("light-dark", title, detail, "light-dark", "light dark mode day night theme appearance colors", Action::SwitchVersion));
    }
    if config.appearance.draw_wallpaper && lib.wallpapers_of(&active.id).nth(1).is_some() {
        let detail = format!("Pick another wallpaper of {}", lib.theme(&active.id).name);
        cmds.push(command("wallpaper", "Wallpapers", &detail, "photo", "background picture image appearance", Action::Browse(Scope::Wallpapers)));
    }
    if compositor::available() && crate::display::monitors::can_mirror() {
        let (title, detail) = if crate::display::monitors::mirrored() {
            ("Stop mirroring", "Extend the displays again")
        } else {
            ("Mirror displays", "Show this display on all of them")
        };
        cmds.push(command("mirror", title, detail, "display", "display monitor screen", Action::Mirror));
    }
    cmds
}

/// Decodes app icons off the loop. The pending set keeps a name from being asked twice.
fn fetch_icons(names: Vec<String>) {
    if names.is_empty() {
        return;
    }
    let _ = slint::spawn_local(async move {
        let decoded = blocking::unblock(move || {
            names
                .into_iter()
                .map(|name| {
                    let icon = icon_theme::load(&name, apps::ICON_PX, None, apps::ICON_PX);
                    (name, icon)
                })
                .collect::<Vec<_>>()
        })
        .await;
        super::icons_ready(decoded);
    });
}

impl Search {
    pub fn open(&mut self, window: &LauncherWindow) {
        let apps = apps::index();
        if !Rc::ptr_eq(&apps, &self.apps) {
            self.terms = apps.iter().map(Terms::of).collect();
            self.apps = apps;
            self.icons.clear();
            self.pending_icons.clear();
        }
        self.usage = rank::usage();
        self.windows.clear();
        self.extras.clear();
        self.parent = None;
        self.query.clear();
        self.refresh(window);
    }

    /// Lets go of the rows only a section that shows needs, such as the clipboard's.
    pub fn close(&mut self) {
        self.forget_section();
        self.written = None;
    }

    /// Whether this row was asked for once already. Else its button asks whether to.
    pub fn asked_again(&mut self, index: usize) -> bool {
        // Both clicks of a double one are the first time.
        const DOUBLE: Duration = Duration::from_millis(400);
        if let Some((_, since)) = self.asked.filter(|(row, _)| *row == index) {
            return since.elapsed() > DOUBLE;
        }
        if let Some(mut row) = self.model.row_data(index) {
            row.primary = format!("{} now?", row.primary).into();
            self.model.set_row_data(index, row);
            self.asked = Some((index, Instant::now()));
        }
        false
    }

    pub fn refresh(&mut self, window: &LauncherWindow) {
        self.library = Library::scan();
        self.commands = built_in_commands(&self.library);
        self.indexed = None;
        self.extras.retain(|e| e.scope == Scope::Windows);
        self.extras.extend(actions::tools());
        self.extras.extend(actions::dictations());
        self.extras.extend(actions::panels());
        self.extras.extend(actions::notes());
        self.extras.extend(actions::theme_finds(&self.library));
        self.extras.extend(asks::all());
        let sections = [
            (Scope::Apps, "apps"),
            (Scope::Windows, "copy"),
            (Scope::Clipboard, "clipboard"),
            (Scope::Tools, "tools"),
            (Scope::Themes, "palette"),
            (Scope::Commands, "command"),
        ];
        let there = |scope| scope != Scope::Clipboard || crate::clipboard::available();
        let sections: Vec<_> = sections.into_iter().filter(|s| there(s.0)).map(|(scope, icon)| LauncherSection { scope, icon: icon.into() }).collect();
        window.set_sections(ModelRc::from(Rc::new(VecModel::from(sections))));
        window.set_nested(self.parent.is_some());
        for (name, _) in &settings::get().launcher.bangs {
            self.extras.push(Extra::new(Scope::All, bang_row(name), format!("bang:{name}"), name, "", "web shortcut", 0.0));
        }
        self.extras.extend(command_entries(&settings::get().launcher, &self.commands));
        self.publish(window);
    }

    pub fn navigate(&mut self, window: &LauncherWindow, scope: Scope, theme: Option<String>, query: &str) {
        let back = self.parent.take().filter(|_| theme.is_none() && scope == Scope::All);
        self.parent = theme.map(|theme| Parent { scope: window.get_scope(), query: std::mem::take(&mut self.query), theme });
        // Wallpapers belong to the theme looked at, which this may change.
        if self.indexed == Some(Scope::Wallpapers) {
            self.forget_section();
        }
        let (scope, query, chosen) = back.map_or_else(|| (scope, query.to_owned(), None), |p| (p.scope, p.query, Some(p.theme)));
        window.set_scope(scope);
        window.set_nested(self.parent.is_some());
        window.invoke_set_query(query.as_str().into());
        self.query = query;
        self.publish(window);
        if let Some(theme) = chosen {
            self.select_theme(window, &theme);
        }
    }

    /// Indexes the section shown when it's one indexed only while it shows, forgetting another.
    fn index_section(&mut self, window: &LauncherWindow) {
        let scope = window.get_scope();
        let lazy = matches!(scope, Scope::Clipboard | Scope::Themes | Scope::Wallpapers).then_some(scope);
        if self.indexed == lazy {
            return;
        }
        self.forget_section();
        match scope {
            Scope::Clipboard => {
                let history = actions::clipboard();
                window.set_can_clear(!history.is_empty());
                self.extras.extend(history);
            }
            Scope::Themes => self.extras.extend(actions::themes(&self.library)),
            Scope::Wallpapers if themes::draws_wallpaper() => {
                let active = themes::active();
                let id = self.parent.as_ref().map_or(&active.id, |p| &p.theme);
                self.extras.extend(actions::wallpapers(&self.library, id));
            }
            _ => {}
        }
        self.indexed = lazy;
    }

    fn forget_section(&mut self) {
        if let Some(scope) = self.indexed.take() {
            self.extras.retain(|e| e.scope != scope);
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
        self.commands.iter().find_map(|c| match c.action {
            Action::Browse(scope) if c.bang.eq_ignore_ascii_case(name) => Some((scope, filter.trim_start().to_owned())),
            _ => None,
        })
    }

    pub fn refresh_tools(&mut self, window: &LauncherWindow) {
        self.extras.retain(|e| e.scope != Scope::Tools);
        self.extras.extend(actions::tools());
        self.publish(window);
    }

    /// Indexes the clipboard history again, if it shows.
    pub fn refresh_clipboard(&mut self, window: &LauncherWindow) {
        if self.indexed == Some(Scope::Clipboard) {
            self.forget_section();
            self.publish(window);
        }
    }

    pub fn update_windows(&mut self, windows: Vec<compositor::Window>, window: &LauncherWindow) {
        self.windows = windows;
        self.extras.retain(|e| e.scope != Scope::Windows);
        for (index, w) in self.windows.iter().enumerate() {
            let app = apps::match_entry(&self.apps, &w.app_id).map(|i| &self.apps[i]);
            let name = app.map(|a| a.name.as_str()).unwrap_or(&w.app_id);
            let workspace = if w.scratchpad { "Scratchpad".into() } else { format!("Workspace {}", w.workspace) };
            let id = app.map(|a| a.id.clone()).unwrap_or_else(|| format!("window:{}", w.app_id));
            let (title, subtitle) = if w.title.is_empty() { (name, workspace) } else { (w.title.as_str(), format!("{name}  ·  {workspace}")) };
            let row = themed_row(title, &subtitle, app.map_or(&w.app_id, |a| &a.icon), Action::Window(index));
            self.extras.push(Extra::new(Scope::Windows, row, id, name, &w.title, &w.app_id, 1.0 + 1.0 / (index as f64 + 1.0)));
        }
        for index in crate::bar::tray::hidden_apps(&self.apps, &self.windows) {
            let app = &self.apps[index];
            let row = themed_row(&app.name, "Hidden in the tray", &app.icon, Action::Hidden(index));
            self.extras.push(Extra::new(Scope::Windows, row, app.id.clone(), &app.name, "", "", 1.0));
        }
        if window.get_scope() != Scope::All || !self.query.trim().is_empty() {
            self.publish(window);
        }
    }

    pub fn finish_icons(&mut self, decoded: Vec<(String, Option<Decoded>)>) -> bool {
        let mut arrived = HashMap::new();
        for (name, dec) in decoded {
            self.pending_icons.remove(&name);
            let img = dec.and_then(Decoded::into_image);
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

    fn hit(&mut self, hit: rank::Hit, to_fetch: &mut Vec<String>) -> ResultRow {
        let (mut result, entry) = match hit {
            rank::Hit::App(i) => {
                let app = &self.apps[i];
                themed_row(&app.name, &app.subtitle, &app.icon, Action::App(i))
            }
            rank::Hit::Extra(i) => self.extras[i].row.clone(),
        };
        let icon = &entry.icon_name;
        if !icon.is_empty() {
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
        let (apps, terms): (&[_], &[_]) = if matches!(scope, Scope::All | Scope::Apps) { (&self.apps, &self.terms) } else { (&[], &[]) };
        let browsing = query.is_empty() && !matches!(scope, Scope::All | Scope::Apps);
        let hits = if browsing || scope == Scope::Clipboard {
            // Browsing keeps the catalog's order, the active theme first, and a search of the clipboard the history's.
            let words = rank::words(query);
            self.extras.iter().enumerate().filter(|(_, e)| e.scope == scope && e.contains(&words)).map(|(i, _)| rank::Hit::Extra(i)).collect()
        } else {
            rank::search_with_extras(apps, terms, &self.extras, query, &self.usage, 100, |of| {
                if scope == Scope::All { !query.is_empty() && !matches!(of, Scope::Clipboard | Scope::Themes | Scope::Wallpapers) } else { of == scope }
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
                return vec![row(&result, &format!("{expression}  ·  Enter to copy"), "calculator", Action::CalcCopy(result.clone()))];
            }
            calc::CalcResult::Err { error } => return vec![row("Invalid expression", &error, "alert", Action::NonActivatable)],
            calc::CalcResult::NotCandidate => {}
        }
        let mut hits = self.matches(scope, trimmed, to_fetch);
        hits.splice(0..0, crate::clock::timers::ask(trimmed).map(|ask| ask.row()));
        hits.extend(self.note_lines(trimmed));
        if hits.is_empty() && !trimmed.is_empty() {
            return web_search_result(trimmed, config);
        }
        hits
    }

    /// The first lines of the notes with these words, after everything found by its name.
    fn note_lines(&mut self, query: &str) -> Vec<ResultRow> {
        const MOST: usize = 5;
        let words = rank::words(query);
        if rank::letters(&words) < rank::ENOUGH {
            return Vec::new();
        }
        let read = || crate::notes::lines().map(|line| (rank::lower(&line.said), line)).collect();
        let found = self.written.get_or_insert_with(read).iter().filter(|(text, _)| rank::begins_each(text, &words));
        found.take(MOST).map(|(_, line)| row(&line.said, &format!("In {}", line.note), "notes", Action::NoteLine(line.clone()))).collect()
    }

    pub fn run(&mut self, query: &str, window: &LauncherWindow) {
        query.clone_into(&mut self.query);
        self.publish(window);
    }

    fn publish(&mut self, window: &LauncherWindow) {
        self.index_section(window);
        let mut to_fetch = Vec::new();
        let scope = window.get_scope();
        let mut found = self.results(scope, &settings::get().launcher, &mut to_fetch);
        if !matches!(scope, Scope::Themes | Scope::Wallpapers | Scope::Clipboard) {
            simplify_rows(&mut found);
        }
        let (mut rows, shown): (Vec<_>, Vec<_>) = found.into_iter().unzip();
        window.set_empty_message(
            match scope {
                Scope::All => empty_message(&self.query),
                Scope::Windows if self.query.trim().is_empty() => "No windows available",
                Scope::Clipboard if self.query.trim().is_empty() => "Nothing copied yet",
                _ => "No matches in this section",
            }
            .into(),
        );
        super::preview::reuse_thumbnails(&mut rows, &shown);
        self.shown = shown;
        self.asked = None;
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
            row("Files", "Browse files", "folder", Action::App(0)),
            row("Editor", "Text", "apps", Action::App(1)),
            row("Editor", "Code", "apps", Action::App(2)),
            row("Unavailable", "Missing executable", "alert", Action::NonActivatable),
            row("Run", "echo 42", "command", Action::Terminal("echo 42".into())),
        ];
        simplify_rows(&mut rows);
        assert_eq!(rows.map(|(r, _)| r.subtitle.to_string()), ["", "Text", "Code", "Missing executable", "echo 42"]);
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

    fn spec(bang: &'static str, action: Action) -> CommandSpec {
        CommandSpec { bang, title: bang.into(), detail: "test".into(), icon: "command", keywords: "", action }
    }

    #[test]
    fn sections_use_the_global_index_without_leaking_other_results() {
        let tool = row("Screenshot", "", "screenshot", Action::NewTimer);
        let panel = row("Display settings", "", "display", Action::Panel(PanelName::Display));
        let theme = row("Fire", "", "palette", Action::Theme("fire".into()));
        let mut search = Search {
            extras: vec![
                Extra::new(Scope::Tools, tool, "capture".into(), "Screenshot", "", "snapshot", 0.0),
                Extra::new(Scope::All, panel, "display".into(), "Display settings", "", "screen", 0.0),
                Extra::new(Scope::Themes, theme, "fire".into(), "Fire", "", "theme", 0.0),
            ],
            written: Some(Vec::new()),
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
        let commands =
            vec![spec("theme", Action::Browse(Scope::Themes)), spec("clipboard", Action::Browse(Scope::Clipboard)), spec("apply", Action::System("apply"))];
        let search = Search { commands, ..Default::default() };
        assert!(matches!(search.section("!Theme  wa"), Some((Scope::Themes, ref filter)) if filter == "wa"));
        assert!(matches!(search.section(" !clipboard "), Some((Scope::Clipboard, ref filter)) if filter.is_empty()));
        // Without the space the command is still being typed; without the command, the section is off.
        for text in ["!theme", "!themes x", "!tools x", "theme x", "!wallpaper x", "!apply x"] {
            assert!(search.section(text).is_none(), "{text}");
        }
    }

    #[test]
    fn commands_only_list_system_actions_and_configured_terminal_programs() {
        let mut config = cfg();
        config.commands.push(("Watch logs".into(), "journalctl -f".into()));
        let commands = vec![
            spec("theme", Action::Browse(Scope::Themes)),
            spec("tools", Action::Browse(Scope::Tools)),
            spec("apply", Action::System("apply")),
            spec("update", Action::System("update")),
            spec("wallpaper", Action::Browse(Scope::Wallpapers)),
            spec("mirror", Action::Mirror),
        ];
        let mut search = Search { extras: command_entries(&config, &commands), commands, written: Some(Vec::new()), ..Default::default() };
        search.extras.push(Extra::new(Scope::All, bang_row("yt"), "yt".into(), "yt", "", "", 0.0));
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
        assert!(matches!(search.results(Scope::All, &config, &mut vec![])[0].1.action, Action::Mirror));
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
            CommandSpec { title: "Themes".into(), ..spec("theme", Action::Browse(Scope::Themes)) },
            CommandSpec { title: "Apply system".into(), ..spec("apply", Action::System("apply")) },
        ];
        let all = bang_results("!", &cfg(), &cmds);
        assert_eq!(all.iter().map(|(r, _)| r.title.as_str()).collect::<Vec<_>>(), vec!["Themes", "Apply system", "!arch", "!yt"]);
        assert!(matches!(all[2].1.action, Action::Complete(ref s) if s == "!arch "));
        let ready = bang_results("!arch ", &cfg(), &cmds);
        assert!(matches!(ready[0].1.action, Action::Web(_)) && ready[0].0.title == "Search !arch");
        assert!(
            matches!(bang_results("!yt café & +", &cfg(), &cmds)[0].1.action, Action::Web(ref u) if u == "https://youtube.com/results?search_query=caf%C3%A9%20%26%20%2B")
        );
        assert!(matches!(bang_results("!g rust", &cfg(), &cmds)[0].1.action, Action::Web(ref u) if u == "https://duckduckgo.com/?q=%21g%20rust"));
        assert!(web_search_result("?", &cfg()).is_empty());
        assert!(matches!(web_search_result("?hello world", &cfg())[0].1.action, Action::Web(ref u) if u == "https://duckduckgo.com/?q=hello%20world"));
    }
}
