//! Search providers and their actions. The desktop and command indexes stay
//! stable between keystrokes. Each result travels with its activation action.

use std::{collections::HashMap, rc::Rc};

use slint::{Image, VecModel};

use super::{apps, bangs, calc};
use crate::core::{hyprland, icon_theme, settings};
use crate::themes::{self, library::Library};
use crate::{LauncherResult, LauncherWindow};

pub(super) enum Action {
    App(usize),
    Hidden(usize),
    Window(usize),
    CalcCopy(String),
    Command(&'static str),
    Web(String),
    Complete(String),
    NonActivatable,
}

pub(super) struct Entry {
    pub action: Action,
    pub completion: Option<String>,
}

enum Source {
    Command(usize),
    Window { index: usize, title: String, subtitle: String, icon: String },
    Hidden(usize),
}

#[derive(Default)]
pub(super) struct Search {
    pub apps: Vec<apps::App>,
    pub windows: Vec<hyprland::OpenWindow>,
    pub usage: HashMap<String, f64>,
    pub shown: Vec<Entry>,
    pub model: Rc<VecModel<LauncherResult>>,
    query: String,
    commands: Vec<bangs::CommandSpec>,
    extras: Vec<apps::Extra<Source>>,
    icons: HashMap<String, Option<Image>>,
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

fn built_in_commands() -> Vec<bangs::CommandSpec> {
    let mut cmds = vec![
        bangs::CommandSpec {
            bang: "theme",
            title: "Themes".into(),
            detail: "Pick a theme, then its wallpaper".into(),
            icon: "palette",
            keywords: "wallpaper background color scheme palette appearance speshell",
        },
        bangs::CommandSpec {
            bang: "apply",
            title: "Apply system".into(),
            detail: "Bring this machine to what its modules declare".into(),
            icon: "check",
            keywords: "speshell modules packages install services dotfiles config sync pacman paru",
        },
        bangs::CommandSpec {
            bang: "update",
            title: "Update system".into(),
            detail: "Update every package, then apply your modules".into(),
            icon: "refresh",
            keywords: "speshell upgrade packages pacman paru aur",
        },
    ];
    if settings::get().appearance.draw_wallpaper {
        let active_id = themes::active().id.clone();
        let lib = Library::scan();
        if lib.wallpaper_count(&active_id) > 1 {
            cmds.push(bangs::CommandSpec {
                bang: "wallpaper",
                title: "Wallpapers".into(),
                detail: format!("Pick another wallpaper of {}", lib.theme(&active_id).name),
                icon: "photo",
                keywords: "background picture image appearance",
            });
        }
    }
    if hyprland::running() && crate::display::monitors::can_mirror() {
        let (title, detail) = if crate::display::monitors::mirrored() {
            ("Stop mirroring", "Extend the displays again")
        } else {
            ("Mirror displays", "Show this display on all of them")
        };
        cmds.push(bangs::CommandSpec { bang: "mirror", title: title.into(), detail: detail.into(), icon: "display", keywords: "display monitor screen" });
    }
    cmds
}

type ResultRow = (LauncherResult, Entry);

fn row(title: &str, subtitle: &str, symbol: &str, badge: &str, action: Action) -> ResultRow {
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
    (result, Entry { action, completion: None })
}

fn bang(item: bangs::BangItem) -> ResultRow {
    let action = if item.complete_on_activate {
        Action::Complete(item.completion.clone().unwrap_or_default())
    } else {
        match item.kind {
            bangs::BangKind::Command(name) => Action::Command(name),
            bangs::BangKind::Web(url) => Action::Web(url),
        }
    };
    let (result, mut entry) = row(&item.title, &item.subtitle, item.symbol, item.badge, action);
    entry.completion = item.completion;
    (result, entry)
}

impl Search {
    pub fn open(&mut self, window: &LauncherWindow) {
        if self.apps.is_empty() {
            self.apps = apps::load();
        }
        self.usage = apps::usage();
        self.windows.clear();
        self.extras.clear();
        self.query.clear();
        self.refresh(window);
    }

    pub fn refresh(&mut self, window: &LauncherWindow) {
        self.commands = built_in_commands();
        self.extras.retain(|e| !matches!(e.item, Source::Command(_)));
        for (i, cmd) in self.commands.iter().enumerate() {
            self.extras.push(apps::Extra::new(
                Source::Command(i),
                format!("command:{}", cmd.bang),
                &cmd.title,
                "",
                &format!("{} {}", cmd.bang, cmd.keywords),
                0.0,
            ));
        }
        self.publish(window);
    }

