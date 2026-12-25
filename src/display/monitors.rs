//! The compositor's displays, as the Displays panel shows and changes them: mode, scale, rotation,
//! layout and position. What could leave a screen dark goes back by itself after 15 s unless it is
//! kept. An arrangement is remembered for the displays it was made with, as the compositor
//! forgets it when it reads its config again.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use slint::{ModelRc, SharedString, VecModel};

use crate::bar::panels;
use crate::components::sync_rows;
pub use crate::core::compositor::Monitor;
use crate::core::compositor::{self, mode_key, parse_mode};
use crate::core::{Coalesce, files, paths, windows};
use crate::notifications::osd;
use crate::{DisplayTile, MonitorsState};

const KEEP: i32 = 15;
const SCALES: [f64; 8] = [1.0, 1.25, 1.5, 1.6, 1.75, 2.0, 2.5, 3.0];
const ROTATIONS: [&str; 8] = ["Normal", "90°", "180°", "270°", "Flipped", "Flipped 90°", "Flipped 180°", "Flipped 270°"];
const LAYOUTS: [&str; 3] = ["extend", "mirror", "single"];

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedMonitor {
    name: String,
    #[serde(default)]
    model: String,
    #[serde(default = "yes")]
    on: bool,
    mode: String,
    x: f64,
    y: f64,
    scale: f64,
    transform: f64,
    mirror_of: String,
}

fn yes() -> bool {
    true
}

/// Whether an output is the laptop's own display.
pub fn internal(output: &str) -> bool {
    ["eDP-", "LVDS-", "DSI-"].iter().any(|p| output.starts_with(p))
}

impl Monitor {
    pub fn from_json(m: &Value) -> Option<Monitor> {
        let s: SavedMonitor = serde_json::from_value(m.clone()).ok()?;
        if s.name.is_empty() {
            return None;
        }
        let mode = if s.mode.is_empty() { "preferred".into() } else { s.mode };
        let (width, height, _) = parse_mode(&mode).unwrap_or((1, 1, 0.0));
        Some(Monitor {
            name: s.name,
            model: s.model,
            on: s.on,
            focused: false,
            width,
            height,
            mode,
            modes: Vec::new(),
            scale: if s.scale > 0.0 { s.scale } else { 1.0 },
            transform: (s.transform.round() as i64).clamp(0, 7),
            x: s.x.round() as i64,
            y: s.y.round() as i64,
            mirror_of: s.mirror_of,
            inches: 0.0,
        })
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(SavedMonitor {
            name: self.name.clone(),
            model: self.model.clone(),
            on: self.on,
            mode: self.mode.clone(),
            x: self.x as f64,
            y: self.y as f64,
            scale: self.scale,
            transform: self.transform as f64,
            mirror_of: self.mirror_of.clone(),
        })
        .unwrap_or(Value::Null)
    }

    pub fn internal(&self) -> bool {
        internal(&self.name)
    }

    /// Logical size after rotation and scale; falls back to first advertised mode or 1920×1080
    /// when a previously disabled monitor has placeholder 1×1 dimensions.
    fn size(&self) -> (i64, i64) {
        let (raw_w, raw_h) = if self.width <= 1 || self.height <= 1 {
            self.modes.first().and_then(|k| parse_mode(k)).map_or((1920, 1080), |(w, h, _)| (w, h))
        } else {
            (self.width, self.height)
        };
        let (w, h) = if self.transform % 2 == 1 { (raw_h, raw_w) } else { (raw_w, raw_h) };
        (((w as f64 / self.scale).round() as i64).max(1), ((h as f64 / self.scale).round() as i64).max(1))
    }

    pub fn off(&self) -> Monitor {
        Monitor { on: false, ..self.clone() }
    }
}

/// Every display, those turned off included, the active ones first.
pub async fn read() -> Option<Vec<Monitor>> {
    compositor::monitors().await.map(sorted)
}

