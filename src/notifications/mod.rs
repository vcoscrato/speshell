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

use crate::core::icon_theme::{self, Decoded};
use crate::core::{compositor, files, ipc, paths, settings, windows};
use crate::launcher::apps::{self, App};
use crate::{Action, ButtonKind, NotificationItem, Toast};
use server::{Incoming, Picture, Reason};

const HISTORY: usize = 50;
const NOTICE: Duration = Duration::from_secs(8);
const PICTURE: u32 = 64;
const PICTURES_KEPT: usize = 256;

pub type OnAction = Rc<dyn Fn(&str)>;

#[derive(Clone)]
struct Note {
    key: String,
    id: u32,
    app: String,
    names: Vec<String>,
    summary: String,
    body: String,
    critical: bool,
    time: SystemTime,
    /// Picture and rank: 0 from the notification, 1 from its app's desktop entry.
    picture: Option<(Image, u8)>,
    actions: Vec<(String, String)>,
    on_action: Option<OnAction>,
    default_action: bool,
    resident: bool,
}

impl Note {
    fn notice(&self) -> bool {
        self.id == 0
    }

    fn internal(key: String, summary: &str, fallback: &str, body: &str, critical: bool, actions: Vec<(String, String)>, on_action: Option<OnAction>) -> Self {
        Self {
            key,
            id: 0,
            app: "Speshell".into(),
            names: Vec::new(),
            summary: if summary.is_empty() { fallback.into() } else { summary.into() },
            body: body.into(),
            critical,
            time: SystemTime::now(),
            picture: None,
            actions,
            on_action,
            default_action: false,
            resident: false,
        }
    }
}

struct Shown {
    serial: u64,
    note: Note,
    duration: Option<Duration>,
    expires: Option<Instant>,
    left: Option<Duration>,
    epoch: i32,
}

#[derive(Default)]
struct State {
    history: Vec<Note>,
    open_group: String,
    toasts: Vec<Shown>,
    dnd: bool,
    held: bool,
    serial: u64,
    entries: HashMap<String, Option<Rc<App>>>,
    looking: Vec<String>,
    pictures: HashMap<String, Image>,
    told: String,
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

fn summary_text(n: &Note) -> String {
    [compact(&n.summary), compact(&n.body), compact(&n.app)].into_iter().find(|t| !t.is_empty()).unwrap_or_else(|| "Notification".into())
}

fn body_text(n: &Note) -> String {
    let (summary, body) = (compact(&n.summary), compact(&n.body));
    if !summary.is_empty() && !body.is_empty() && body != summary { n.body.trim().to_string() } else { String::new() }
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
    let body = body_text(n);
    let line = if body.is_empty() { compact(&n.app) } else { compact(&body) };
    NotificationItem {
        key: n.key.as_str().into(),
        app: compact(&n.app).into(),
        summary: summary_text(n).into(),
        body: body.into(),
        line: line.into(),
        age: ago(n.time).into(),
        picture: n.picture.as_ref().map(|p| p.0.clone()).unwrap_or_default(),
        notice: n.notice(),
        critical: n.critical,
        goes: entry(state, n).is_some(),
        ..Default::default()
    }
}

fn toast_row(state: &State, t: &Shown, now: Instant) -> Toast {
    let remaining = match (t.duration, t.expires, t.left) {
        (Some(d), Some(at), _) => at.saturating_duration_since(now).as_secs_f32() / d.as_secs_f32().max(0.001),
        (Some(d), None, Some(left)) => left.as_secs_f32() / d.as_secs_f32().max(0.001),
        _ => 1.0,
    };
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
        timed: t.duration.is_some(),
        running: t.expires.is_some(),
        remaining: remaining.clamp(0.0, 1.0),
        duration: t.duration.map_or(0, |d| d.as_millis() as i64),
        epoch: t.epoch,
    }
}

fn from_bottom() -> bool {
    settings::get().bar.position != settings::BarPosition::Bottom
}

fn row_of(i: usize, len: usize) -> usize {
    if from_bottom() { len - 1 - i } else { i }
}

