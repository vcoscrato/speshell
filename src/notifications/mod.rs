//! Notifications: the server apps send them to, the toasts on screen and when each goes,
//! the history the panel shows, Do Not Disturb (kept across restarts), and Speshell's own
//! notices. The OSD other parts call lives here too (osd.rs).
//!
//! The server runs whether or not config.ini is valid, so no app's notification is lost.

pub mod osd;
mod server;
mod toasts;

use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use slint::{Image, Model, ModelRc, SharedString, VecModel};

use crate::core::icon_theme::{self, Decoded};
use crate::core::{files, hyprland, ipc, paths, settings, windows};
use crate::launcher::apps::{self, App};
use crate::{Action, ButtonKind, NotificationItem, Toast};
use server::{Incoming, Picture, Reason};

/// How many the history keeps.
const HISTORY: usize = 50;
/// How long Speshell's own notices stay, unless critical.
const NOTICE: Duration = Duration::from_secs(8);
/// A leaving toast's fade and the closing of its room, before it goes from the list.
const LEAVE: Duration = Duration::from_millis(240);
/// The largest side a picture is kept at: a toast's icon on a 3x screen.
const PICTURE: u32 = 64;
/// The most pictures kept by name.
const PICTURES_KEPT: usize = 256;

/// What a toast of the shell's own does with the action picked on it.
pub type OnAction = Rc<dyn Fn(&str)>;

#[derive(Clone)]
struct Note {
    /// The id as text, or "internal:NAME" for Speshell's own.
    key: String,
    /// The D-Bus id; 0 for Speshell's own.
    id: u32,
    app: String,
    /// What its app's desktop entry may be found by: the desktop-entry hint, then its name.
    names: Vec<String>,
    summary: String,
    body: String,
    critical: bool,
    time: SystemTime,
    /// The picture, and how it was found: 0 from the notification, 1 its app's entry's icon.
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
}

struct Shown {
    serial: u64,
    note: Note,
    /// Its time on screen; None until dismissed.
    duration: Option<Duration>,
    /// When it closes, while it counts down.
    expires: Option<Instant>,
    /// The time it has left, while the toasts are held.
    left: Option<Duration>,
    epoch: i32,
    leaving: bool,
}

#[derive(Default)]
struct State {
    /// Newest first.
    history: Vec<Note>,
    /// Oldest first, those leaving too.
    toasts: Vec<Shown>,
    dnd: bool,
    held: bool,
    serial: u64,
    /// Desktop entries by the name they were looked up by; None where none was found.
    entries: HashMap<String, Option<Rc<App>>>,
    looking: Vec<String>,
    /// Pictures found by name (an icon, a file), loaded once each.
    pictures: HashMap<String, Image>,
    /// The last config.ini error told as a notice.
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

/// Its text on one line, as a row shows it.
fn compact(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A body as plain text. Speshell doesn't take markup, but some apps send it anyway: their
/// tags go, a line break stays one, and entities read as their characters.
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

/// What it says first: its summary, else its body, else its app.
fn summary_text(n: &Note) -> String {
    [compact(&n.summary), compact(&n.body), compact(&n.app)].into_iter().find(|t| !t.is_empty()).unwrap_or_else(|| "Notification".into())
}

/// Its body, when the summary doesn't already say it.
fn body_text(n: &Note) -> String {
    let (summary, body) = (compact(&n.summary), compact(&n.body));
    if !summary.is_empty() && !body.is_empty() && body != summary { n.body.trim().to_string() } else { String::new() }
}

/// How long ago, as the panels say it.
pub fn ago(time: SystemTime) -> String {
    let seconds = SystemTime::now().duration_since(time).map_or(0, |d| d.as_secs());
    match seconds {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", seconds / 60),
        3600..86400 => format!("{} h ago", seconds / 3600),
        _ => format!("{} d ago", seconds / 86400),
    }
}

// ── Rows ──────────────────────────────────────────────────────

/// The desktop entry of the app that sent it; none for Speshell's own notices, nor for
/// Speshell's tools, which notify as Speshell and have no window to go to.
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
        has_picture: n.picture.is_some(),
        picture: n.picture.as_ref().map(|p| p.0.clone()).unwrap_or_default(),
        notice: n.notice(),
        critical: n.critical,
        goes: entry(state, n).is_some(),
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
        running: t.expires.is_some() && !t.leaving,
        remaining: remaining.clamp(0.0, 1.0),
        duration: t.duration.map_or(0, |d| d.as_millis() as i64),
        epoch: t.epoch,
        leaving: t.leaving,
    }
}