fn sorted(mut monitors: Vec<Monitor>) -> Vec<Monitor> {
    monitors.sort_by(|a, b| b.on.cmp(&a.on).then_with(|| a.name.cmp(&b.name)));
    monitors
}

pub async fn apply(monitors: &[Monitor]) -> Result<(), String> {
    compositor::arrange(monitors).await.map_err(|e| if e.is_empty() { "Display change failed.".into() } else { e })
}

fn bounds<'a>(monitors: impl Iterator<Item = &'a Monitor> + Clone) -> (i64, i64, i64, i64) {
    let left = monitors.clone().map(|m| m.x).min().unwrap_or(0);
    let top = monitors.clone().map(|m| m.y).min().unwrap_or(0);
    let right = monitors.clone().map(|m| m.x + m.size().0).max().unwrap_or(1);
    let bottom = monitors.map(|m| m.y + m.size().1).max().unwrap_or(1);
    (left, top, (right - left).max(1), (bottom - top).max(1))
}

fn layout_of(monitors: &[Monitor]) -> &'static str {
    let on: Vec<&Monitor> = monitors.iter().filter(|m| m.on).collect();
    if on.len() <= 1 {
        return "single";
    }
    let shared = on.iter().enumerate().any(|(i, a)| on[..i].iter().any(|b| (a.x, a.y) == (b.x, b.y)));
    if shared || on.iter().any(|m| !m.mirror_of.is_empty()) { "mirror" } else { "extend" }
}

fn scales(m: &Monitor) -> Vec<f64> {
    let even = |s: f64| [m.width, m.height].iter().all(|&px| (px as f64 / s - (px as f64 / s).round()).abs() < 0.01);
    let mut out: Vec<f64> = SCALES.into_iter().filter(|&s| even(s)).collect();
    if !out.iter().any(|s| (s - m.scale).abs() < 0.001) {
        out.push(m.scale);
        out.sort_by(f64::total_cmp);
    }
    out
}

/// The sizes a display offers, the largest first.
fn resolutions(m: &Monitor) -> Vec<(i64, i64)> {
    let mut out: Vec<(i64, i64)> = m.modes.iter().filter_map(|k| parse_mode(k)).map(|(w, h, _)| (w, h)).collect();
    out.dedup();
    out
}

/// The refresh rates at its size, the fastest first; of those that read the same (59.94 and 60), the first.
fn rates(m: &Monitor, size: (i64, i64)) -> Vec<f64> {
    let mut out: Vec<f64> = m.modes.iter().filter_map(|k| parse_mode(k)).filter(|&(w, h, _)| (w, h) == size).map(|(.., r)| r).collect();
    out.dedup_by_key(|r| r.round() as i64);
    out
}

/// What people call it: its model, with the port when two are alike.
fn title(m: &Monitor, all: &[Monitor]) -> String {
    let alike = all.iter().filter(|o| o.model == m.model).count() > 1;
    match (m.internal(), m.model.as_str()) {
        (true, _) => "Built-in display".into(),
        (_, "") => m.name.clone(),
        (_, model) if alike => format!("{model} ({})", m.name),
        (_, model) => model.into(),
    }
}

fn detail(m: &Monitor) -> String {
    let size = (m.inches > 0.0).then(|| format!("{}″", m.inches));
    let mode = if m.on { parse_mode(&m.mode).map(|(w, h, r)| format!("{w} × {h} · {} Hz", r.round())) } else { Some("Off".into()) };
    size.into_iter().chain(mode).collect::<Vec<_>>().join(" · ")
}

