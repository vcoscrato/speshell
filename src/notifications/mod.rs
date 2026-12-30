//! Notifications: D-Bus server, toasts, history panel, Do Not Disturb, and Speshell notices.
//! The server runs whether or not config.ini is valid, so no app's notification is lost.

pub mod osd;
mod server;
mod toasts;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use slint::{Image, Model, ModelRc, SharedString, VecModel};

use crate::bar::panels;
use crate::core::icon_theme::{self, Decoded};
use crate::core::{Task, compositor, files, ipc, paths, settings, spawn, windows};
use crate::launcher::{
    Ask,
    apps::{self, App},
};
use crate::{Action, ButtonKind, NotificationItem, NotificationsState, PanelName, Toast};
use server::{Incoming, Picture, Reason};

const HISTORY: usize = 50;
const NOTICE: Duration = Duration::from_secs(8);
/// How long a toast takes to fade and the others to close up: the delay and the time of `ToastCard.room`.
const LEAVE: Duration = Duration::from_millis(300);
const PICTURE: u32 = 64;
const PICTURES_KEPT: usize = 256;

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

struct Shown {
    serial: u64,
    note: Note,
    /// How long it shows and when it goes; None stays until it's closed.
    timed: Option<(Duration, Instant)>,
    epoch: i32,
    /// Over, and only fading away.
    leaving: bool,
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

impl State {
    /// The time the toasts go by.
    fn now(&self) -> Instant {
        self.held.unwrap_or_else(Instant::now)
    }

