//! The compositor's displays, as the Displays panel shows and changes them: mode, scale, rotation,
//! layout and position. What could leave a screen dark goes back by itself after 15 s unless it is
//! kept. An arrangement is remembered for the displays it was made with, as the compositor
//! forgets it when it reads its config again.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use slint::{ModelRc, SharedString, VecModel};

use super::arrangement::{
    Layout, ROTATIONS, alike, bounds, keep_arrangement, kept, land, layout_of, moved, rates, resolutions, rotations, same, scales, sorted, title,
};
use crate::bar::panels;
use crate::components::sync_rows;
use crate::core::compositor::{self, Monitor, mode_key, parse_mode};
use crate::core::{Coalesce, windows};
use crate::notifications::osd;
use crate::{DisplayChange, DisplaySide, DisplayTile, MonitorsState, PanelName};

/// How many seconds a change has to be kept in. The bar of the question in display.slint counts them too.
const KEEP: i32 = 15;
const LAYOUTS: [Layout; 3] = [Layout::Extend, Layout::Mirror, Layout::Single];

/// Every display, those turned off included, the active ones first.
pub async fn read() -> Option<Vec<Monitor>> {
    compositor::monitors().await.map(sorted)
}

pub async fn apply(monitors: &[Monitor]) -> Result<(), String> {
    compositor::arrange(monitors).await.map_err(|e| if e.is_empty() { "Display change failed.".into() } else { e })
}

/// Puts the displays as they were kept, once each time they come or the compositor starts over
/// with its config, and only from what that config had them at: changed since, it has its way.
fn restore() {
    let lid_closed = crate::power::session::lid_closed() == Some(true);
    let now = with(|s| {
        if s.phase.busy() || s.monitors.is_empty() || s.restored.as_ref().is_some_and(|r| same(r, &s.monitors)) {
            return None;
        }
        s.restored = Some(s.monitors.clone());
        let mut kept = kept().into_iter().find(|k| same(&k.now, &s.monitors))?;
        let mut current = s.monitors.clone();
        // Behind a closed lid, the laptop's own display is the lid's to turn on.
        if lid_closed && kept.now.iter().any(|m| m.on && !m.internal()) {
            for list in [&mut kept.was, &mut kept.now, &mut current] {
                list.retain(|m| !m.internal());
            }
        }
        alike(&kept.was, &current).then_some(kept.now)
    });
    if let Some(now) = now {
        run(now, Phase::Restoring);
    }
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    /// A change to be confirmed.
    Applying {
        rollback: Vec<Monitor>,
    },
    /// A change that keeps every picture on.
    Layout {
        rollback: Vec<Monitor>,
        announce: bool,
    },
    Restoring,
    Confirming {
        rollback: Vec<Monitor>,
        left: i32,
    },
    Reverting {
        rollback: Vec<Monitor>,
        reason: String,
    },
    RetryRevert {
        rollback: Vec<Monitor>,
        reason: String,
    },
}

impl Phase {
    fn busy(&self) -> bool {
        !matches!(self, Self::Idle | Self::RetryRevert { .. })
    }

    fn running(&self) -> bool {
        self.busy() && !matches!(self, Self::Confirming { .. })
    }

    fn seconds_left(&self) -> i32 {
        if let Self::Confirming { left, .. } = *self { left } else { -1 }
    }

    fn label(&self) -> String {
        match self {
            Self::Idle => "Idle".into(),
            Self::Applying { .. } => "Applying".into(),
            Self::Layout { .. } => "Layout".into(),
            Self::Restoring => "Restoring".into(),
            Self::Confirming { left, .. } => format!("Confirming({left})"),
            Self::Reverting { .. } => "Reverting".into(),
            Self::RetryRevert { .. } => "RetryRevert".into(),
        }
    }
}