/// Where a display dropped at (x, y) lands: against the nearest side of another, lined up with it when close to that.
fn land(m: &Monitor, others: &[&Monitor], (x, y): (i64, i64)) -> (i64, i64) {
    let (w, h) = m.size();
    let along = |at: i64, len: i64, start: i64, room: i64| {
        let near = room.min(len) / 7;
        let lined = [start, start + room - len, start + (room - len) / 2].into_iter().find(|to| (to - at).abs() <= near);
        lined.unwrap_or_else(|| at.clamp(start - len + near, start + room - near))
    };
    let free = |&(px, py): &(i64, i64)| {
        others.iter().all(|o| {
            let (ow, oh) = o.size();
            px >= o.x + ow || px + w <= o.x || py >= o.y + oh || py + h <= o.y
        })
    };
    let sides = |o: &&Monitor| {
        let (ow, oh) = o.size();
        let (ax, ay) = (along(x, w, o.x, ow), along(y, h, o.y, oh));
        // The side its middle is on, beside sooner than above, as displays mostly stand.
        let (dx, dy) = ((2 * (x - o.x) + w - ow) as f64 / (w + ow) as f64, (2 * (y - o.y) + h - oh) as f64 / (h + oh) as f64);
        let toward = if dx.abs() * 1.5 >= dy.abs() { i32::from(dx > 0.0) } else { 2 + i32::from(dy > 0.0) };
        let far = |n: i32| if n == toward { 0 } else { w + ow + h + oh };
        [(0, (o.x - w, ay)), (1, (o.x + ow, ay)), (2, (ax, o.y - h)), (3, (ax, o.y + oh))].map(|(n, at)| (far(n), at))
    };
    let near = |&(far, (px, py)): &(i64, (i64, i64))| far.pow(2) + (px - x).pow(2) + (py - y).pow(2);
    others.iter().flat_map(sides).filter(|(_, at)| free(at)).min_by_key(near).map_or((m.x, m.y), |(_, at)| at)
}

fn rotations(m: &Monitor) -> Vec<i64> {
    (0..4).chain((m.transform >= 4).then_some(m.transform)).collect()
}

/// An arrangement someone chose, and what the compositor's config had the same displays at.
#[derive(Clone)]
struct Kept {
    was: Vec<Monitor>,
    now: Vec<Monitor>,
}

/// Whether these are the same displays, on the same outputs.
fn same(a: &[Monitor], b: &[Monitor]) -> bool {
    a.len() == b.len() && a.iter().all(|a| b.iter().any(|b| (&a.name, &a.model) == (&b.name, &b.model)))
}

/// Whether the displays stand the same.
fn alike(a: &[Monitor], b: &[Monitor]) -> bool {
    let place = |m: &Monitor| (m.mode.clone(), m.transform, m.mirror_of.clone(), if m.mirror_of.is_empty() { (m.x, m.y) } else { (0, 0) });
    let fits = |a: &Monitor, b: &Monitor| a.on == b.on && (!a.on || (place(a) == place(b) && (a.scale - b.scale).abs() < 0.01));
    same(a, b) && a.iter().all(|a| b.iter().any(|b| a.name == b.name && fits(a, b)))
}

/// Remembers an arrangement for its displays, unless it is the one the config has.
fn remember(kept: &mut Vec<Kept>, was: Vec<Monitor>, now: Vec<Monitor>) {
    let before = kept.iter().position(|k| same(&k.now, &now)).map(|i| kept.remove(i));
    let was = before.filter(|k| alike(&k.now, &was)).map_or(was, |k| k.was);
    if !alike(&was, &now) {
        kept.push(Kept { was, now });
    }
}

fn kept_path() -> PathBuf {
    paths::data_dir().join("displays.json")
}

fn kept() -> Vec<Kept> {
    let text = std::fs::read_to_string(kept_path()).unwrap_or_default();
    let all: Vec<[Vec<Value>; 2]> = serde_json::from_str(&text).unwrap_or_default();
    let monitors = |list: &[Value]| list.iter().filter_map(Monitor::from_json).collect();
    all.iter().map(|[was, now]| Kept { was: monitors(was), now: monitors(now) }).collect()
}