/// The toasts' corner is at the bottom of the screen, across from a bar at the top: the
/// list runs from the newest, toward the bar, to the oldest in the corner.
fn from_bottom() -> bool {
    settings::get().bar.position != settings::BarPosition::Bottom
}

/// Where toast `i` (oldest first) sits in the list the window shows.
fn row_of(i: usize, len: usize) -> usize {
    if from_bottom() { len - 1 - i } else { i }
}

fn publish_state() {
    let (dnd, count) = with(|s| (s.dnd, s.history.len() as i32));
    windows::publish("notifications.state", move |w| {
        let g = w.global::<crate::Notifications>();
        g.set_dnd(dnd);
        g.set_count(count);
    });
}

/// Shows what changed in the notification `key`, in the history and on its toast.
fn refresh(key: &str) {
    let now = Instant::now();
    STATE.with(|s| {
        let s = s.borrow();
        if let Some(i) = s.history.iter().position(|n| n.key == key) {
            HISTORY_MODEL.with(|m| m.set_row_data(i, item(&s, &s.history[i])));
        }
        let len = s.toasts.len();
        for (i, t) in s.toasts.iter().enumerate().filter(|(_, t)| t.note.key == key && !t.leaving) {
            TOAST_MODEL.with(|m| m.set_row_data(row_of(i, len), toast_row(&s, t, now)));
        }
    });
}

fn refresh_toasts() {
    let now = Instant::now();
    STATE.with(|s| {
        let s = s.borrow();
        let len = s.toasts.len();
        for (i, t) in s.toasts.iter().enumerate() {
            TOAST_MODEL.with(|m| m.set_row_data(row_of(i, len), toast_row(&s, t, now)));
        }
    });
}

/// Lays the toasts out again, as when their corner moved.
fn rebuild_toasts() {
    let now = Instant::now();
    let rows: Vec<Toast> = STATE.with(|s| {
        let s = s.borrow();
        let mut rows: Vec<Toast> = s.toasts.iter().map(|t| toast_row(&s, t, now)).collect();
        if from_bottom() {
            rows.reverse();
        }
        rows
    });
    TOAST_MODEL.with(|m| m.set_vec(rows));
}

// ── History ───────────────────────────────────────────────────

/// Puts `note` first in the history, replacing an older one with its key.
fn prepend_history(note: Note) {
    let row = with(|s| item(s, &note));
    let removed = with(|s| {
        let at = s.history.iter().position(|n| n.key == note.key);
        if let Some(i) = at {
            s.history.remove(i);
        }
        s.history.insert(0, note);
        let cut = s.history.len() > HISTORY;
        s.history.truncate(HISTORY);
        (at, cut)
    });
    HISTORY_MODEL.with(|m| {
        if let Some(i) = removed.0 {
            m.remove(i);
        }
        m.insert(0, row);
        if removed.1 {
            m.remove(HISTORY);
        }
    });
    publish_state();
}

/// Changes the history's entry for `note` in place; false if it has none.
fn update_history(note: &Note) -> bool {
    let found = with(|s| {
        let i = s.history.iter().position(|n| n.key == note.key)?;
        s.history[i] = note.clone();
        Some((i, item(s, note)))
    });
    if let Some((i, row)) = &found {
        HISTORY_MODEL.with(|m| m.set_row_data(*i, row.clone()));
    }
    found.is_some()
}

fn remove_history(key: &str) {
    if let Some(i) = with(|s| {
        let i = s.history.iter().position(|n| n.key == key)?;
        s.history.remove(i);
        Some(i)
    }) {
        HISTORY_MODEL.with(|m| m.remove(i));
        publish_state();
    }
}