#[derive(Default)]
struct State {
    monitors: Vec<Monitor>,
    /// The displays as the panel shows them: as they are, or as the change under way has them.
    draft: Vec<Monitor>,
    selected: String,
    phase: Phase,
    change_error: String,
    read_error: String,
    read_coalesce: Coalesce,
    lists: Lists,
    /// The display being dragged, and where it would land.
    dragged: Option<(String, (i64, i64))>,
    /// The displays `restore` last saw to.
    restored: Option<Vec<Monitor>>,
    /// `light_up` did, and none is on yet.
    lit_up: bool,
    /// The screen the panel was on for the change last made, which may take it away.
    watched: Option<(String, Instant)>,
}

/// The panel's lists.
#[derive(Clone, Default)]
struct Lists {
    names: Rc<VecModel<SharedString>>,
    tiles: Rc<VecModel<DisplayTile>>,
    resolutions: Rc<VecModel<SharedString>>,
    rates: Rc<VecModel<SharedString>>,
    scales: Rc<VecModel<SharedString>>,
    rotations: Rc<VecModel<SharedString>>,
}

impl State {
    /// What the panel says went wrong, a change before the reading.
    fn error(&self) -> &str {
        if self.change_error.is_empty() { &self.read_error } else { &self.change_error }
    }

    fn selected(&self) -> Option<&Monitor> {
        self.draft.iter().find(|m| m.name == self.selected)
    }

    fn active(&self) -> impl Iterator<Item = &Monitor> + Clone {
        self.draft.iter().filter(|m| m.on)
    }

    fn ensure_selected(&mut self) {
        if self.selected().is_some() {
            return;
        }
        let pick = self.active().find(|m| m.focused).or_else(|| self.active().next()).or(self.draft.first());
        self.selected = pick.map(|m| m.name.clone()).unwrap_or_default();
    }

    fn reset_draft(&mut self) {
        self.draft = self.monitors.clone();
        self.ensure_selected();
    }

    fn draft(&mut self, change: impl Fn(&mut Monitor)) {
        self.draft.iter_mut().for_each(change);
        self.draft = sorted(std::mem::take(&mut self.draft));
        self.ensure_selected();
    }

    /// Changes the selected display, moving those past its edges along with them.
    fn resize_selected(&mut self, change: impl Fn(&mut Monitor)) {
        let Some(mut next) = self.selected().cloned() else { return };
        let (old, (x, y)) = (next.size(), (next.x, next.y));
        change(&mut next);
        let new = next.size();
        let extend = layout_of(&self.draft) == Layout::Extend;
        self.draft(|m| {
            if m.name == next.name {
                *m = next.clone();
            } else if extend && m.on {
                if m.x >= x + old.0 {
                    m.x += new.0 - old.0;
                }
                if m.y >= y + old.1 {
                    m.y += new.1 - old.1;
                }
            }
        });
    }

