//! The toasts: how long each shows, and their window. That is in the corner of the focused screen across from the
//! bar, clear of it, above windows and never taking the keyboard. It is mapped while toasts show.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, Layer};

use super::{
    Note, State, item,
    pictures::entry,
    publish_state,
    server::{self, Reason, Urgency},
    with,
};
use crate::core::{compositor, settings, windows};
use crate::platform::{self, LayerSpec, with_spec};
use crate::{Action, ButtonKind, Toast, ToastWindow};

const MARGIN: i32 = 24;
/// How long a toast takes to fade and the others to close up: the delay and the time of `ToastCard.room`.
const LEAVE: Duration = Duration::from_millis(300);

thread_local! {
    static WINDOW: RefCell<Option<ToastWindow>> = const { RefCell::new(None) };
    static ROWS: Rc<VecModel<Toast>> = Rc::new(VecModel::default());
    static EXPIRY: slint::Timer = slint::Timer::default();
}

pub(super) struct Shown {
    pub serial: u64,
    pub note: Note,
    /// How long it shows and when it goes; None stays until it's closed.
    pub timed: Option<(Duration, Instant)>,
    epoch: i32,
    /// Over, and only fading away.
    pub leaving: bool,
}

impl State {
    /// The time the toasts go by.
    pub(super) fn now(&self) -> Instant {
        self.held.unwrap_or_else(Instant::now)
    }

    /// The toasts that aren't over.
    fn standing(&self) -> impl Iterator<Item = &Shown> {
        self.toasts.iter().filter(|t| !t.leaving)
    }
}

fn toast_row(state: &State, t: &Shown) -> Toast {
    let remaining = t.timed.map_or(1.0, |(d, ends)| ends.saturating_duration_since(state.now()).as_secs_f32() / d.as_secs_f32().max(0.001));
    let actions: Vec<Action> = t
        .note
        .actions
        .iter()
        .map(|(id, text)| Action { id: id.as_str().into(), text: text.as_str().into(), icon: SharedString::new(), kind: ButtonKind::Secondary })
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

/// Shows what changed in `key`, advancing the epoch of its toast so Slint resets `since`.
pub(super) fn refresh(key: &str) {
    let rows: Vec<_> = with(|s| {
        let len = s.toasts.len();
        (0..len)
            .filter_map(|i| {
                if s.toasts[i].note.key != key {
                    return None;
                }
                s.toasts[i].epoch += 1;
                Some((row_of(i, len), toast_row(s, &s.toasts[i])))
            })
            .collect()
    });
    ROWS.with(|m| rows.into_iter().for_each(|(i, row)| m.set_row_data(i, row)));
}

fn refresh_all() {
    let rows: Vec<(usize, Toast)> = with(|s| s.toasts.iter().enumerate().map(|(i, t)| (row_of(i, s.toasts.len()), toast_row(s, t))).collect());
    ROWS.with(|m| rows.into_iter().for_each(|(i, row)| m.set_row_data(i, row)));
}

fn rebuild() {
    let rows: Vec<Toast> = with(|s| {
        s.toasts.iter_mut().for_each(|t| t.epoch += 1);
        let mut rows: Vec<Toast> = s.toasts.iter().map(|t| toast_row(s, t)).collect();
        if from_bottom() {
            rows.reverse();
        }
        rows
    });
    ROWS.with(|m| m.set_vec(rows));
}

/// How long one shows: what its app asked for, else by how urgent it is.
pub(super) fn timeout_for(asked: i32, urgency: Urgency) -> Option<Duration> {
    match asked {
        0 => None,
        ms if ms > 0 => Some(Duration::from_millis(ms as u64)),
        _ => Some(Duration::from_millis(match urgency {
            Urgency::Low => 3_000,
            Urgency::Normal => 5_000,
            Urgency::Critical => 10_000,
        })),
    }
}

/// Shows a toast, for good without a duration, and ends the oldest over the most that show.
pub(super) fn push(note: Note, duration: Option<Duration>) {
    let (index, row) = with(|s| {
        s.serial += 1;
        let toast = Shown { serial: s.serial, note, timed: duration.map(|d| (d, s.now() + d)), epoch: 0, leaving: false };
        let row = toast_row(s, &toast);
        s.toasts.push(toast);
        (row_of(s.toasts.len() - 1, s.toasts.len()), row)
    });
    ROWS.with(|m| m.insert(index, row));
    let max = settings::get().notifications.max_visible;
    if max > 0 {
        let evicted: Vec<u64> = with(|s| s.standing().take(s.standing().count().saturating_sub(max as usize)).map(|t| t.serial).collect());
        for serial in evicted {
            leave(serial, Some(Reason::Expired));
        }
    }
    show();
    schedule();
}

/// Ends a toast, which fades away before its row goes.
pub(super) fn leave(serial: u64, reason: Option<Reason>) {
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
    ROWS.with(|m| m.set_row_data(index, row));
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
    ROWS.with(|m| m.remove(index));
    if empty {
        hide();
    }
}

fn has_toasts() -> bool {
    with(|s| s.standing().next().is_some())
}

/// The toast that shows a notification.
pub(super) fn live(key: &str) -> Option<u64> {
    with(|s| s.standing().find(|t| t.note.key == key).map(|t| t.serial))
}

/// Waits for the next toast to be over.
pub(super) fn schedule() {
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

/// Stops their time while the pointer is on them.
pub(super) fn hold(on: bool) {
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
        refresh_all();
        schedule();
    }
}

// ── The window ──

fn window() -> Option<ToastWindow> {
    WINDOW.with_borrow(|w| w.as_ref().map(|w| w.clone_strong()))
}

fn anchor() -> Anchor {
    if from_bottom() { Anchor::BOTTOM | Anchor::RIGHT } else { Anchor::TOP | Anchor::RIGHT }
}

fn place() {
    let Some(w) = window() else { return };
    w.set_from_bottom(from_bottom());
    platform::update_spec(w.window(), |s| s.anchor = anchor());
}

fn show() {
    let Some(w) = window() else { return };
    let screen = compositor::focused_output();
    platform::update_spec(w.window(), |s| {
        s.output = platform::output(screen);
        s.anchor = anchor();
    });
    w.set_from_bottom(from_bottom());
    if !w.window().is_visible() {
        let _ = w.show();
    }
}

fn hide() {
    if let Some(w) = window() {
        let _ = w.hide();
    }
}

/// The toasts' rows, for the window.
pub(super) fn rows() -> ModelRc<Toast> {
    ModelRc::from(ROWS.with(Rc::clone))
}

/// Asks the compositor for a token that lets an app come forward.
pub(super) fn token(done: impl FnOnce(Option<String>) + 'static) {
    match window() {
        Some(w) => platform::activation_token(w.window(), done),
        None => done(None),
    }
}

pub(super) fn start() {
    let made = with_spec(
        LayerSpec { namespace: "speshell-toasts".into(), layer: Layer::Top, anchor: anchor(), margin: (MARGIN, MARGIN, MARGIN, MARGIN), ..Default::default() },
        || ToastWindow::new().expect("toast window"),
    );
    made.set_from_bottom(from_bottom());
    windows::add_with_room("toasts", windows::Win::Toasts(made.clone_strong()));
    WINDOW.set(Some(made));
    windows::on_closed("toasts", || {
        if let Some(w) = window().filter(|_| has_toasts()) {
            platform::update_spec(w.window(), |s| s.output = None);
            let _ = w.show();
        }
    });
    let corner = Cell::new(from_bottom());
    settings::on_change(move |_| {
        if corner.replace(from_bottom()) != from_bottom() {
            rebuild();
            place();
        }
    });
}