fn keep_arrangement(was: Vec<Monitor>, now: Vec<Monitor>) {
    let mut kept = kept();
    remember(&mut kept, was, now);
    let json = |list: &[Monitor]| Value::from_iter(list.iter().map(Monitor::to_json));
    let text = Value::from_iter(kept.iter().map(|k| Value::from_iter([json(&k.was), json(&k.now)]))).to_string();
    if let Err(e) = files::write_atomic(&kept_path(), text) {
        eprintln!("speshell: {}: {e}", kept_path().display());
    }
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
        let extend = layout_of(&self.draft) == "extend";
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

    fn draft_layout(&mut self, mode: &str) {
        let Some(selected) = self.selected().cloned() else { return };
        let next_x = Cell::new(selected.size().0);
        self.draft(|m| {
            let own = m.name == selected.name;
            m.on = mode != "single" || own;
            m.mirror_of = if mode == "mirror" && !own { selected.name.clone() } else { String::new() };
            if own || mode != "extend" {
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
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// Whether a change is under way or waits to be kept, which the lid stays out of.
pub fn holds_lid() -> bool {
    with(|s| s.phase.busy())
}

/// The output of the display the panel shows, and whether that display is on.
pub fn selected() -> Option<(String, bool)> {
    with(|s| s.selected().map(|m| (m.name.clone(), m.on)))
}

/// The displays with one moved, the first pixel of them all at 0, 0.
fn moved(monitors: &[Monitor], name: &str, at: (i64, i64)) -> Vec<Monitor> {
    let mut out = monitors.to_vec();
    out.iter_mut().filter(|m| m.name == name).for_each(|m| (m.x, m.y) = at);
    let (left, top, ..) = bounds(out.iter().filter(|m| m.on));
    out.iter_mut().for_each(|m| (m.x, m.y) = (m.x - left, m.y - top));
    out
}

fn tiles(s: &State) -> (Vec<DisplayTile>, (f32, f32)) {
    let tile = |m: &Monitor, x: i64, y: i64| {
        let (w, h) = m.size();
        let index = s.draft.iter().position(|d| d.name == m.name).map_or(-1, |i| i as i32);
        DisplayTile { index, name: title(m, &s.draft).into(), x: x as f32, y: y as f32, w: w as f32, h: h as f32, selected: m.name == s.selected }
    };
    if layout_of(&s.draft) != "mirror" {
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
    let name = |m: &Monitor| if m.on || layout == "single" { title(m, &s.draft) } else { format!("{} · Off", title(m, &s.draft)) };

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
        layout: idx(LAYOUTS.iter().position(|l| *l == layout)).max(0),
        error: if s.change_error.is_empty() { &s.read_error } else { &s.change_error }.into(),
        restoring: matches!(s.phase, Phase::Reverting { .. }),
        can_retry: matches!(s.phase, Phase::RetryRevert { .. }),
        title: sel.map(|m| title(m, &s.draft)).unwrap_or_default().into(),
        detail: sel.map(detail).unwrap_or_default().into(),
        selected_on: on,
        can_turn_off: on && active > 2 && layout == "extend",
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
        s.draft_layout("extend");
        s.draft.clone()
    });
    run(draft, Phase::Restoring)
}

/// Brings the panel back where its screen went with the change, as it asks whether to keep that.
fn follow_panel() {
    if !panels::showing().is_empty() {
        return;
    }
    let screen = with(|s| {
        let shows = || s.monitors.iter().filter(|m| m.on && m.mirror_of.is_empty());
        let (was, _) = s.watched.take_if(|(was, at)| at.elapsed() < Duration::from_secs(3) && !shows().any(|m| m.name == *was))?;
        shows().find(|m| m.focused).or_else(|| shows().find(|m| m.name != was)).map(|m| m.name.clone())
    });
    if let Some(screen) = screen {
        panels::open_at("display", &screen, None);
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

fn run(monitors: Vec<Monitor>, phase: Phase) -> bool {
    if monitors.is_empty() || with(|s| s.phase.running()) {
        return false;
    }
    with(|s| {
        s.phase = phase;
        s.change_error.clear();
        s.watched = panels::placed().filter(|_| panels::showing() == "display").map(|(screen, _)| (screen, Instant::now()));
    });
    publish();
    let _ = slint::spawn_local(async move {
        let result = apply(&monitors).await;
        finish(result);
    });
    true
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
                } else if layout_of(&draft) == "mirror" {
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
    let failed = if !connected.iter().any(|m| m.on) {
        "Could not revert displays: none of the previous active displays is connected."
    } else if run(connected, Phase::Reverting { rollback, reason: reason.clone() }) {
        return true;
    } else {
        "Could not start display rollback."
    };
    with(|s| {
        s.phase = Phase::Idle;
        s.change_error = if reason.is_empty() { failed.into() } else { reason };
    });
    publish();
    false
}

pub fn revert() -> bool {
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

/// Applies the draft; false, and back to what is, when it can't.
fn run_draft(phase: Phase) -> bool {
    if run(with(|s| s.draft.clone()), phase) {
        return true;
    }
    with(State::reset_draft);
    publish();
    false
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
        Some(rollback) => _ = run_draft(Phase::Applying { rollback }),
        None => publish(),
    }
}

/// Makes a change that is kept at once, unless one that waits would be kept with it.
fn rearrange(announce: bool, f: impl FnOnce(&mut State)) -> bool {
    if with(|s| matches!(s.phase, Phase::Confirming { .. })) {
        change(f);
        return true;
    }
    let rollback = with(|s| {
        (!s.phase.running() && s.monitors.len() > 1).then(|| {
            f(s);
            s.monitors.clone()
        })
    });
    rollback.is_some_and(|rollback| run_draft(Phase::Layout { rollback, announce }))
}

fn set_layout(mode: &str, announce: bool) -> bool {
    if mode == "single" {
        change(|s| s.draft_layout(mode));
        return true;
    }
    rearrange(announce, |s| s.draft_layout(mode))
}

pub fn can_mirror() -> bool {
    with(|s| s.monitors.len() > 1)
}

pub fn mirrored() -> bool {
    with(|s| layout_of(&s.monitors) == "mirror")
}

pub fn toggle_mirror() -> String {
    let mirrored = with(|s| {
        (!s.phase.busy()).then(|| {
            s.selected = compositor::focused_output();
            s.reset_draft();
            layout_of(&s.monitors) == "mirror"
        })
    });
    let started = mirrored.is_some_and(|mirrored| set_layout(if mirrored { "extend" } else { "mirror" }, true));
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

/// An arrow key moves the selected display to that side of the others: left, right, above or below.
fn move_to(side: i32) {
    let landed = with(|s| {
        let m = s.selected().filter(|m| m.on && s.active().count() > 1 && layout_of(&s.draft) == "extend")?;
        let (left, top, w, h) = bounds(s.active().filter(|o| o.name != m.name));
        let (own_w, own_h) = m.size();
        let at = [(left - own_w, top), (left + w, top), (left, top - own_h), (left, top + h)][side.clamp(0, 3) as usize];
        Some((m.name.clone(), landing(s, m, at)))
    });
    if let Some((name, at)) = landed {
        place(&name, at);
    }
}

fn select(index: i32) {
    let over = with(|s| {
        let m = s.draft.get(index as usize)?;
        let over = !m.on && layout_of(&s.draft) == "single";
        s.selected = m.name.clone();
        Some(over)
    });
    // While only one is on, choosing another goes over to it.
    if over == Some(true) {
        set_layout("single", false);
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
            layout_of(&s.monitors),
            s.selected,
            if s.change_error.is_empty() { &s.read_error } else { &s.change_error },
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
            on_set_layout => |i| { set_layout(LAYOUTS.get(i as usize).copied().unwrap_or("extend"), false); },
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

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(name: &str, mode: &str, scale: f64, transform: i64, x: i64) -> Monitor {
        let (width, height, _) = parse_mode(mode).unwrap();
        Monitor {
            name: name.into(),
            model: String::new(),
            on: true,
            focused: false,
            width,
            height,
            mode: mode.into(),
            modes: Vec::new(),
            scale,
            transform,
            x,
            y: 0,
            mirror_of: String::new(),
            inches: 0.0,
        }
    }

    #[test]
    fn sizes_layouts_and_the_lid_json() {
        let laptop = monitor("eDP-1", "1920x1200@60.00", 1.25, 1, 0);
        let external = Monitor { mirror_of: "eDP-1".into(), ..monitor("DP-2", "2560x1440@144.00", 1.0, 0, 960) };
        let off = Monitor { on: false, ..monitor("HDMI-A-1", "1920x1080@60.00", 1.0, 0, 0) };
        let m = sorted(vec![off.clone(), external.clone(), laptop.clone()]);
        assert_eq!(
            m.iter().map(|m| (m.name.as_str(), m.on, m.internal())).collect::<Vec<_>>(),
            [("DP-2", true, false), ("eDP-1", true, true), ("HDMI-A-1", false, false)]
        );
        assert_eq!(laptop.size(), (960, 1536));
        assert_eq!(scales(&laptop), [1.0, 1.25, 1.5, 1.6, 2.0, 2.5, 3.0]);
        assert_eq!(layout_of(&m), "mirror");
        assert_eq!(layout_of(&[laptop.clone(), Monitor { mirror_of: String::new(), ..external }]), "extend");

        let json = laptop.to_json();
        assert_eq!(Monitor::from_json(&json), Some(laptop));
        assert_eq!(Monitor::from_json(&Value::Null), None);
    }

    #[test]
    fn modes_read_as_sizes_and_rates() {
        let modes = ["1920x1080@300.00", "1920x1080@60.00", "1920x1080@59.94", "1280x720@60.00"].map(String::from).to_vec();
        let m = Monitor { modes, inches: 24.5, model: "25G64".into(), ..monitor("DP-2", "1920x1080@300.00", 1.0, 0, 0) };
        assert_eq!(resolutions(&m), [(1920, 1080), (1280, 720)]);
        assert_eq!(rates(&m, (1920, 1080)), [300.0, 60.0]);
        assert_eq!((title(&m, std::slice::from_ref(&m)), detail(&m)), ("25G64".into(), "24.5″ · 1920 × 1080 · 300 Hz".into()));
        let twin = Monitor { name: "DP-3".into(), ..m.clone() };
        assert_eq!(title(&m, &[m.clone(), twin]), "25G64 (DP-2)");
    }

    #[test]
    fn a_dropped_display_lands_beside_another() {
        let (still, m) = (monitor("DP-1", "1920x1080@60.00", 1.0, 0, 0), monitor("DP-2", "1920x1080@60.00", 1.0, 0, 1920));
        let land = |at| land(&m, &[&still], at);
        assert_eq!(land((-1500, 80)), (-1920, 0));
        assert_eq!(land((1500, 500)), (1920, 500));
        assert_eq!(land((100, -900)), (0, -1080));
        let out = moved(&[still.clone(), m.clone()], "DP-2", (-1920, 0));
        assert_eq!(out.iter().map(|m| m.x).collect::<Vec<_>>(), [1920, 0]);
    }

    #[test]
    fn an_arrangement_is_kept_until_it_is_the_configs_again() {
        let at = |mode| vec![monitor("DP-2", mode, 1.0, 0, 0)];
        let (config, second, third) = (at("1920x1080@300.00"), at("1920x1080@60.00"), at("1280x720@60.00"));
        let mut kept = Vec::new();
        remember(&mut kept, config.clone(), second.clone());
        remember(&mut kept, second, third.clone());
        assert_eq!(kept.len(), 1);
        assert!(alike(&kept[0].was, &config) && alike(&kept[0].now, &third));
        remember(&mut kept, third, config.clone());
        assert!(kept.is_empty());
        let other = vec![monitor("HDMI-A-1", "1920x1080@60.00", 1.0, 0, 0)];
        remember(&mut kept, other.clone(), vec![Monitor { scale: 1.5, ..other[0].clone() }]);
        assert!(!same(&kept[0].now, &config));
    }
}
