//! Notifications: D-Bus server, toasts, history panel, Do Not Disturb, and Speshell notices.
//! The server runs whether or not config.ini is valid, so no app's notification is lost.

pub mod osd;
mod pictures;
mod server;
pub mod text;
mod toasts;

use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use slint::{Image, ModelRc, SharedString, VecModel};

use crate::bar::panels;
use crate::core::{Task, apps::App, files, ipc, paths, settings, windows};
use crate::launcher::Ask;
use crate::{NotificationItem, NotificationsState, PanelName};
use pictures::entry;
use server::{Incoming, Picture, Reason, Urgency};
use text::Text;
use toasts::{Shown, leave, live};

const HISTORY: usize = 50;
const NOTICE: Duration = Duration::from_secs(8);
const TOAST: Duration = Duration::from_secs(5);

pub type OnAction = Rc<dyn Fn(&str)>;

#[derive(Clone)]
struct Note {
    key: String,
    id: u32,
    names: Vec<String>,
    text: Text,
    critical: bool,
    time: SystemTime,
    /// Picture and rank: 0 from the notification, 1 from its app's desktop entry.
    picture: Option<(Image, u8)>,
    actions: Vec<(String, String)>,
    on_action: Option<OnAction>,
    default_action: bool,
    resident: bool,
    /// Came while the list wasn't in sight, and nobody has looked at it or acted on it since.
    unseen: bool,
}

impl Note {
    fn notice(&self) -> bool {
        self.id == 0
    }

    fn internal(key: String, summary: &str, body: &str, critical: bool, actions: Vec<(String, String)>, on_action: Option<OnAction>) -> Self {
        Self {
            key,
            id: 0,
            names: Vec::new(),
            text: Text::new("Speshell", summary, body),
            critical,
            time: SystemTime::now(),
            picture: None,
            actions,
            on_action,
            default_action: false,
            resident: false,
            unseen: false,
        }
    }
}

#[derive(Default)]
struct State {
    history: Vec<Note>,
    open_group: String,
    toasts: Vec<Shown>,
    dnd: bool,
    /// Since when the pointer holds the toasts: their time stands still.
    held: Option<Instant>,
    serial: u64,
    /// The apps found behind the names in notifications; None while one is looked up.
    entries: HashMap<String, Option<Rc<App>>>,
    pictures: HashMap<String, Image>,
    /// Pictures on their way, by note and rank: a newer one takes the older one's place.
    fetching: HashMap<(String, u8), Task>,
    told: String,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static HISTORY_MODEL: Rc<VecModel<NotificationItem>> = Rc::new(VecModel::default());
    static AGES: slint::Timer = slint::Timer::default();
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with_borrow_mut(f)
}

pub fn ago(time: SystemTime) -> String {
    let seconds = SystemTime::now().duration_since(time).map_or(0, |d| d.as_secs());
    match seconds {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", seconds / 60),
        3600..86400 => format!("{} h ago", seconds / 3600),
        _ => format!("{} d ago", seconds / 86400),
    }
}

// ── Rows & Models ─────────────────────────────────────────────

fn item(state: &State, n: &Note) -> NotificationItem {
    NotificationItem {
        key: n.key.as_str().into(),
        app: n.text.app.clone(),
        summary: n.text.summary.clone(),
        body: n.text.body.clone(),
        line: n.text.line.clone(),
        age: ago(n.time).into(),
        picture: n.picture.as_ref().map(|p| p.0.clone()).unwrap_or_default(),
        notice: n.notice(),
        critical: n.critical,
        goes: entry(state, n).is_some(),
        ..Default::default()
    }
}

fn publish_state() {
    let state = with(|s| NotificationsState { dnd: s.dnd, count: s.history.len() as i32, unseen: s.history.iter().any(|n| n.unseen) });
    windows::publish("notifications.state", move |w| w.global::<crate::Notifications>().set_state(state.clone()));
}

// Keep individual history records and toasts intact. Only collapse adjacent,
// non-critical repeats from the same app in a short burst.
fn same_group(newer: &Note, older: &Note) -> bool {
    !newer.critical
        && !older.critical
        && !newer.text.app.is_empty()
        && newer.text.app == older.text.app
        && newer.names == older.names
        && newer.text.titled
        && older.text.titled
        && newer.text.summary == older.text.summary
        && newer.time.duration_since(older.time).unwrap_or_else(|e| e.duration()) <= Duration::from_secs(300)
}