    /// The toasts that aren't over.
    fn standing(&self) -> impl Iterator<Item = &Shown> {
        self.toasts.iter().filter(|t| !t.leaving)
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static HISTORY_MODEL: Rc<VecModel<NotificationItem>> = Rc::new(VecModel::default());
    static TOAST_MODEL: Rc<VecModel<Toast>> = Rc::new(VecModel::default());
    static EXPIRY: slint::Timer = slint::Timer::default();
    static AGES: slint::Timer = slint::Timer::default();
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

// ── Text ──────────────────────────────────────────────────────

fn compact(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn plain(text: &str) -> String {
    const TAGS: &[&str] = &["b", "i", "u", "s", "a", "img", "br", "p", "span", "tt", "big", "small", "sub", "sup", "em", "strong"];
    const ENTITIES: &[(&str, char)] = &[("&amp;", '&'), ("&lt;", '<'), ("&gt;", '>'), ("&quot;", '"'), ("&apos;", '\'')];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(['<', '&']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if rest.starts_with('<') {
            if let Some(end) = rest.find('>') {
                let tag = rest[1..end].trim_start_matches('/').split([' ', '/', '\t', '\n']).next().unwrap_or("").to_ascii_lowercase();
                if TAGS.contains(&tag.as_str()) {
                    if tag == "br" {
                        out.push('\n');
                    }
                    rest = &rest[end + 1..];
                    continue;
                }
            }
            out.push('<');
            rest = &rest[1..];
        } else if let Some((entity, c)) = ENTITIES.iter().find(|(e, _)| rest.starts_with(e)) {
            out.push(*c);
            rest = &rest[entity.len()..];
        } else if let Some(c) = rest
            .strip_prefix("&#")
            .and_then(|r| r.split_once(';'))
            .and_then(|(n, _)| n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok()))
            .and_then(char::from_u32)
        {
            out.push(c);
            rest = &rest[rest.find(';').unwrap_or(0) + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// What a notification's row and toast say.
#[derive(Clone)]
struct Text {
    app: SharedString,
    summary: SharedString,
    body: SharedString,
    /// The one line under the summary while the row is closed.
    line: SharedString,
    /// Whether the app gave a summary; else another text stands in for it.
    titled: bool,
}

impl Text {
    fn new(app: &str, summary: &str, body: &str) -> Self {
        let (app, title, flat) = (compact(app), compact(summary), compact(body));
        let shown = [&title, &flat, &app].into_iter().find(|t| !t.is_empty()).map_or("Notification", String::as_str).into();
        let (body, line) = if title.is_empty() || flat.is_empty() || flat == title { ("", &app) } else { (body.trim(), &flat) };
        Self { summary: shown, body: body.into(), line: line.into(), titled: !title.is_empty(), app: app.as_str().into() }
    }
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

fn entry(state: &State, n: &Note) -> Option<Rc<App>> {
    if n.notice() {
        return None;
    }
    n.names.iter().find_map(|name| state.entries.get(name).cloned().flatten()).filter(|e| e.id != "speshell")
}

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

fn toast_row(state: &State, t: &Shown) -> Toast {
    let remaining = t.timed.map_or(1.0, |(d, ends)| ends.saturating_duration_since(state.now()).as_secs_f32() / d.as_secs_f32().max(0.001));
    let actions: Vec<Action> = t
        .note
        .actions
        .iter()
        .map(|(id, text)| Action {
            id: id.as_str().into(),
            text: text.as_str().into(),
            icon: SharedString::new(),
            kind: ButtonKind::Secondary,
            disabled: false,
        })
        .collect();
    Toast {
        item: item(state, &t.note),
        actions: ModelRc::from(Rc::new(VecModel::from(actions))),
        clickable: t.note.default_action || entry(state, &t.note).is_some(),
        timed: t.timed.is_some(),
        running: t.timed.is_some() && state.held.is_none(),
        remaining: remaining.clamp(0.0, 1.0),
        duration: t.timed.map_or(0, |(d, _)| d.as_millis() as i64),
        epoch: t.epoch,
        leaving: t.leaving,
    }
}

fn from_bottom() -> bool {
    settings::get().bar.position != settings::BarPosition::Bottom
}

fn row_of(i: usize, len: usize) -> usize {
    if from_bottom() { len - 1 - i } else { i }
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

/// Shows what changed in `key`, advancing any refreshed toast's epoch so Slint resets `since`.
fn refresh(key: &str) {
    let (hist, toasts) = with(|s| {
        let hist = s.history.iter().any(|n| n.key == key);
        let len = s.toasts.len();
        let updated: Vec<_> = (0..len)
            .filter_map(|i| {
                if s.toasts[i].note.key != key {
                    return None;
                }
                s.toasts[i].epoch += 1;
                Some((row_of(i, len), toast_row(s, &s.toasts[i])))
            })
            .collect();
        (hist, updated)
    });
    if hist {
        sync_history();
    }
    TOAST_MODEL.with(|m| toasts.into_iter().for_each(|(i, row)| m.set_row_data(i, row)));
}

fn refresh_toasts() {
    let rows: Vec<(usize, Toast)> = with(|s| s.toasts.iter().enumerate().map(|(i, t)| (row_of(i, s.toasts.len()), toast_row(s, t))).collect());
    TOAST_MODEL.with(|m| rows.into_iter().for_each(|(i, row)| m.set_row_data(i, row)));
}

fn rebuild_toasts() {
    let rows: Vec<Toast> = with(|s| {
        s.toasts.iter_mut().for_each(|t| t.epoch += 1);
        let mut rows: Vec<Toast> = s.toasts.iter().map(|t| toast_row(s, t)).collect();
        if from_bottom() {
            rows.reverse();
        }
        rows
    });
    TOAST_MODEL.with(|m| m.set_vec(rows));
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

// ── Toasts ────────────────────────────────────────────────────

fn timeout_for(asked: i32, urgency: u8) -> Option<Duration> {
    match asked {
        0 => None,
        ms if ms > 0 => Some(Duration::from_millis(ms as u64)),
        _ => Some(Duration::from_millis(match urgency {
            2 => 10_000,
            0 => 3_000,
            _ => 5_000,
        })),
    }
}

pub fn do_not_disturb() -> bool {
    with(|s| s.dnd)
}

pub fn shows_toast(critical: bool) -> bool {
    !do_not_disturb() || critical
}

fn push_toast(note: Note, duration: Option<Duration>) {
    let (index, row) = with(|s| {
        s.serial += 1;
        let toast = Shown { serial: s.serial, note, timed: duration.map(|d| (d, s.now() + d)), epoch: 0, leaving: false };
        let row = toast_row(s, &toast);
        s.toasts.push(toast);
        (row_of(s.toasts.len() - 1, s.toasts.len()), row)
    });
    TOAST_MODEL.with(|m| m.insert(index, row));
    let max = settings::get().notifications.max_visible;
    if max > 0 {
        let evicted: Vec<u64> = with(|s| s.standing().take(s.standing().count().saturating_sub(max as usize)).map(|t| t.serial).collect());
        for serial in evicted {
            leave(serial, Some(Reason::Expired));
        }
    }
    toasts::show();
    schedule();
}

/// Ends a toast, which fades away before its row goes.
fn leave(serial: u64, reason: Option<Reason>) {
    let Some((id, index, row)) = with(|s| {
        let i = s.toasts.iter().position(|t| t.serial == serial && !t.leaving)?;
        let toast = &mut s.toasts[i];
        toast.leaving = true;
        toast.epoch += 1;
        // Its button or its cross was clicked.
        if matches!(reason, None | Some(Reason::Dismissed))
            && let Some(n) = s.history.iter_mut().find(|n| n.key == toast.note.key)
        {
            n.unseen = false;
        }
        let row = toast_row(s, &s.toasts[i]);
        if s.standing().next().is_none() {
            s.held = None;
        }
        Some((s.toasts[i].note.id, row_of(i, s.toasts.len()), row))
    }) else {
        return;
    };
    TOAST_MODEL.with(|m| m.set_row_data(index, row));
    if let Some(reason) = reason
        && id != 0
    {
        server::closed(id, reason);
    }
    if crate::themes::fx::host::frame_rate().is_some() {
        slint::Timer::single_shot(LEAVE, move || remove(serial));
    } else {
        remove(serial);
    }
    publish_state();
    schedule();
}

fn remove(serial: u64) {
    let Some((index, empty)) = with(|s| {
        let i = s.toasts.iter().position(|t| t.serial == serial)?;
        let index = row_of(i, s.toasts.len());
        s.toasts.remove(i);
        Some((index, s.toasts.is_empty()))
    }) else {
        return;
    };
    TOAST_MODEL.with(|m| m.remove(index));
    if empty {
        toasts::hide();
    }
}

fn has_toasts() -> bool {
    with(|s| s.standing().next().is_some())
}

fn live(key: &str) -> Option<u64> {
    with(|s| s.standing().find(|t| t.note.key == key).map(|t| t.serial))
}

fn schedule() {
    let next = with(|s| if s.held.is_some() { None } else { s.standing().filter_map(|t| t.timed).map(|(_, ends)| ends).min() });
    EXPIRY.with(|timer| match next {
        Some(at) => timer.start(slint::TimerMode::SingleShot, at.saturating_duration_since(Instant::now()).max(Duration::from_millis(1)), expire_due),
        None => timer.stop(),
    });
}

fn expire_due() {
    let now = Instant::now() + Duration::from_millis(5);
    let due: Vec<u64> = with(|s| s.standing().filter(|t| t.timed.is_some_and(|(_, ends)| ends <= now)).map(|t| t.serial).collect());
    for serial in due {
        leave(serial, Some(Reason::Expired));
    }
    schedule();
}

fn hold(on: bool) {
    let changed = with(|s| {
        if s.held.is_some() == on || (on && s.standing().next().is_none()) {
            return false;
        }
        match s.held.take() {
            None => s.held = Some(Instant::now()),
            Some(since) => {
                for t in &mut s.toasts {
                    if let Some((_, ends)) = &mut t.timed {
                        *ends += since.elapsed();
                        t.epoch += 1;
                    }
                }
            }
        }
        true
    });
    if changed {
        refresh_toasts();
        schedule();
    }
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
        text: Text::new(&n.app, &n.summary, &plain(&n.body)),
        critical: n.urgency == 2,
        time: SystemTime::now(),
        picture: None,
        actions: actions.into_iter().map(|(key, label)| (key, if label.trim().is_empty() { "Action".into() } else { label })).collect(),
        on_action: None,
        default_action: !default_action.is_empty(),
        resident: n.resident,
        unseen: !in_sight(),
    };
    let duration = timeout_for(n.timeout, n.urgency);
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
        schedule();
    } else {
        if let Some(old) = with(|s| s.history.iter().find(|h| h.key == note.key).and_then(|h| h.picture.clone())) {
            note.picture = Some(old);
        }
        if !n.transient {
            prepend_history(note.clone());
        }
        if shows_toast(note.critical) {
            push_toast(note.clone(), duration);
        } else {
            server::closed(n.id, Reason::Expired);
        }
    }
    fetch_picture(&note.key, n.pictures, 0);
    if let Some(icon) = with(|s| entry(s, &note)).map(|e| e.icon.clone()).filter(|i| !i.is_empty()) {
        fetch_picture(&note.key, vec![Picture::Named(icon)], 1);
    }
    find_entries(&note.names);
}

fn close_from_app(id: u32) {
    if let Some(serial) = live(&id.to_string()) {
        leave(serial, Some(Reason::Closed));
    }
}

pub fn notice(id: &str, summary: &str, body: &str, always_show: bool, critical: bool) {
    let note = Note::internal(format!("internal:{id}"), summary, body, critical, Vec::new(), None);
    // First, as it marks what it leaves in the history as seen.
    dismiss_notice(id);
    prepend_history(note.clone());
    if always_show || shows_toast(critical) {
        push_toast(note, (!critical).then_some(NOTICE));
    }
}

/// Shows a toast that the history doesn't keep. Its id is for `dismiss_notice`.
pub fn toast(summary: &str, body: &str, actions: &[(&str, &str)], on_action: Option<OnAction>) -> String {
    toast_for(Some(Duration::from_secs(5)), summary, body, actions, on_action)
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
    push_toast(Note::internal(format!("internal:{id}"), summary, body, false, actions, on_action), time);
    id
}

pub fn dismiss_notice(id: &str) {
    if let Some(serial) = live(&format!("internal:{id}")) {
        leave(serial, None);
    }
}

// ── Pictures & Apps ───────────────────────────────────────────

fn resolve(name: &str) -> Option<PathBuf> {
    match paths::from_file_url(name) {
        Some(path) => Some(path).filter(|p| p.is_file()),
        None => icon_theme::find(name, apps::ICON_PX, None),
    }
}

fn load_pixels(width: u32, height: u32, rowstride: usize, alpha: bool, data: &[u8]) -> Option<Decoded> {
    let channels = if alpha { 4 } else { 3 };
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for row in data.chunks(rowstride).take(height as usize) {
        for px in row[..(width as usize * channels).min(row.len())].chunks_exact(channels) {
            rgba.extend_from_slice(&px[..3]);
            rgba.push(if alpha { px[3] } else { 255 });
        }
    }
    Some(icon_theme::pixels(image::RgbaImage::from_raw(width, height, rgba)?, PICTURE))
}

fn fetch_picture(key: &str, sources: Vec<Picture>, rank: u8) {
    if sources.is_empty() {
        return;
    }
    let slot = (key.to_string(), rank);
    if let Some(Picture::Named(name)) = sources.first()
        && let Some(image) = with(|s| s.pictures.get(name).cloned())
    {
        with(|s| s.fetching.remove(&slot));
        return set_picture(key, image, rank);
    }
    let fetch = {
        let slot = slot.clone();
        spawn(async move {
            let found = blocking::unblock(move || {
                sources.iter().find_map(|source| match source {
                    Picture::Pixels { width, height, rowstride, alpha, data } => load_pixels(*width, *height, *rowstride, *alpha, data).map(|f| (None, f)),
                    Picture::Named(name) => resolve(name).and_then(|p| icon_theme::decode_file(&p, PICTURE)).map(|f| (Some(name.clone()), f)),
                })
            })
            .await;
            with(|s| s.fetching.remove(&slot));
            let Some((name, Some(image))) = found.map(|(name, decoded)| (name, decoded.into_image())) else { return };
            if let Some(name) = name {
                with(|s| {
                    if s.pictures.len() >= PICTURES_KEPT {
                        s.pictures.clear();
                    }
                    s.pictures.insert(name, image.clone())
                });
            }
            set_picture(&slot.0, image, rank);
        })
    };
    with(|s| s.fetching.insert(slot, fetch));
}

fn set_picture(key: &str, image: Image, rank: u8) {
    let changed = with(|s| {
        let mut changed = false;
        for n in s.history.iter_mut().filter(|n| n.key == key).chain(s.toasts.iter_mut().filter(|t| t.note.key == key).map(|t| &mut t.note)) {
            if n.picture.as_ref().is_none_or(|(_, r)| rank <= *r) {
                n.picture = Some((image.clone(), rank));
                changed = true;
            }
        }
        changed
    });
    if changed {
        refresh(key);
    }
}

fn find_entries(names: &[String]) {
    let new: Vec<String> = with(|s| {
        let new: Vec<_> = names.iter().filter(|n| !s.entries.contains_key(*n)).cloned().collect();
        s.entries.extend(new.iter().map(|n| (n.clone(), None)));
        new
    });
    if new.is_empty() {
        return;
    }
    let _ = slint::spawn_local(async move {
        let apps = apps::current().await;
        for name in new {
            match apps::match_entry(&apps, &name) {
                Some(i) => found_entry(name, apps[i].clone()),
                // It may be installed later.
                None => with(|s| _ = s.entries.remove(&name)),
            }
        }
    });
}

fn found_entry(name: String, found: App) {
    let keys: Vec<(String, Option<String>)> = with(|s| {
        s.entries.insert(name.clone(), Some(Rc::new(found)));
        let mut seen = HashSet::new();
        s.history
            .iter()
            .chain(s.toasts.iter().map(|t| &t.note))
            .filter(|n| n.names.contains(&name) && seen.insert(n.key.clone()))
            .map(|n| (n.key.clone(), entry(s, n).filter(|_| n.picture.is_none()).map(|e| e.icon.clone()).filter(|i| !i.is_empty())))
            .collect()
    });
    for (key, icon) in keys {
        refresh(&key);
        if let Some(icon) = icon {
            fetch_picture(&key, vec![Picture::Named(icon)], 1);
        }
    }
}

fn go_to(app: Rc<App>, after_action: bool) {
    let _ = slint::spawn_local(async move {
        let classes: Vec<String> = [app.id.clone(), app.wm_class.clone()].into_iter().filter(|c| !c.is_empty()).collect();
        if compositor::focus_app(&classes).await {
            return;
        }
        if !after_action {
            app.launch();
            return;
        }
        async_io::Timer::after(Duration::from_millis(1500)).await;
        if compositor::focus_app(&classes).await {
            return;
        }
        if crate::bar::tray::is_hidden_app(&app).await {
            app.launch();
        }
    });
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
        go_to(app, default);
    }
}

fn go(key: &str) {
    if let Some(app) = with(|s| s.history.iter().find(|n| n.key == key).and_then(|n| entry(s, n))) {
        panels::close();
        go_to(app, false);
    }
}

fn state_path() -> PathBuf {
    paths::data_dir().join("notifications.json")
}

pub fn set_dnd(on: bool) {
    with(|s| s.dnd = on);
    publish_state();
    if let Err(e) = files::write_atomic(&state_path(), serde_json::json!({ "dndEnabled": on }).to_string()) {
        eprintln!("speshell: could not save Do Not Disturb: {e}");
    }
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
        s.dnd = std::fs::read_to_string(state_path())
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .is_some_and(|v| v["dndEnabled"] == true);
    });
    let (history, toasts) = (HISTORY_MODEL.with(Rc::clone), TOAST_MODEL.with(Rc::clone));
    windows::publish("notifications", move |w| {
        crate::slint_set!(w.global::<crate::Notifications>(),
            set_history => ModelRc::from(history.clone()), set_toasts => ModelRc::from(toasts.clone()),
            on_toggle_group => toggle_group,
            on_set_dnd => set_dnd, on_clear => clear_history, on_remove => |k| remove_history(&k),
            on_go => |k| go(&k), on_activate => |k| activate(&k), on_hold => hold,
            on_action => |k, id| if let Some(s) = live(&k) { invoke(s, id.into()); },
            on_dismiss => |k| if let Some(s) = live(&k) { leave(s, Some(Reason::Dismissed)); },
        );
    });
    publish_state();
    toasts::start();
    osd::start();
    server::start();
    let corner = std::cell::Cell::new(from_bottom());
    settings::on_change(move |_| {
        if corner.replace(from_bottom()) != from_bottom() {
            rebuild_toasts();
            toasts::place();
        }
    });
    settings::on_phase(|| {
        let (text, tone) = settings::feedback();
        if tone != crate::Tone::Error || text.is_empty() {
            with(|s| s.told.clear());
        } else if with(|s| std::mem::replace(&mut s.told, text.clone()) != text) {
            notice("config", "Speshell config", &text, false, false);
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