fn clear_history() {
    with(|s| s.history.clear());
    HISTORY_MODEL.with(|m| m.set_vec(Vec::new()));
    publish_state();
}

/// The panel's "how long ago", brought up to date.
fn refresh_ages() {
    STATE.with(|s| {
        let s = s.borrow();
        HISTORY_MODEL.with(|m| {
            for (i, n) in s.history.iter().enumerate() {
                let age: SharedString = ago(n.time).into();
                if let Some(mut row) = m.row_data(i).filter(|r| r.age != age) {
                    row.age = age;
                    m.set_row_data(i, row);
                }
            }
        });
    });
}

// ── Toasts ────────────────────────────────────────────────────

/// Milliseconds on screen as asked, else by urgency; None until dismissed.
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

/// Do Not Disturb still lets critical ones through.
fn shows_toast(critical: bool) -> bool {
    !with(|s| s.dnd) || critical
}

fn push_toast(note: Note, duration: Option<Duration>) {
    let now = Instant::now();
    let held = with(|s| s.held);
    let toast = with(|s| {
        s.serial += 1;
        Shown {
            serial: s.serial,
            note,
            duration,
            expires: duration.filter(|_| !held).map(|d| now + d),
            left: duration.filter(|_| held),
            epoch: 0,
            leaving: false,
        }
    });
    let row = with(|s| toast_row(s, &toast, now));
    let len = with(|s| {
        s.toasts.push(toast);
        s.toasts.len()
    });
    TOAST_MODEL.with(|m| m.insert(row_of(len - 1, len), row));
    // Past maxVisible, the oldest go. In a burst, those past as many again leaving go at
    // once: thousands fading together kept a row each, and gigabytes, the shell's for good.
    let max = settings::get().notifications.max_visible;
    if max > 0 {
        let (evicted, leaving) = with(|s| {
            let live: Vec<u64> = s.toasts.iter().filter(|t| !t.leaving).map(|t| t.serial).collect();
            (live[..live.len().saturating_sub(max as usize)].to_vec(), s.toasts.len() - live.len())
        });
        for (n, serial) in evicted.into_iter().enumerate() {
            leave(serial, Some(Reason::Expired));
            if leaving + n >= max as usize {
                gone(serial);
            }
        }
    }
    toasts::show();
    schedule();
}

/// Takes a toast off the screen: it fades and its room closes, then it goes. Its app hears
/// why, when `reason` says.
fn leave(serial: u64, reason: Option<Reason>) {
    let now = Instant::now();
    let Some((id, row, index, live)) = with(|s| {
        let len = s.toasts.len();
        let i = s.toasts.iter().position(|t| t.serial == serial && !t.leaving)?;
        {
            let t = &mut s.toasts[i];
            if let (Some(at), None) = (t.expires, t.left) {
                t.left = Some(at.saturating_duration_since(now));
            }
            t.expires = None;
            t.leaving = true;
        }
        let id = s.toasts[i].note.id;
        let row = toast_row(s, &s.toasts[i], now);
        let live = s.toasts.iter().any(|t| !t.leaving);
        Some((id, row, row_of(i, len), live))
    }) else {
        return;
    };
    toasts::hold_height(true);
    TOAST_MODEL.with(|m| m.set_row_data(index, row));
    if let Some(reason) = reason
        && id != 0
    {
        server::closed(id, reason);
    }
    // The last toast going, nothing is left under the pointer.
    if !live {
        with(|s| s.held = false);
    }
    slint::Timer::single_shot(LEAVE, move || gone(serial));
    schedule();
}

/// A toast that left goes from the list.
fn gone(serial: u64) {
    let Some((index, empty, leaving)) = with(|s| {
        let len = s.toasts.len();
        let i = s.toasts.iter().position(|t| t.serial == serial)?;
        s.toasts.remove(i);
        Some((row_of(i, len), s.toasts.is_empty(), s.toasts.iter().any(|t| t.leaving)))
    }) else {
        return;
    };
    TOAST_MODEL.with(|m| m.remove(index));
    if !leaving {
        toasts::hold_height(false);
    }
    if empty {
        toasts::hide();
    }
}