fn history_rows(s: &State) -> Vec<NotificationItem> {
    let mut rows = Vec::new();
    for group in s.history.chunk_by(same_group) {
        let mut row = item(s, &group[0]);
        if group.len() > 1 {
            // Use the oldest key so a burst can grow without closing an open group.
            row.group = group[group.len() - 1].key.as_str().into();
            row.group_count = group.len() as i32;
            row.group_open = row.group.as_str() == s.open_group;
        }
        let open = row.group_open;
        rows.push(row);
        if open {
            rows.extend(group[1..].iter().map(|n| item(s, n)));
        }
    }
    rows
}

fn sync_history() {
    let rows = with(|s| history_rows(s));
    HISTORY_MODEL.with(|m| crate::components::sync_rows(m, rows));
    publish_state();
}

/// Whether the list is there to read, so that what comes is no news.
fn in_sight() -> bool {
    panels::showing() == PanelName::Notifications
}

/// Takes the bell's dot away once the list is in sight.
pub fn follow() {
    if in_sight() {
        with(|s| s.history.iter_mut().for_each(|n| n.unseen = false));
        publish_state();
    }
}

/// Shows what changed in `key`, in the history and on its toast.
fn refresh(key: &str) {
    if with(|s| s.history.iter().any(|n| n.key == key)) {
        sync_history();
    }
    toasts::refresh(key);
}

fn prepend_history(mut note: Note) {
    note.unseen = !in_sight();
    with(|s| {
        s.history.retain(|n| n.key != note.key);
        s.history.insert(0, note);
        s.history.truncate(HISTORY);
    });
    sync_history();
}

fn remove_history(key: &str) {
    if with(|s| {
        let len = s.history.len();
        s.history.retain(|n| n.key != key);
        s.history.len() != len
    }) {
        sync_history();
    }
}

fn clear_history() {
    with(|s| s.history.clear());
    sync_history();
}

fn toggle_group(key: SharedString) {
    with(|s| s.open_group = if key.as_str() == s.open_group { String::new() } else { key.into() });
    sync_history();
}

pub fn do_not_disturb() -> bool {
    with(|s| s.dnd)
}

pub fn shows_toast(critical: bool) -> bool {
    !do_not_disturb() || critical
}

// ── Incoming ──────────────────────────────────────────────────

fn names(desktop_entry: &str, app: &str) -> Vec<String> {
    [desktop_entry, app].iter().map(|n| n.trim().trim_end_matches(".desktop").to_string()).filter(|n| !n.is_empty()).collect()
}

fn receive(n: Incoming) {
    let (actions, default_action): (Vec<_>, Vec<_>) = n.actions.into_iter().partition(|(key, _)| key != "default");
    let mut note = Note {
        key: n.id.to_string(),
        id: n.id,
        names: names(&n.desktop_entry, &n.app),
        text: Text::new(&n.app, &n.summary, &text::plain(&n.body)),
        critical: n.urgency == Urgency::Critical,
        time: SystemTime::now(),
        picture: None,
        actions: actions.into_iter().map(|(key, label)| (key, if label.trim().is_empty() { "Action".into() } else { label })).collect(),
        on_action: None,
        default_action: !default_action.is_empty(),
        resident: n.resident,
        unseen: !in_sight(),
    };
    let duration = toasts::timeout_for(n.timeout, n.urgency);
    let replaced = with(|s| {
        let timed = duration.map(|d| (d, s.now() + d));
        let Some(t) = s.toasts.iter_mut().find(|t| t.note.id == n.id && !t.leaving) else { return false };
        note.picture = t.note.picture.clone();
        (t.note, t.timed) = (note.clone(), timed);
        true
    });
    if replaced {
        let in_history = with(|s| {
            let Some(i) = s.history.iter().position(|h| h.key == note.key) else { return false };
            s.history[i] = note.clone();
            true
        });
        if !in_history && !n.transient {
            prepend_history(note.clone());
        }
        refresh(&note.key);
        toasts::schedule();
    } else {
        if let Some(old) = with(|s| s.history.iter().find(|h| h.key == note.key).and_then(|h| h.picture.clone())) {
            note.picture = Some(old);
        }
        if !n.transient {
            prepend_history(note.clone());
        }
        if shows_toast(note.critical) {
            toasts::push(note.clone(), duration);
        } else {
            server::closed(n.id, Reason::Expired);
        }
    }
    pictures::fetch(&note.key, n.pictures, 0);
    if let Some(icon) = with(|s| entry(s, &note)).map(|e| e.icon.clone()).filter(|i| !i.is_empty()) {
        pictures::fetch(&note.key, vec![Picture::Named(icon)], 1);
    }
    pictures::find_entries(&note.names);
}