    pub fn update_windows(&mut self, windows: Vec<hyprland::OpenWindow>, clients: &serde_json::Value, window: &LauncherWindow) {
        self.windows = windows;
        self.extras.retain(|e| matches!(e.item, Source::Command(_)));
        for (index, w) in self.windows.iter().enumerate() {
            let app = apps::match_entry(&self.apps, &w.app_class).map(|i| &self.apps[i]);
            let name = app.map(|a| a.name.as_str()).unwrap_or(&w.app_class);
            let workspace = if w.special { "Scratchpad".into() } else { format!("Workspace {}", w.workspace_name) };
            let id = app.map(|a| a.id.clone()).unwrap_or_else(|| format!("window:{}", w.app_class));
            let source = Source::Window {
                index,
                icon: app.map(|a| a.icon.clone()).unwrap_or_else(|| w.app_class.clone()),
                title: if w.title.is_empty() { name.to_owned() } else { w.title.clone() },
                subtitle: if w.title.is_empty() { workspace } else { format!("{name}  ·  {workspace}") },
            };
            self.extras.push(apps::Extra::new(source, id, name, &w.title, &w.app_class, 1.0 + 1.0 / (index as f64 + 1.0)));
        }
        for index in crate::bar::tray::hidden_apps(&self.apps, clients) {
            let app = &self.apps[index];
            self.extras.push(apps::Extra::new(Source::Hidden(index), app.id.clone(), &app.name, "", "", 1.0));
        }
        self.publish(window);
    }

    fn hit(&mut self, hit: apps::Hit) -> ResultRow {
        let (title, subtitle, icon, badge, action) = match hit {
            apps::Hit::App(i) => {
                let app = &self.apps[i];
                (app.name.as_str(), app.subtitle.as_str(), &app.icon, "APP", Action::App(i))
            }
            apps::Hit::Extra(i) => match &self.extras[i].item {
                Source::Command(i) => return bang(bangs::command_item(&self.commands[*i])),
                Source::Window { index, title, subtitle, icon } => (title.as_str(), subtitle.as_str(), icon, "WINDOW", Action::Window(*index)),
                Source::Hidden(i) => {
                    let app = &self.apps[*i];
                    (app.name.as_str(), "Hidden in the tray", &app.icon, "WINDOW", Action::Hidden(*i))
                }
            },
        };
        let (mut result, entry) = row(title, subtitle, "apps", badge, action);
        if !icon.is_empty() {
            let image =
                self.icons.entry(icon.clone()).or_insert_with(|| icon_theme::find(icon, apps::ICON_PX, None).and_then(|p| Image::load_from_path(&p).ok()));
            if let Some(image) = image {
                result.icon = image.clone();
                result.has_icon = true;
            }
        }
        (result, entry)
    }

    fn results(&mut self, config: &settings::Launcher) -> Vec<ResultRow> {
        let trimmed = self.query.trim();
        if trimmed.starts_with('!') {
            return bangs::bang_results(&self.query, config, &self.commands).into_iter().map(bang).collect();
        }
        if trimmed.starts_with('?') {
            return bangs::search_result(trimmed, config).into_iter().map(bang).collect();
        }
        match calc::evaluate(trimmed) {
            calc::CalcResult::Ok { expression, result } => {
                let subtitle = format!("{expression}  ·  Enter to copy");
                return vec![row(&result, &subtitle, "calculator", "CALC", Action::CalcCopy(result.clone()))];
            }
            calc::CalcResult::Err { error, .. } => return vec![row("Invalid expression", &error, "alert", "CALC", Action::NonActivatable)],
            calc::CalcResult::NotCandidate => {}
        }
        let hits = apps::search_with_extras(&self.apps, &self.extras, trimmed, &self.usage, 100);
        if hits.is_empty() && !trimmed.is_empty() {
            return bangs::search_result(trimmed, config).into_iter().map(bang).collect();
        }
        hits.into_iter().map(|hit| self.hit(hit)).collect()
    }

    pub fn run(&mut self, query: &str, window: &LauncherWindow) {
        query.clone_into(&mut self.query);
        self.publish(window);
    }

    fn publish(&mut self, window: &LauncherWindow) {
        let (rows, shown): (Vec<_>, Vec<_>) = self.results(&settings::get().launcher).into_iter().unzip();
        window.set_mixed_kinds(rows.first().is_some_and(|first| rows.iter().any(|r| r.badge != first.badge)));
        window.set_empty_message(empty_message(&self.query).into());
        self.shown = shown;
        self.model.set_vec(rows);
    }
}