fn has_toasts() -> bool {
    with(|s| !s.toasts.is_empty())
}

/// The toast shown for `key`, not leaving.
fn live(key: &str) -> Option<u64> {
    with(|s| s.toasts.iter().find(|t| t.note.key == key && !t.leaving).map(|t| t.serial))
}

/// Waits for the next toast to close on its own; none while held.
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

/// While the pointer rests on the toasts, none closes; each keeps the time it has left.
fn hold(on: bool) {
    let now = Instant::now();
    let changed = with(|s| {
        if s.held == on || (on && !s.toasts.iter().any(|t| !t.leaving)) {
            return false;
        }
        s.held = on;
        for t in s.toasts.iter_mut().filter(|t| !t.leaving) {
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

// ── What comes in ─────────────────────────────────────────────

fn names(desktop_entry: &str, app: &str) -> Vec<String> {
    [desktop_entry, app].iter().map(|n| n.trim().trim_end_matches(".desktop").to_string()).filter(|n| !n.is_empty()).collect()
}

/// A notification from an app. One replacing a toast still shown changes it in place and
/// starts its time over; others go first in the history (unless transient) and pop up,
/// unless Do Not Disturb holds them back, when their app hears they expired.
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
        let t = s.toasts.iter_mut().find(|t| t.note.id == n.id && !t.leaving)?;
        note.picture = t.note.picture.clone();
        t.note = note.clone();
        t.duration = duration;
        t.expires = duration.filter(|_| !held).map(|d| now + d);
        t.left = duration.filter(|_| held);
        t.epoch += 1;
        Some(())
    });
    if replaced.is_some() {
        if !update_history(&note) && !n.transient {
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
    let sources: Vec<Picture> = n.picture.into_iter().chain((!n.app_icon.is_empty()).then_some(Picture::Named(n.app_icon))).collect();
    fetch_picture(&note.key, sources, 0);
    // Its app's icon, from an entry looked up for an earlier one; new names are looked up.
    if let Some(icon) = with(|s| entry(s, &note)).map(|e| e.icon.clone()).filter(|i| !i.is_empty()) {
        fetch_picture(&note.key, vec![Picture::Named(icon)], 1);
    }
    find_entries(&note.names);
}

/// An app closed its notification: its toast goes, and the history keeps it.
fn close_from_app(id: u32) {
    if let Some(serial) = with(|s| s.toasts.iter().find(|t| t.note.id == id && !t.leaving).map(|t| t.serial)) {
        leave(serial, Some(Reason::Closed));
    }
}

/// Speshell's own notice `id` (a timer's end, a low battery): into the history, and on
/// screen unless Do Not Disturb holds it back. `always_show` lets one the user asked for,
/// as a timer, through; a critical one, as a nearly empty battery, stays until dismissed. A
/// notice replaces the one shown with its id.
pub fn notice(id: &str, summary: &str, body: &str, always_show: bool, critical: bool) {
    let note = Note {
        key: format!("internal:{}", if id.is_empty() { "notice" } else { id }),
        id: 0,
        app: "Speshell".into(),
        names: Vec::new(),
        summary: if summary.is_empty() { "Speshell notice".into() } else { summary.into() },
        body: body.into(),
        critical,
        time: SystemTime::now(),
        picture: None,
        actions: Vec::new(),
        on_action: None,
        default_action: false,
        resident: false,
    };
    prepend_history(note.clone());
    dismiss_notice(id);
    if always_show || shows_toast(critical) {
        push_toast(note, (!critical).then_some(NOTICE));
    }
}

/// A transient toast from Speshell itself (kept out of history, e.g. capture tool results),
/// with optional action buttons handled in-process.
pub fn toast(summary: &str, body: &str, actions: &[(&str, &str)], on_action: Option<OnAction>) {
    let key = with(|s| {
        s.serial += 1;
        format!("internal:toast:{}", s.serial)
    });
    let note = Note {
        key,
        id: 0,
        app: "Speshell".into(),
        names: Vec::new(),
        summary: if summary.is_empty() { "Speshell".into() } else { summary.into() },
        body: body.into(),
        critical: false,
        time: SystemTime::now(),
        picture: None,
        actions: actions.iter().map(|(k, l)| ((*k).into(), (*l).into())).collect(),
        on_action,
        default_action: false,
        resident: false,
    };
    push_toast(note, Some(Duration::from_secs(5)));
}

/// Takes Speshell's notice `id` off the screen, as when what it warned of is over.
pub fn dismiss_notice(id: &str) {
    let key = format!("internal:{}", if id.is_empty() { "notice" } else { id });
    if let Some(serial) = live(&key) {
        leave(serial, None);
    }
}

// ── Pictures ──────────────────────────────────────────────────

/// The file a picture's name means: a file:// URL, a path, or an icon's name.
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

/// Finds a notification's picture from `sources`, in order, off the loop; `rank` says how
/// good a find it is, so the app's icon never replaces the notification's own picture.
fn fetch_picture(key: &str, sources: Vec<Picture>, rank: u8) {
    if sources.is_empty() {
        return;
    }
    // A picture already found by name shows at once.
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
                    // Names are the apps', so few; one file under endless names can't fill it.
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

/// Runs `job` on the notifications' one worker thread, after those before it. A thread a
/// job, a burst of notifications made threads until the system refused one, and the shell
/// panicked.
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
    let better = |p: &Option<(Image, u8)>| p.as_ref().is_none_or(|(_, r)| rank <= *r);
    let changed = with(|s| {
        let mut changed = false;
        for n in s.history.iter_mut().filter(|n| n.key == key).chain(s.toasts.iter_mut().filter(|t| t.note.key == key).map(|t| &mut t.note)) {
            if better(&n.picture) {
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

// ── Apps ──────────────────────────────────────────────────────

/// Looks up the desktop entries `names` name, off the loop, once each.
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

/// An entry found, or not: the notifications from its app can go to it, and those without
/// a picture show its icon.
fn found_entry(name: String, found: Option<App>) {
    let keys: Vec<(String, Option<String>)> = with(|s| {
        s.looking.retain(|n| *n != name);
        s.entries.insert(name.clone(), found.map(Rc::new));
        let notes = s.history.iter().chain(s.toasts.iter().map(|t| &t.note));
        let mut keys: Vec<(String, Option<String>)> = notes
            .filter(|n| n.names.contains(&name))
            .map(|n| (n.key.clone(), entry(s, n).filter(|_| n.picture.is_none()).map(|e| e.icon.clone()).filter(|i| !i.is_empty())))
            .collect();
        keys.dedup_by(|a, b| a.0 == b.0);
        keys
    });
    for (key, icon) in keys {
        refresh(&key);
        if let Some(icon) = icon {
            fetch_picture(&key, vec![Picture::Named(icon)], 1);
        }
    }
}

/// Focus the last used window or launch the app. Give a notification action 1.5 s to
/// show its own window before attempting to restore an app hidden in the tray.
fn go_to(app: Rc<App>, after_action: bool) {
    let _ = slint::spawn_local(async move {
        let classes: Vec<String> = [app.id.clone(), app.wm_class.clone()].into_iter().filter(|c| !c.is_empty()).collect();
        if hyprland::running() && hyprland::focus_class(&classes).await {
            return;
        }
        if !after_action {
            app.launch();
            return;
        }
        async_io::Timer::after(Duration::from_millis(1500)).await;
        if hyprland::running() && hyprland::focus_class(&classes).await {
            return;
        }
        if crate::bar::tray::is_hidden_app(&app).await {
            app.launch();
        }
    });
}

// ── What the user does ────────────────────────────────────────

/// An action picked: its app hears it, after the token that lets it take the focus, and a
/// notification that isn't resident closes, dismissed.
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

/// A click on a toast runs its default action and brings its app forward; without one, it
/// goes to the app and dismisses the toast.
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

fn action(key: &str, action: &str) {
    if let Some(serial) = live(key) {
        invoke(serial, action.into());
    }
}

fn dismiss(key: &str) {
    if let Some(serial) = live(key) {
        leave(serial, Some(Reason::Dismissed));
    }
}

/// A row of the history: the panel closes and its app comes forward.
fn go(key: &str) {
    let app = with(|s| s.history.iter().find(|n| n.key == key).and_then(|n| entry(s, n)));
    if let Some(app) = app {
        crate::bar::panels::close();
        go_to(app, false);
    }
}

// ── Do Not Disturb ────────────────────────────────────────────

fn state_path() -> PathBuf {
    paths::data_dir().join("notifications.json")
}

fn read_dnd() -> bool {
    std::fs::read_to_string(state_path()).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).is_some_and(|v| v["dndEnabled"] == true)
}

pub fn set_dnd(on: bool) {
    with(|s| s.dnd = on);
    publish_state();
    let path = state_path();
    if let Err(e) = files::write_atomic(&path, serde_json::json!({ "dndEnabled": on }).to_string()) {
        eprintln!("speshell: could not save Do Not Disturb: {e}");
    }
}

fn dnd() -> bool {
    with(|s| s.dnd)
}

// ── Start ─────────────────────────────────────────────────────

/// The commands: the panel, Do Not Disturb, clearing and listing the history.
fn command(args: &str) -> String {
    let mut words = args.split_whitespace();
    match (words.next().unwrap_or(""), words.next()) {
        ("", _) => crate::bar::panels::toggle_on_focused("notifications"),
        ("open", _) => {
            if crate::bar::panels::showing() != "notifications" {
                crate::bar::panels::toggle_on_focused("notifications");
            }
        }
        ("close", _) => {
            if crate::bar::panels::showing() == "notifications" {
                crate::bar::panels::close();
            }
        }
        ("clear", _) => clear_history(),
        ("list", _) => {
            return with(|s| s.history.iter().map(|n| format!("{}\t{}\t{}", n.key, compact(&n.app), summary_text(n))).collect::<Vec<_>>().join("\n"));
        }
        ("dnd", None) => return if dnd() { "on" } else { "off" }.into(),
        ("dnd", Some(state @ ("on" | "off" | "toggle"))) => {
            set_dnd(if state == "toggle" { !dnd() } else { state == "on" });
            return if dnd() { "on" } else { "off" }.into();
        }
        _ => return "notifications [open|close|clear|list|dnd [on|off|toggle]]".into(),
    }
    String::new()
}

pub fn start() {
    with(|s| s.dnd = read_dnd());
    let (history, toasts) = (HISTORY_MODEL.with(Rc::clone), TOAST_MODEL.with(Rc::clone));
    windows::publish("notifications", move |w| {
        let g = w.global::<crate::Notifications>();
        g.set_history(ModelRc::from(history.clone()));
        g.set_toasts(ModelRc::from(toasts.clone()));
        g.on_set_dnd(set_dnd);
        g.on_clear(clear_history);
        g.on_remove(|key| remove_history(&key));
        g.on_go(|key| go(&key));
        g.on_activate(|key| activate(&key));
        g.on_action(|key, id| action(&key, &id));
        g.on_dismiss(|key| dismiss(&key));
        g.on_hold(hold);
    });
    publish_state();
    toasts::start();
    osd::start();
    server::start();
    crate::bar::panels::register("notifications", |shown| {
        AGES.with(|timer| {
            if shown {
                refresh_ages();
                timer.start(slint::TimerMode::Repeated, Duration::from_secs(30), refresh_ages);
            } else {
                timer.stop();
            }
        });
    });
    ipc::register("notifications", "[open|close|clear|list|dnd [on|off|toggle]]", command);
    // The toasts' corner follows the bar's edge.
    let corner = std::cell::Cell::new(from_bottom());
    settings::on_change(move |_| {
        if corner.replace(from_bottom()) != from_bottom() {
            rebuild_toasts();
            toasts::place();
        }
    });
    // A change to config.ini that can't apply says so.
    settings::on_phase(|| {
        let (text, tone) = settings::feedback();
        if tone == settings::Tone::Error && !text.is_empty() && with(|s| std::mem::replace(&mut s.told, text.clone()) != text) {
            notice("config", "Speshell config", &text, false, false);
        }
    });
}