fn close_from_app(id: u32) {
    if let Some(serial) = live(&id.to_string()) {
        leave(serial, Some(Reason::Closed));
    }
}

/// How much a notice of the shell's own matters.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    /// Do Not Disturb keeps it to the history.
    Usual,
    Always,
    /// It stays until it is dismissed too.
    Critical,
}

pub fn notice(id: &str, summary: &str, body: &str, weight: Weight) {
    let critical = weight == Weight::Critical;
    let note = Note::internal(format!("internal:{id}"), summary, body, critical, Vec::new(), None);
    // First, as it marks what it leaves in the history as seen.
    dismiss_notice(id);
    prepend_history(note.clone());
    if weight != Weight::Usual || shows_toast(critical) {
        toasts::push(note, (!critical).then_some(NOTICE));
    }
}

/// Shows a toast that the history doesn't keep. Its id is for `dismiss_notice`.
pub fn toast(summary: &str, body: &str) -> String {
    toast_for(Some(TOAST), summary, body, &[], None)
}

/// A toast with buttons, each an id for `on_action` and its text.
pub fn toast_with(summary: &str, body: &str, actions: &[(&str, &str)], on_action: impl Fn(&str) + 'static) -> String {
    toast_for(Some(TOAST), summary, body, actions, Some(Rc::new(on_action)))
}

/// A toast that stays until it is dismissed.
pub fn lasting_toast(summary: &str, body: &str) -> String {
    toast_for(None, summary, body, &[], None)
}

fn toast_for(time: Option<Duration>, summary: &str, body: &str, actions: &[(&str, &str)], on_action: Option<OnAction>) -> String {
    let id = with(|s| {
        s.serial += 1;
        format!("toast:{}", s.serial)
    });
    let actions = actions.iter().map(|(k, l)| ((*k).into(), (*l).into())).collect();
    toasts::push(Note::internal(format!("internal:{id}"), summary, body, false, actions, on_action), time);
    id
}

pub fn dismiss_notice(id: &str) {
    if let Some(serial) = live(&format!("internal:{id}")) {
        leave(serial, None);
    }
}

// ── User Actions & DND ────────────────────────────────────────

fn invoke(serial: u64, key: String) {
    let Some((id, resident, callback)) = with(|s| s.toasts.iter().find(|t| t.serial == serial).map(|t| (t.note.id, t.note.resident, t.note.on_action.clone())))
    else {
        return;
    };
    if !resident {
        leave(serial, None);
    }
    if id != 0 {
        toasts::token(move |token| server::invoked(id, key, token, !resident));
    } else if let Some(callback) = callback {
        callback(&key);
    }
}

fn activate(key: &str) {
    let Some(serial) = live(key) else { return };
    let (default, app) = with(|s| s.toasts.iter().find(|t| t.serial == serial).map(|t| (t.note.default_action, entry(s, &t.note)))).unwrap_or_default();
    if default {
        invoke(serial, "default".into());
    } else {
        leave(serial, Some(Reason::Dismissed));
    }
    if let Some(app) = app {
        pictures::go_to(app, default);
    }
}

fn go(key: &str) {
    if let Some(app) = with(|s| s.history.iter().find(|n| n.key == key).and_then(|n| entry(s, n))) {
        panels::close();
        pictures::go_to(app, false);
    }
}

fn state_path() -> PathBuf {
    paths::data_dir().join("notifications.json")
}

pub fn set_dnd(on: bool) {
    with(|s| s.dnd = on);
    publish_state();
    files::save_json(&state_path(), &json!({ "dndEnabled": on }));
}