    fn draft_layout(&mut self, layout: Layout) {
        let Some(selected) = self.selected().cloned() else { return };
        let next_x = Cell::new(selected.size().0);
        self.draft(|m| {
            let own = m.name == selected.name;
            m.on = layout != Layout::Single || own;
            m.mirror_of = if layout == Layout::Mirror && !own { selected.name.clone() } else { String::new() };
            if own || layout != Layout::Extend {
                if m.on {
                    (m.x, m.y) = (0, 0);
                }
            } else {
                (m.x, m.y) = (next_x.get(), 0);
                next_x.set(next_x.get() + m.size().0);
            }
        });
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static COUNTDOWN: slint::Timer = slint::Timer::default();
    static SOON: slint::Timer = slint::Timer::default();
    static HELD: Cell<bool> = const { Cell::new(false) };
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with_borrow_mut(f)
}

/// Whether a change is under way or waits to be kept, which the lid stays out of.
pub fn holds_lid() -> bool {
    with(|s| s.phase.busy())
}

/// The output of the display the panel shows, and whether that display is on.
pub fn selected() -> Option<(String, bool)> {
    with(|s| s.selected().map(|m| (m.name.clone(), m.on)))
}

fn tiles(s: &State) -> (Vec<DisplayTile>, (f32, f32)) {
    let tile = |m: &Monitor, x: i64, y: i64| {
        let (w, h) = m.size();
        let index = s.draft.iter().position(|d| d.name == m.name).map_or(-1, |i| i as i32);
        DisplayTile { index, name: title(m, &s.draft).into(), x: x as f32, y: y as f32, w: w as f32, h: h as f32, selected: m.name == s.selected }
    };
    if layout_of(&s.draft) != Layout::Mirror {
        let shown = s.dragged.as_ref().map_or_else(|| s.draft.clone(), |(name, at)| moved(&s.draft, name, *at));
        let on = || shown.iter().filter(|m| m.on);
        let (left, top, w, h) = bounds(on());
        return (on().map(|m| tile(m, m.x - left, m.y - top)).collect(), (w as f32, h as f32));
    }
    let gap = s.active().map(|m| m.size().0).max().unwrap_or(1) / 10;
    let height = s.active().map(|m| m.size().1).max().unwrap_or(1);
    let mut x = 0;
    let mut out = Vec::new();
    for m in s.active() {
        out.push(tile(m, x, (height - m.size().1) / 2));
        x += m.size().0 + gap;
    }
    (out, ((x - gap).max(1) as f32, height as f32))
}

/// Fills the lists and gives the rest of what the panel shows.
fn view(s: &State, shown: bool) -> MonitorsState {
    let (tile_rows, map_size) = tiles(s);
    let sel = s.selected();
    let (on, active, layout) = (sel.is_some_and(|m| m.on), s.active().count(), layout_of(&s.draft));
    let idx = |i: Option<usize>| i.map_or(-1, |i| i as i32);
    let mode = sel.and_then(|m| parse_mode(&m.mode));
    let sizes = sel.map(resolutions).unwrap_or_default();
    let rate_list = sel.zip(mode).map(|(m, (w, h, _))| rates(m, (w, h))).unwrap_or_default();
    let scale_list = sel.map(scales).unwrap_or_default();
    let rotation_list = sel.map(rotations).unwrap_or_default();
    // With one on, choosing another goes over to it, which needs no word of what is off.
    let name = |m: &Monitor| if m.on || layout == Layout::Single { title(m, &s.draft) } else { format!("{} · Off", title(m, &s.draft)) };

    let lists = &s.lists;
    sync_rows(&lists.names, s.draft.iter().map(|m| name(m).into()).collect());
    sync_rows(&lists.tiles, tile_rows);
    sync_rows(&lists.resolutions, sizes.iter().map(|(w, h)| format!("{w} × {h}").into()).collect());
    sync_rows(&lists.rates, rate_list.iter().map(|r| format!("{} Hz", r.round()).into()).collect());
    sync_rows(&lists.scales, scale_list.iter().map(|v| format!("{}%", (v * 100.0).round()).into()).collect());
    sync_rows(&lists.rotations, rotation_list.iter().map(|&t| ROTATIONS[t as usize].into()).collect());

    MonitorsState {
        shown,
        compositor: compositor::NAME.into(),
        selected_index: idx(s.draft.iter().position(|m| m.name == s.selected)),
        map_width: map_size.0,
        map_height: map_size.1,
        layout: idx(LAYOUTS.iter().position(|l| *l == layout)),
        error: s.error().into(),
        change: match s.phase {
            Phase::Confirming { .. } => DisplayChange::Confirming,
            Phase::Reverting { .. } => DisplayChange::Reverting,
            Phase::RetryRevert { .. } => DisplayChange::Stuck,
            _ => DisplayChange::None,
        },
        title: sel.map(|m| title(m, &s.draft)).unwrap_or_default().into(),
        selected_on: on,
        can_turn_off: on && active > 2 && layout == Layout::Extend,
        resolution_index: idx(mode.and_then(|(w, h, _)| sizes.iter().position(|size| *size == (w, h)))),
        rate_index: idx(mode.and_then(|(.., r)| rate_list.iter().position(|o| o.round() == r.round()))),
        scale_index: idx(sel.and_then(|m| scale_list.iter().position(|v| (v - m.scale).abs() < 0.001))),
        rotation_index: idx(sel.and_then(|m| rotation_list.iter().position(|t| *t == m.transform))),
    }
}

fn publish_countdown(seconds: i32) {
    windows::publish("display.countdown", move |w| w.global::<crate::Display>().set_seconds_left(seconds));
}

fn publish() {
    let shown = compositor::available();
    let (state, seconds_left) = with(|s| (view(s, shown), s.phase.seconds_left()));
    windows::publish("display.monitors", move |w| w.global::<crate::Display>().set_monitors(state.clone()));
    publish_countdown(seconds_left);
    super::backlight::publish();
    let holds = holds_lid();
    if HELD.replace(holds) && !holds {
        crate::power::lid::follow();
    }
}

pub fn refresh() {
    if compositor::available() {
        with(|s| s.read_coalesce.run_then(read_displays, publish));
    }
}

async fn read_displays() {
    let monitors = read().await;
    with(|s| match monitors {
        Some(monitors) => {
            s.monitors = monitors;
            s.read_error.clear();
            if !s.phase.running() {
                s.reset_draft();
            }
        }
        None => s.read_error = "Could not read displays.".into(),
    });
    if !light_up() {
        restore();
        follow_panel();
    }
}

/// With the last display that was on unplugged, turns the others on, once; whether it had to.
/// A closed lid can wait until it opens.
fn light_up() -> bool {
    let lid_closed = crate::power::session::lid_closed() == Some(true);
    let dark = with(|s| {
        let dark = !s.monitors.is_empty() && !s.monitors.iter().any(|m| m.on);
        if s.phase.running() || lid_closed {
            return false;
        }
        !std::mem::replace(&mut s.lit_up, dark) && dark
    });
    if !dark || revert() {
        return dark;
    }
    let draft = with(|s| {
        s.reset_draft();
        s.draft_layout(Layout::Extend);
        s.draft.clone()
    });
    run(draft, Phase::Restoring);
    true
}

/// Brings the panel back where its screen went with the change, as it asks whether to keep that.
fn follow_panel() {
    if panels::is_open() {
        return;
    }
    let screen = with(|s| {
        let shows = || s.monitors.iter().filter(|m| m.on && m.mirror_of.is_empty());
        let (was, _) = s.watched.take_if(|(was, at)| at.elapsed() < Duration::from_secs(3) && !shows().any(|m| m.name == *was))?;
        shows().find(|m| m.focused).or_else(|| shows().find(|m| m.name != was)).map(|m| m.name.clone())
    });
    if let Some(screen) = screen {
        panels::open_at(PanelName::Display, &screen, None);
    }
}

/// The compositor says so before it is done with a change.
pub fn refresh_soon() {
    SOON.with(|t| t.start(slint::TimerMode::SingleShot, Duration::from_millis(250), refresh));
}

/// The compositor is back at its config, and so is what waited to be kept.
fn reloaded() {
    COUNTDOWN.with(slint::Timer::stop);
    with(|s| {
        s.restored = None;
        if matches!(s.phase, Phase::Confirming { .. }) {
            s.phase = Phase::Idle;
        }
    });
    publish();
    refresh_soon();
}

/// Starts a change, once none is running.
fn run(monitors: Vec<Monitor>, phase: Phase) {
    with(|s| {
        s.phase = phase;
        s.change_error.clear();
        s.watched = panels::placed().filter(|_| panels::showing() == PanelName::Display).map(|(screen, _)| (screen, Instant::now()));
    });
    publish();
    let _ = slint::spawn_local(async move {
        let result = apply(&monitors).await;
        finish(result);
    });
}

fn finish(result: Result<(), String>) {
    let failure = result.err();
    let (phase, draft) = with(|s| (std::mem::take(&mut s.phase), s.draft.clone()));
    match phase {
        Phase::Reverting { rollback, reason } => match failure {
            Some(e) => with(|s| {
                s.change_error = e;
                s.phase = Phase::RetryRevert { rollback, reason };
            }),
            None => with(|s| s.change_error = reason),
        },
        Phase::Layout { rollback, announce } => {
            if announce {
                let title = if failure.is_some() {
                    "Display change failed"
                } else if layout_of(&draft) == Layout::Mirror {
                    "Displays mirrored"
                } else {
                    "Displays extended"
                };
                osd::show("display", title, failure.as_deref().unwrap_or(""));
            }
            match failure {
                Some(e) => _ = start_revert(rollback, e),
                None => keep_arrangement(rollback, draft),
            }
        }
        Phase::Applying { rollback } => match failure {
            Some(e) => _ = start_revert(rollback, e),
            None => {
                with(|s| s.phase = Phase::Confirming { rollback, left: KEEP });
                COUNTDOWN.with(|t| t.start(slint::TimerMode::Repeated, Duration::from_secs(1), tick));
            }
        },
        Phase::Restoring => with(|s| s.change_error = failure.unwrap_or_default()),
        Phase::Idle | Phase::Confirming { .. } | Phase::RetryRevert { .. } => {}
    }
    publish();
    refresh_soon();
}

fn tick() {
    let left = with(|s| match &mut s.phase {
        Phase::Confirming { left, .. } => {
            *left -= 1;
            Some(*left)
        }
        _ => None,
    });
    match left {
        Some(n) if n <= 0 => {
            revert();
        }
        Some(n) => publish_countdown(n),
        None => COUNTDOWN.with(slint::Timer::stop),
    }
}

fn start_revert(rollback: Vec<Monitor>, reason: String) -> bool {
    COUNTDOWN.with(slint::Timer::stop);
    let connected: Vec<Monitor> = with(|s| rollback.iter().filter(|m| s.monitors.iter().any(|o| o.name == m.name)).cloned().collect());
    if connected.iter().any(|m| m.on) {
        run(connected, Phase::Reverting { rollback, reason });
        return true;
    }
    with(|s| {
        s.change_error = if reason.is_empty() { "Could not revert displays: none of the previous active displays is connected.".into() } else { reason };
    });
    publish();
    false
}

fn revert() -> bool {
    let pending = with(|s| match std::mem::replace(&mut s.phase, Phase::Idle) {
        Phase::Confirming { rollback, .. } => Some((rollback, String::new())),
        Phase::RetryRevert { rollback, reason } => Some((rollback, reason)),
        other => {
            s.phase = other;
            None
        }
    });
    pending.is_some_and(|(rollback, reason)| start_revert(rollback, reason))
}

fn keep() {
    COUNTDOWN.with(slint::Timer::stop);
    let job = with(|s| match std::mem::take(&mut s.phase) {
        Phase::Confirming { rollback, .. } => Some((rollback, s.draft.clone())),
        other => {
            s.phase = other;
            None
        }
    });
    if let Some((rollback, draft)) = job {
        keep_arrangement(rollback, draft);
        publish();
        refresh();
    }
}

/// Makes a change that waits to be kept. One after another, they go back to where the first began.
fn change(f: impl FnOnce(&mut State)) {
    let rollback = with(|s| {
        if s.phase.running() {
            return None;
        }
        let before = s.draft.clone();
        f(s);
        let kept = if let Phase::Confirming { rollback, .. } = &s.phase { rollback.clone() } else { s.monitors.clone() };
        (s.draft != before).then_some(kept)
    });
    match rollback {
        Some(rollback) => run(with(|s| s.draft.clone()), Phase::Applying { rollback }),
        None => publish(),
    }
}

/// Makes a change that is kept at once, unless one that waits would be kept with it.
fn rearrange(announce: bool, f: impl FnOnce(&mut State)) -> bool {
    if with(|s| matches!(s.phase, Phase::Confirming { .. })) {
        change(f);
        return true;
    }
    let started = with(|s| {
        (!s.phase.running() && s.monitors.len() > 1).then(|| {
            f(s);
            (s.draft.clone(), s.monitors.clone())
        })
    });
    let Some((draft, rollback)) = started else { return false };
    run(draft, Phase::Layout { rollback, announce });
    true
}

fn set_layout(layout: Layout, announce: bool) -> bool {
    if layout == Layout::Single {
        change(|s| s.draft_layout(layout));
        return true;
    }
    rearrange(announce, |s| s.draft_layout(layout))
}

pub fn can_mirror() -> bool {
    with(|s| s.monitors.len() > 1)
}

pub fn mirrored() -> bool {
    with(|s| layout_of(&s.monitors) == Layout::Mirror)
}

pub fn toggle_mirror() -> String {
    let mirrored = with(|s| {
        (!s.phase.busy()).then(|| {
            s.selected = compositor::focused_output();
            s.reset_draft();
            layout_of(&s.monitors) == Layout::Mirror
        })
    });
    let started = mirrored.is_some_and(|mirrored| set_layout(if mirrored { Layout::Extend } else { Layout::Mirror }, true));
    match mirrored {
        Some(mirrored) if started => if mirrored { "extending" } else { "mirroring" }.into(),
        _ => {
            osd::show("display", "Displays unchanged", if mirrored.is_none() { "Another change is in progress" } else { "" });
            if mirrored.is_none() { "error: another change is in progress" } else { "error: one display only" }.into()
        }
    }
}

/// Where a display goes when it is dropped at (x, y) on the desktop.
fn landing(s: &State, m: &Monitor, at: (i64, i64)) -> (i64, i64) {
    land(m, &s.active().filter(|o| o.name != m.name).collect::<Vec<_>>(), at)
}

fn place(name: &str, at: (i64, i64)) {
    rearrange(false, |s| s.draft = moved(&s.draft, name, at));
}

/// A display is dragged on the map, which shows the others making room for it; dropped, it goes there.
fn drag(index: i32, x: f32, y: f32, dropped: bool) {
    let landed = with(|s| {
        let m = s.draft.get(index as usize)?.clone();
        let (left, top, ..) = bounds(s.active());
        let at = landing(s, &m, (left + x.round() as i64, top + y.round() as i64));
        s.dragged = (!dropped).then(|| (m.name.clone(), at));
        Some((m, at))
    });
    match landed {
        Some((m, at)) if dropped && at != (m.x, m.y) => place(&m.name, at),
        _ => publish(),
    }
}

/// An arrow key moves the selected display to that side of the others.
fn move_to(side: DisplaySide) {
    let landed = with(|s| {
        let m = s.selected().filter(|m| m.on && s.active().count() > 1 && layout_of(&s.draft) == Layout::Extend)?;
        let (left, top, w, h) = bounds(s.active().filter(|o| o.name != m.name));
        let (own_w, own_h) = m.size();
        let at = match side {
            DisplaySide::Left => (left - own_w, top),
            DisplaySide::Right => (left + w, top),
            DisplaySide::Above => (left, top - own_h),
            DisplaySide::Below => (left, top + h),
        };
        Some((m.name.clone(), landing(s, m, at)))
    });
    if let Some((name, at)) = landed {
        place(&name, at);
    }
}

fn select(index: i32) {
    let over = with(|s| {
        let m = s.draft.get(index as usize)?;
        let over = !m.on && layout_of(&s.draft) == Layout::Single;
        s.selected = m.name.clone();
        Some(over)
    });
    // While only one is on, choosing another goes over to it.
    if over == Some(true) {
        set_layout(Layout::Single, false);
    } else {
        publish();
    }
}

fn set_enabled(on: bool) {
    change(|s| {
        let Some(name) = s.selected().map(|m| m.name.clone()) else { return };
        if !on && s.active().count() <= 1 {
            return;
        }
        let (left, top, w, _) = bounds(s.active());
        s.draft(|m| {
            if m.name == name {
                m.on = on;
                m.mirror_of.clear();
                if on {
                    (m.x, m.y) = (left + w, top);
                }
            }
        });
    });
}

fn change_selected<T>(pick: impl FnOnce(&Monitor) -> Option<T>, set: impl Fn(&mut Monitor, &T)) {
    change(|s| {
        if let Some(value) = s.selected().filter(|m| m.on).and_then(pick) {
            s.resize_selected(|m| set(m, &value));
        }
    });
}

fn set_mode(pick: impl FnOnce(&Monitor) -> Option<(i64, i64, f64)>) {
    change_selected(pick, |m, &(w, h, r)| {
        (m.mode, m.width, m.height) = (mode_key((w, h, r)), w, h);
        let offered = scales(&Monitor { scale: 1.0, ..m.clone() });
        if !offered.iter().any(|s| (s - m.scale).abs() < 0.001) {
            m.scale = offered.iter().copied().min_by(|a, b| (a - m.scale).abs().total_cmp(&(b - m.scale).abs())).unwrap_or(1.0);
        }
    });
}

fn set_resolution(index: i32) {
    set_mode(|m| {
        let &(w, h) = resolutions(m).get(index as usize)?;
        Some((w, h, *rates(m, (w, h)).first()?))
    });
}

fn set_rate(index: i32) {
    set_mode(|m| {
        let (w, h, _) = parse_mode(&m.mode)?;
        Some((w, h, *rates(m, (w, h)).get(index as usize)?))
    });
}

fn set_scale(index: i32) {
    change_selected(|m| scales(m).get(index as usize).copied(), |m, &scale| m.scale = scale);
}

fn set_rotation(index: i32) {
    change_selected(|m| rotations(m).get(index as usize).copied(), |m, &transform| m.transform = transform);
}

pub fn describe() -> String {
    with(|s| {
        let one = |m: &Monitor| {
            let mirror = if m.mirror_of.is_empty() { String::new() } else { format!(" mirror {}", m.mirror_of) };
            format!("{}{} {} {}x{} {}% t{}{mirror}", m.name, if m.on { "" } else { "(off)" }, m.mode, m.x, m.y, (m.scale * 100.0).round(), m.transform)
        };
        let list: Vec<String> = s.draft.iter().map(one).collect();
        format!(
            "phase={}, layout={}, selected={}, error={:?}, displays=[{}]",
            s.phase.label(),
            format!("{:?}", layout_of(&s.monitors)).to_lowercase(),
            s.selected,
            s.error(),
            list.join("; ")
        )
    })
}

pub fn start() {
    let lists = with(|s| s.lists.clone());
    windows::publish("display.monitors.lists", move |w| {
        crate::slint_set!(w.global::<crate::Display>(),
            set_names => ModelRc::from(lists.names.clone()), set_tiles => ModelRc::from(lists.tiles.clone()),
            set_resolutions => ModelRc::from(lists.resolutions.clone()), set_rates => ModelRc::from(lists.rates.clone()),
            set_scales => ModelRc::from(lists.scales.clone()), set_rotations => ModelRc::from(lists.rotations.clone()),
            on_select => select, on_set_enabled => set_enabled, on_drag => drag, on_move_to => move_to,
            on_set_layout => |i| { set_layout(LAYOUTS[i as usize], false); },
            on_set_resolution => set_resolution, on_set_rate => set_rate, on_set_scale => set_scale, on_set_rotation => set_rotation,
            on_keep => keep, on_revert => || { revert(); },
        );
    });
    publish();
    if !compositor::available() {
        return;
    }
    compositor::on_outputs_changed(refresh_soon);
    compositor::on_reloaded(reloaded);
    refresh();
}