fn publish_state() {
    let (dnd, count) = with(|s| (s.dnd, s.history.len() as i32));
    windows::publish("notifications.state", move |w| {
        crate::slint_set!(w.global::<crate::Notifications>(), set_dnd => dnd, set_count => count);
    });
}

// Keep individual history records and toasts intact. Only collapse adjacent,
// non-critical repeats from the same app in a short burst.
fn same_group(newer: &Note, older: &Note) -> bool {
    !newer.critical
        && !older.critical
        && !newer.app.is_empty()
        && newer.app == older.app
        && newer.names == older.names
        && !newer.summary.is_empty()
        && newer.summary == older.summary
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
    let now = Instant::now();
    let (hist, toasts) = with(|s| {
        let hist = s.history.iter().any(|n| n.key == key);
        let len = s.toasts.len();
        let updated: Vec<_> = (0..len)
            .filter_map(|i| {
                if s.toasts[i].note.key != key {
                    return None;
                }
                s.toasts[i].epoch += 1;
                Some((row_of(i, len), toast_row(s, &s.toasts[i], now)))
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
    let now = Instant::now();
    let rows: Vec<(usize, Toast)> = with(|s| s.toasts.iter().enumerate().map(|(i, t)| (row_of(i, s.toasts.len()), toast_row(s, t, now))).collect());
    TOAST_MODEL.with(|m| rows.into_iter().for_each(|(i, row)| m.set_row_data(i, row)));
}

fn rebuild_toasts() {
    let now = Instant::now();
    let rows: Vec<Toast> = with(|s| {
        s.toasts.iter_mut().for_each(|t| t.epoch += 1);
        let mut rows: Vec<Toast> = s.toasts.iter().map(|t| toast_row(s, t, now)).collect();
        if from_bottom() {
            rows.reverse();
        }
        rows
    });
    TOAST_MODEL.with(|m| m.set_vec(rows));
}

fn prepend_history(note: Note) {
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

fn shows_toast(critical: bool) -> bool {
    !with(|s| s.dnd) || critical
}

fn push_toast(note: Note, duration: Option<Duration>) {
    let now = Instant::now();
    let (index, row) = with(|s| {
        s.serial += 1;
        let held = s.held;
        let toast = Shown { serial: s.serial, note, duration, expires: duration.filter(|_| !held).map(|d| now + d), left: duration.filter(|_| held), epoch: 0 };
        let row = toast_row(s, &toast, now);
        s.toasts.push(toast);
        (row_of(s.toasts.len() - 1, s.toasts.len()), row)
    });
    TOAST_MODEL.with(|m| m.insert(index, row));
    let max = settings::get().notifications.max_visible;
    if max > 0 {
        let evicted: Vec<u64> = with(|s| s.toasts.iter().take(s.toasts.len().saturating_sub(max as usize)).map(|t| t.serial).collect());
        for serial in evicted {
            leave(serial, Some(Reason::Expired));
        }
    }
    toasts::show();
    schedule();
}

fn leave(serial: u64, reason: Option<Reason>) {
    let Some((id, index, empty)) = with(|s| {
        let len = s.toasts.len();
        let i = s.toasts.iter().position(|t| t.serial == serial)?;
        let id = s.toasts.remove(i).note.id;
        let empty = s.toasts.is_empty();
        if empty {
            s.held = false;
        }
        Some((id, row_of(i, len), empty))
    }) else {
        return;
    };
    TOAST_MODEL.with(|m| m.remove(index));
    if let Some(reason) = reason
        && id != 0
    {
        server::closed(id, reason);
    }
    if empty {
        toasts::hide();
    }
    schedule();
}

fn has_toasts() -> bool {
    with(|s| !s.toasts.is_empty())
}

fn live(key: &str) -> Option<u64> {
    with(|s| s.toasts.iter().find(|t| t.note.key == key).map(|t| t.serial))
}

fn schedule() {
    let next = with(|s| if s.held { None } else { s.toasts.iter().filter_map(|t| t.expires).min() });
    EXPIRY.with(|timer| match next {
        Some(at) => timer.start(slint::TimerMode::SingleShot, at.saturating_duration_since(Instant::now()).max(Duration::from_millis(1)), expire_due),
        None => timer.stop(),
    });
}

fn expire_due() {
    let now = Instant::now() + Duration::from_millis(5);
    let due: Vec<u64> = with(|s| s.toasts.iter().filter(|t| t.expires.is_some_and(|at| at <= now)).map(|t| t.serial).collect());
    for serial in due {
        leave(serial, Some(Reason::Expired));
    }
    schedule();
}

fn hold(on: bool) {
    let now = Instant::now();
    let changed = with(|s| {
        if s.held == on || (on && s.toasts.is_empty()) {
            return false;
        }
        s.held = on;
        for t in &mut s.toasts {
            if on {
                if let Some(at) = t.expires.take() {
                    t.left = Some(at.saturating_duration_since(now));
                }
            } else if let Some(left) = t.left.take() {
                t.expires = Some(now + left);
                t.epoch += 1;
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
        app: n.app.clone(),
        names: names(&n.desktop_entry, &n.app),
        summary: n.summary,
        body: plain(&n.body),
        critical: n.urgency == 2,
        time: SystemTime::now(),
        picture: None,
        actions: actions.into_iter().map(|(key, label)| (key, if label.trim().is_empty() { "Action".into() } else { label })).collect(),
        on_action: None,
        default_action: !default_action.is_empty(),
        resident: n.resident,
    };
    let duration = timeout_for(n.timeout, n.urgency);
    let now = Instant::now();
    let replaced = with(|s| {
        let held = s.held;
        let t = s.toasts.iter_mut().find(|t| t.note.id == n.id)?;
        note.picture = t.note.picture.clone();
        (t.note, t.duration, t.expires, t.left, t.epoch) =
            (note.clone(), duration, duration.filter(|_| !held).map(|d| now + d), duration.filter(|_| held), t.epoch + 1);
        Some(())
    });
    if replaced.is_some() {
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
    if let Some(serial) = with(|s| s.toasts.iter().find(|t| t.note.id == id).map(|t| t.serial)) {
        leave(serial, Some(Reason::Closed));
    }
}

pub fn notice(id: &str, summary: &str, body: &str, always_show: bool, critical: bool) {
    let key = format!("internal:{}", if id.is_empty() { "notice" } else { id });
    let note = Note::internal(key, summary, "Speshell notice", body, critical, Vec::new(), None);
    prepend_history(note.clone());
    dismiss_notice(id);
    if always_show || shows_toast(critical) {
        push_toast(note, (!critical).then_some(NOTICE));
    }
}

pub fn toast(summary: &str, body: &str, actions: &[(&str, &str)], on_action: Option<OnAction>) {
    let key = with(|s| {
        s.serial += 1;
        format!("internal:toast:{}", s.serial)
    });
    let actions = actions.iter().map(|(k, l)| ((*k).into(), (*l).into())).collect();
    push_toast(Note::internal(key, summary, "Speshell", body, false, actions, on_action), Some(Duration::from_secs(5)));
}

pub fn dismiss_notice(id: &str) {
    let key = format!("internal:{}", if id.is_empty() { "notice" } else { id });
    if let Some(serial) = live(&key) {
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
    if let Some(Picture::Named(name)) = sources.first()
        && let Some(image) = with(|s| s.pictures.get(name).cloned())
    {
        return set_picture(key, image, rank);
    }
    let key = key.to_string();
    off_loop(move || {
        let found = sources.iter().find_map(|source| match source {
            Picture::Pixels { width, height, rowstride, alpha, data } => load_pixels(*width, *height, *rowstride, *alpha, data).map(|f| (None, f)),
            Picture::Named(name) => resolve(name).and_then(|p| icon_theme::decode_file(&p, PICTURE)).map(|f| (Some(name.clone()), f)),
        });
        let Some((name, fetched)) = found else { return };
        let _ = slint::invoke_from_event_loop(move || {
            let Some(image) = fetched.into_image() else { return };
            if let Some(name) = name {
                with(|s| {
                    if s.pictures.len() >= PICTURES_KEPT {
                        s.pictures.clear();
                    }
                    s.pictures.insert(name, image.clone())
                });
            }
            set_picture(&key, image, rank);
        });
    });
}

fn off_loop(job: impl FnOnce() + Send + 'static) {
    thread_local! {
        static WORKER: std::sync::mpsc::Sender<Box<dyn FnOnce() + Send>> = {
            let (jobs, queue) = std::sync::mpsc::channel::<Box<dyn FnOnce() + Send>>();
            let _ = std::thread::Builder::new().name("notifications".into()).spawn(move || queue.into_iter().for_each(|job| job()));
            jobs
        };
    }
    WORKER.with(|w| {
        let _ = w.send(Box::new(job));
    });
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
    for name in names {
        let new = with(|s| {
            let new = !s.entries.contains_key(name) && !s.looking.contains(name);
            if new {
                s.looking.push(name.clone());
            }
            new
        });
        if !new {
            continue;
        }
        let name = name.clone();
        off_loop(move || {
            let found = apps::entry_for(&name);
            let _ = slint::invoke_from_event_loop(move || found_entry(name, found));
        });
    }
}

fn found_entry(name: String, found: Option<App>) {
    let keys: Vec<(String, Option<String>)> = with(|s| {
        s.looking.retain(|n| *n != name);
        s.entries.insert(name.clone(), found.map(Rc::new));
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
        crate::bar::panels::close();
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

fn command(args: &str) -> String {
    let mut words = args.split_whitespace();
    match (words.next().unwrap_or(""), words.next()) {
        ("", _) => crate::bar::panels::toggle_on_focused("notifications"),
        ("open", _) if crate::bar::panels::showing() != "notifications" => crate::bar::panels::toggle_on_focused("notifications"),
        ("open", _) => {}
        ("close", _) if crate::bar::panels::showing() == "notifications" => crate::bar::panels::close(),
        ("close", _) => {}
        ("clear", _) => clear_history(),
        ("list", _) => {
            return with(|s| s.history.iter().map(|n| format!("{}\t{}\t{}", n.key, compact(&n.app), summary_text(n))).collect::<Vec<_>>().join("\n"));
        }
        ("dnd", None) => return if with(|s| s.dnd) { "on" } else { "off" }.into(),
        ("dnd", Some(state @ ("on" | "off" | "toggle"))) => {
            set_dnd(if state == "toggle" { !with(|s| s.dnd) } else { state == "on" });
            return if with(|s| s.dnd) { "on" } else { "off" }.into();
        }
        _ => return "notifications [open|close|clear|list|dnd [on|off|toggle]]".into(),
    }
    String::new()
}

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
    crate::bar::panels::register("notifications", |shown| {
        AGES.with(|timer| {
            if shown {
                with(|s| s.open_group.clear());
                sync_history();
                timer.start(slint::TimerMode::Repeated, Duration::from_secs(30), sync_history);
            } else {
                timer.stop();
            }
        });
    });
    ipc::register("notifications", "[open|close|clear|list|dnd [on|off|toggle]]", command);
    let corner = std::cell::Cell::new(from_bottom());
    settings::on_change(move |_| {
        if corner.replace(from_bottom()) != from_bottom() {
            rebuild_toasts();
            toasts::place();
        }
    });
    settings::on_phase(|| {
        let (text, tone) = settings::feedback();
        if tone == settings::Tone::Error && !text.is_empty() && with(|s| std::mem::replace(&mut s.told, text.clone()) != text) {
            notice("config", "Speshell config", &text, false, false);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(key: &str, title: &str) -> Note {
        Note::internal(key.into(), title, "", "Details", false, Vec::new(), None)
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
        a.app = "Another app".into();
        assert!(!same_group(&a, &b));
        a.app = b.app.clone();
        a.time = b.time + Duration::from_secs(301);
        assert!(!same_group(&a, &b));
    }
}