/// What the launcher finds.
pub fn asks() -> Vec<Ask> {
    let set = |on| {
        set_dnd(on);
        Ok(())
    };
    vec![Ask::switch(if do_not_disturb() { "bell" } else { "bell-off" }, "Do Not Disturb", do_not_disturb(), set).words("dnd silence quiet notifications")]
}

fn command(args: &str) -> Option<String> {
    let mut words = args.split_whitespace();
    match (words.next().unwrap_or("list"), words.next()) {
        ("clear", _) => clear_history(),
        ("list", _) => {
            return Some(with(|s| s.history.iter().map(|n| format!("{}\t{}\t{}", n.key, n.text.app, n.text.summary)).collect::<Vec<_>>().join("\n")));
        }
        ("dnd", state) => {
            return ipc::switch(state.unwrap_or("get"), do_not_disturb(), |on| {
                set_dnd(on);
                Ok(())
            });
        }
        _ => return None,
    }
    Some(String::new())
}

pub const PANEL: panels::Panel = panels::Panel {
    name: PanelName::Notifications,
    id: "notifications",
    title: "Notifications",
    icon: "bell",
    description: "History and Do Not Disturb",
    words: "alerts history do not disturb dnd",
    available: || true,
    shown,
};

fn shown(shown: bool) {
    AGES.with(|timer| {
        if shown {
            with(|s| s.open_group.clear());
            sync_history();
            timer.start(slint::TimerMode::Repeated, Duration::from_secs(30), sync_history);
        } else {
            timer.stop();
        }
    });
}

pub const COMMAND: ipc::Command = ipc::Command::new("notifications", "[clear | list | dnd [on|off|toggle]]", command).early();

pub fn start() {
    with(|s| {
        s.dnd = files::read_json::<Value>(&state_path()).is_some_and(|v| v["dndEnabled"] == true);
    });
    let history = HISTORY_MODEL.with(Rc::clone);
    windows::publish("notifications", move |w| {
        crate::slint_set!(w.global::<crate::Notifications>(),
            set_history => ModelRc::from(history.clone()), set_toasts => toasts::rows(),
            on_toggle_group => toggle_group,
            on_set_dnd => set_dnd, on_clear => clear_history, on_remove => |k| remove_history(&k),
            on_go => |k| go(&k), on_activate => |k| activate(&k), on_hold => toasts::hold,
            on_action => |k, id| if let Some(s) = live(&k) { invoke(s, id.into()); },
            on_dismiss => |k| if let Some(s) = live(&k) { leave(s, Some(Reason::Dismissed)); },
        );
    });
    publish_state();
    toasts::start();
    osd::start();
    server::start();
    settings::on_phase(|| {
        let (text, tone) = settings::feedback();
        if tone != crate::Tone::Error || text.is_empty() {
            with(|s| s.told.clear());
        } else if with(|s| std::mem::replace(&mut s.told, text.clone()) != text) {
            notice("config", "Speshell config", &text, Weight::Usual);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(key: &str, title: &str) -> Note {
        Note::internal(key.into(), title, "Details", false, Vec::new(), None)
    }

    #[test]
    fn groups_only_adjacent_repeats_and_keeps_each_action_target() {
        let mut state = State { history: vec![note("3", "Saved"), note("2", "Saved"), note("1", "Reminder"), note("0", "Saved")], ..Default::default() };
        let rows = history_rows(&state);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].group_count, 2);
        state.open_group = rows[0].group.to_string();
        state.history.insert(0, note("4", "Saved"));
        let rows = history_rows(&state);
        assert!(rows[0].group_open);
        assert_eq!(rows.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(), ["4", "3", "2", "1", "0"]);
    }

    #[test]
    fn keeps_critical_unrelated_and_old_notifications_visible() {
        let mut a = note("a", "Saved");
        let b = note("b", "Saved");
        a.critical = true;
        assert!(!same_group(&a, &b));
        a.critical = false;
        a.text.app = "Another app".into();
        assert!(!same_group(&a, &b));
        a.text.app = b.text.app.clone();
        a.time = b.time + Duration::from_secs(301);
        assert!(!same_group(&a, &b));
    }
}
