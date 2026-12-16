//! Hyprland's monitors for the Displays panel: draft of mode, scale, rotation, layout and
//! position, applied on request with 15 s rollback confirmation.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use slint::{ModelRc, SharedString, VecModel};

use crate::DisplayTile;
use crate::core::{Coalesce, hyprland, windows};
use crate::notifications::osd;

const KEEP: i32 = 15;
const SCALES: [f64; 8] = [1.0, 1.25, 1.5, 1.6, 1.75, 2.0, 2.5, 3.0];
const ROTATIONS: [&str; 8] = ["Normal", "90°", "180°", "270°", "Flipped", "Flipped 90°", "Flipped 180°", "Flipped 270°"];
const LAYOUTS: [&str; 3] = ["extend", "mirror", "single"];
const EDGES: [&str; 4] = ["left", "right", "above", "below"];

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub name: String,
    model: String,
    pub on: bool,
    focused: bool,
    width: i64,
    height: i64,
    mode: String,
    modes: Vec<String>,
    scale: f64,
    transform: i64,
    x: i64,
    y: i64,
    mirror_of: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedMonitor {
    name: String,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    #[serde(default)]
    scale: f64,
    #[serde(default)]
    transform: f64,
    #[serde(default)]
    mirror_of: String,
}

fn parse_mode(text: &str) -> Option<(i64, i64, f64)> {
    let text = text.trim();
    let (size, rate) = text.strip_suffix("Hz").unwrap_or(text).split_once('@')?;
    let (w, h) = size.split_once('x')?;
    let (w, h, r): (i64, i64, f64) = (w.parse().ok()?, h.parse().ok()?, rate.trim().parse().ok()?);
    (w > 0 && h > 0 && r > 0.0).then_some((w, h, r))
}

fn mode_key((w, h, r): (i64, i64, f64)) -> String {
    format!("{w}x{h}@{r:.2}")
}

fn mode_label(key: &str) -> String {
    let Some((w, h, r)) = parse_mode(key) else { return "Preferred".into() };
    let rate = if (r - r.round()).abs() < 0.01 { format!("{}", r.round()) } else { format!("{r:.2}") };
    format!("{w}x{h}@{rate}Hz")
}

impl Monitor {
    pub fn from_hyprland(m: &Value, names: &HashMap<i64, String>) -> Option<Monitor> {
        let int = |key: &str| m.get(key).and_then(Value::as_i64).unwrap_or(0);
        let rate = m.get("refreshRate").and_then(Value::as_f64).unwrap_or(0.0);
        let current = (int("width") > 0 && int("height") > 0 && rate > 0.0).then_some((int("width"), int("height"), rate));
        let mut modes: Vec<_> =
            m.get("availableModes").and_then(Value::as_array).into_iter().flatten().filter_map(|v| parse_mode(v.as_str()?)).chain(current).collect();
        modes.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(b.2.total_cmp(&a.2)));
        let mut keys: Vec<String> = modes.into_iter().map(mode_key).collect();
        keys.dedup();
        Some(Monitor {
            name: m.get("name")?.as_str()?.to_string(),
            model: m.get("model").and_then(Value::as_str).unwrap_or_default().to_string(),
            on: !m.get("disabled").and_then(Value::as_bool).unwrap_or(false),
            focused: m.get("focused").and_then(Value::as_bool).unwrap_or(false),
            width: int("width").max(1),
            height: int("height").max(1),
            mode: current.map_or_else(|| "preferred".into(), mode_key),
            modes: keys,
            scale: m.get("scale").and_then(Value::as_f64).filter(|s| *s > 0.0).unwrap_or(1.0),
            transform: int("transform").clamp(0, 7),
            x: int("x"),
            y: int("y"),
            mirror_of: m.get("mirrorOf").and_then(|v| v.as_str()?.parse().ok()).and_then(|id: i64| names.get(&id).cloned()).unwrap_or_default(),
        })
    }

    pub fn from_json(m: &Value) -> Option<Monitor> {
        let s: SavedMonitor = serde_json::from_value(m.clone()).ok()?;
        if s.name.is_empty() {
            return None;
        }
        let mode = if s.mode.is_empty() { "preferred".into() } else { s.mode };
        let (width, height, _) = parse_mode(&mode).unwrap_or((1, 1, 0.0));
        Some(Monitor {
            name: s.name,
            model: String::new(),
            on: true,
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
        })
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(SavedMonitor {
            name: self.name.clone(),
            disabled: false,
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
        ["eDP-", "LVDS-", "DSI-"].iter().any(|p| self.name.starts_with(p))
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

    fn rule(&self) -> (String, String) {
        let q = hyprland::lua_quote;
        if !self.on {
            return (format!("hl.monitor({{ output = {}, disabled = true }})", q(&self.name)), format!("{},disable", self.name));
        }
        let position = if self.mirror_of.is_empty() { format!("{}x{}", self.x, self.y) } else { "0x0".into() };
        let lua = format!(
            "hl.monitor({{ output = {}, mode = {}, position = {}, scale = {}, transform = {}, mirror = {}, disabled = false }})",
            q(&self.name),
            q(&self.mode),
            q(&position),
            self.scale,
            self.transform,
            q(&self.mirror_of)
        );
        let mut legacy = format!("{},{},{position},{},transform,{}", self.name, self.mode, self.scale, self.transform);
        if !self.mirror_of.is_empty() {
            legacy += &format!(",mirror,{}", self.mirror_of);
        }
        (lua, legacy)
    }
}

pub fn read(raw: &Value) -> Option<Vec<Monitor>> {
    let all = raw.as_array()?;
    let names: HashMap<i64, String> = all.iter().filter_map(|m| Some((m.get("id")?.as_i64()?, m.get("name")?.as_str()?.to_string()))).collect();
    Some(sorted(all.iter().filter_map(|m| Monitor::from_hyprland(m, &names)).collect()))
}

fn sorted(mut monitors: Vec<Monitor>) -> Vec<Monitor> {
    monitors.sort_by(|a, b| b.on.cmp(&a.on).then_with(|| a.name.cmp(&b.name)));
    monitors
}

pub async fn apply(monitors: &[Monitor]) -> Result<(), String> {
    for m in monitors {
        let (lua, legacy) = m.rule();
        hyprland::configure(&lua, "monitor", &legacy).await.map_err(|e| if e.is_empty() { "Display change failed.".into() } else { e })?;
    }
    Ok(())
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

fn rotations(m: &Monitor) -> Vec<i64> {
    (0..4).chain((m.transform >= 4).then_some(m.transform)).collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Phase {
    #[default]
    Idle,
    Applying,
    Confirming(i32),
    Layout,
    Reverting,
}

#[derive(Default)]
struct State {
    monitors: Vec<Monitor>,
    loaded: bool,
    draft: Vec<Monitor>,
    summary: String,
    selected: String,
    phase: Phase,
    rollback: Vec<Monitor>,
    revert_reason: String,
    change_error: String,
    read_error: String,
    announce: bool,
    read_coalesce: Coalesce,
}

impl State {
    fn busy(&self) -> bool {
        self.phase != Phase::Idle || self.read_coalesce.busy()
    }

    fn pending(&self) -> bool {
        !self.summary.is_empty()
    }

    fn running(&self) -> bool {
        matches!(self.phase, Phase::Applying | Phase::Layout | Phase::Reverting)
    }

    fn selected(&self) -> Option<&Monitor> {
        self.draft.iter().find(|m| m.name == self.selected)
    }

    fn active(&self) -> impl Iterator<Item = &Monitor> + Clone {
        self.draft.iter().filter(|m| m.on)
    }

    fn anchor(&self) -> Option<&Monitor> {
        self.active().find(|m| m.name != self.selected)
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
        self.summary.clear();
        self.ensure_selected();
    }

    fn draft(&mut self, summary: String, change: impl Fn(&mut Monitor)) {
        let mut draft = std::mem::take(&mut self.draft);
        draft.iter_mut().for_each(change);
        self.draft = sorted(draft);
        self.summary = summary;
        self.ensure_selected();
    }

    fn resize_selected(&mut self, summary: String, change: impl Fn(&mut Monitor)) {
        let Some(mut next) = self.selected().cloned() else { return };
        let (old, (x, y)) = (next.size(), (next.x, next.y));
        change(&mut next);
        let new = next.size();
        let extend = layout_of(&self.draft) == "extend";
        self.draft(summary, |m| {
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
        let summary = match mode {
            "single" => format!("Use only {}", selected.name),
            "mirror" => "Mirror displays".into(),
            _ => "Extend displays".into(),
        };
        let next_x = Cell::new(selected.size().0);
        self.draft(summary, |m| {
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
    static TAB_NAMES: Rc<VecModel<SharedString>> = Rc::new(VecModel::default());
    static TAB_ICONS: Rc<VecModel<SharedString>> = Rc::new(VecModel::default());
    static TILES: Rc<VecModel<DisplayTile>> = Rc::new(VecModel::default());
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

pub fn holds_lid() -> bool {
    with(|s| s.busy() || s.pending())
}

fn notice(s: &State) -> String {
    let error = if s.change_error.is_empty() { &s.read_error } else { &s.change_error };
    match s.phase {
        _ if !error.is_empty() => error.clone(),
        Phase::Reverting | Phase::Confirming(_) => String::new(),
        Phase::Applying | Phase::Layout => "Applying display changes.".into(),
        Phase::Idle if s.read_coalesce.busy() && !s.loaded => "Reading display state.".into(),
        Phase::Idle if s.pending() => s.summary.clone(),
        Phase::Idle if s.loaded && s.monitors.is_empty() => "No displays reported by Hyprland.".into(),
        Phase::Idle => String::new(),
    }
}

fn tiles(s: &State) -> (Vec<DisplayTile>, (f32, f32)) {
    let tile = |m: &Monitor, x: i64, y: i64| {
        let (w, h) = m.size();
        let index = s.draft.iter().position(|d| d.name == m.name).map_or(-1, |i| i as i32);
        DisplayTile { index, name: m.name.as_str().into(), x: x as f32, y: y as f32, w: w as f32, h: h as f32, selected: m.name == s.selected }
    };
    if layout_of(&s.draft) != "mirror" {
        let (left, top, w, h) = bounds(s.active());
        return (s.active().map(|m| tile(m, m.x - left, m.y - top)).collect(), (w as f32, h as f32));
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

fn position_label(s: &State) -> String {
    let (Some(m), Some(anchor)) = (s.selected(), s.anchor()) else { return "Auto".into() };
    if !m.on || layout_of(&s.draft) != "extend" {
        return "Auto".into();
    }
    let (dx, dy) = (m.x - anchor.x, m.y - anchor.y);
    let side = match (dx.abs() >= dy.abs(), dx < 0, dy < 0) {
        (true, true, _) => "Left of",
        (true, false, _) => "Right of",
        (false, _, true) => "Above",
        (false, _, false) => "Below",
    };
    format!("{side} {}", anchor.name)
}

fn publish() {
    let (tab_names, tab_icons, tile_data, apply_state) = with(|s| {
        let names = s.draft.iter().map(|m| if m.on { m.name.clone() } else { format!("{} · Off", m.name) }.into()).collect();
        let icons = s.draft.iter().map(|m| if m.on { "display".into() } else { SharedString::new() }).collect();
        let tile_data = tiles(s);

        let (shown, sel) = (hyprland::running(), s.selected().cloned());
        let (on, active, index) = (sel.as_ref().is_some_and(|m| m.on), s.active().count(), |i: Option<usize>| i.map_or(-1, |i| i as i32));
        let (modes, scale_list, rotation_list) = (
            sel.as_ref().filter(|_| on).map(|m| m.modes.clone()).unwrap_or_default(),
            sel.as_ref().map(scales).unwrap_or_default(),
            sel.as_ref().map(rotations).unwrap_or_default(),
        );
        let layout = index(LAYOUTS.iter().position(|l| *l == layout_of(&s.draft))).max(0);
        let status = match notice(s) {
            n if n.is_empty() && s.draft.len() > 1 => format!("{active} active / {} detected", s.draft.len()),
            n => n,
        };
        let (status_tone, pending, busy) = (if !s.change_error.is_empty() || !s.read_error.is_empty() { 2 } else { s.pending() as i32 }, s.pending(), s.busy());
        let (seconds_left, restoring, can_retry) =
            (if let Phase::Confirming(n) = s.phase { n } else { -1 }, s.phase == Phase::Reverting, s.phase == Phase::Idle && !s.rollback.is_empty());
        let (selected_index, selected_name, selected_caption) = (
            index(s.draft.iter().position(|m| m.name == s.selected)),
            sel.as_ref().map(|m| m.name.clone()).unwrap_or_default(),
            sel.as_ref().map_or(String::new(), |m| if m.internal() { "Built-in".into() } else { m.model.clone() }),
        );
        let (can_toggle, can_position, pos_label) =
            (sel.is_some() && !busy && (!on || active > 1), on && s.anchor().is_some() && layout_of(&s.draft) == "extend", position_label(s));
        let (mode_index, mode_labels) = (
            index(sel.as_ref().and_then(|m| modes.iter().position(|k| *k == m.mode))),
            modes.iter().map(|k| mode_label(k).into()).collect::<Vec<SharedString>>(),
        );
        let mode_text: SharedString = sel.as_ref().map_or_else(SharedString::new, |m| if m.on { mode_label(&m.mode).into() } else { "Off".into() });
        let (scale_index, scale_labels) = (
            index(sel.as_ref().and_then(|m| scale_list.iter().position(|v| (v - m.scale).abs() < 0.001))),
            scale_list.iter().map(|v| format!("{}%", (v * 100.0).round()).into()).collect::<Vec<SharedString>>(),
        );
        let (rotation_index, rotation_labels) = (
            index(sel.as_ref().and_then(|m| rotation_list.iter().position(|t| *t == m.transform))),
            rotation_list.iter().map(|&t| ROTATIONS[t as usize].into()).collect::<Vec<SharedString>>(),
        );
        let (selected_brightness_ok, map_size) = (!shown || (on && (sel.as_ref().is_some_and(Monitor::internal) || active <= 1)), tile_data.1);

        let apply_state = move |w: &windows::Win| {
            crate::slint_set!(w.global::<crate::Display>(),
                set_monitors_shown => shown, set_selected_index => selected_index, set_map_width => map_size.0, set_map_height => map_size.1,
                set_layout => layout, set_status => status.as_str().into(), set_status_tone => status_tone, set_pending => pending,
                set_busy => busy, set_seconds_left => seconds_left, set_restoring => restoring, set_can_retry => can_retry,
                set_selected_name => selected_name.as_str().into(), set_selected_caption => selected_caption.as_str().into(),
                set_selected_on => on, set_can_toggle => can_toggle, set_can_position => can_position,
                set_position_label => pos_label.as_str().into(), set_arrange_index => -1, set_mode_index => mode_index,
                set_modes => ModelRc::new(VecModel::from(mode_labels.clone())), set_mode_text => mode_text.clone(),
                set_scale_index => scale_index, set_scales => ModelRc::new(VecModel::from(scale_labels.clone())),
                set_rotation_index => rotation_index, set_rotations => ModelRc::new(VecModel::from(rotation_labels.clone())),
                set_selected_brightness_ok => selected_brightness_ok,
            );
        };
        (names, icons, tile_data.0, apply_state)
    });
    TAB_NAMES.with(|m| crate::components::sync_rows(m, tab_names));
    TAB_ICONS.with(|m| crate::components::sync_rows(m, tab_icons));
    TILES.with(|m| crate::components::sync_rows(m, tile_data));
    windows::publish("display.monitors", apply_state);
    let holds = holds_lid();
    if HELD.replace(holds) && !holds {
        crate::power::lid::follow();
    }
}

pub fn refresh() {
    if hyprland::running() && with(|s| s.read_coalesce.run_then(read_displays, publish)) {
        publish();
    }
}

async fn read_displays() {
    let raw = hyprland::json("monitors all").await;
    with(|s| match read(&raw) {
        Some(monitors) => {
            s.monitors = monitors;
            s.loaded = true;
            s.read_error.clear();
            if !s.pending() {
                s.reset_draft();
            } else {
                s.ensure_selected();
            }
        }
        None => s.read_error = "Could not read displays.".into(),
    });
}

fn refresh_soon() {
    if !with(|s| s.busy()) {
        SOON.with(|t| t.start(slint::TimerMode::SingleShot, Duration::from_millis(250), refresh));
    }
}

fn run(monitors: Vec<Monitor>, phase: Phase) -> bool {
    if monitors.is_empty() || with(|s| s.running()) {
        return false;
    }
    with(|s| {
        s.phase = phase;
        s.change_error.clear();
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
    let (phase, mirrored) = with(|s| (std::mem::replace(&mut s.phase, Phase::Idle), layout_of(&s.draft) == "mirror"));
    match phase {
        Phase::Reverting => with(|s| match &failure {
            Some(e) => s.change_error = e.clone(),
            None => {
                s.rollback.clear();
                s.change_error = std::mem::take(&mut s.revert_reason);
            }
        }),
        Phase::Layout => {
            if with(|s| std::mem::take(&mut s.announce)) {
                let title = if failure.is_some() {
                    "Display change failed"
                } else if mirrored {
                    "Displays mirrored"
                } else {
                    "Displays extended"
                };
                osd::show("display", title, failure.as_deref().unwrap_or(""));
            }
            with(|s| s.summary.clear());
            match failure {
                Some(e) => undo_failed(e),
                None => with(|s| s.rollback.clear()),
            }
        }
        _ if failure.is_some() => undo_failed(failure.unwrap_or_default()),
        _ => {
            with(|s| {
                s.summary.clear();
                s.phase = Phase::Confirming(KEEP);
            });
            COUNTDOWN.with(|t| t.start(slint::TimerMode::Repeated, Duration::from_secs(1), tick));
        }
    }
    publish();
    refresh();
}

fn tick() {
    let left = with(|s| match s.phase {
        Phase::Confirming(n) => {
            s.phase = Phase::Confirming(n - 1);
            n - 1
        }
        _ => 1,
    });
    if left <= 0 {
        revert();
    } else {
        publish();
    }
}

fn undo_failed(failure: String) {
    with(|s| s.revert_reason = failure.clone());
    if !revert() {
        with(|s| s.change_error = failure);
    }
}

pub fn revert() -> bool {
    let rollback = with(|s| (!s.rollback.is_empty() && !s.running()).then(|| s.rollback.clone()));
    let Some(rollback) = rollback else { return false };
    COUNTDOWN.with(slint::Timer::stop);
    let connected: Vec<Monitor> = with(|s| rollback.into_iter().filter(|m| s.monitors.iter().any(|o| o.name == m.name)).collect());
    let failed = if !connected.iter().any(|m| m.on) {
        "Could not revert displays: none of the previous active displays is connected."
    } else if run(connected, Phase::Reverting) {
        return true;
    } else {
        "Could not start display rollback."
    };
    with(|s| {
        s.phase = Phase::Idle;
        s.rollback.clear();
        s.change_error = failed.into();
    });
    publish();
    false
}

fn keep() {
    if !with(|s| matches!(s.phase, Phase::Confirming(_))) {
        return;
    }
    COUNTDOWN.with(slint::Timer::stop);
    with(|s| {
        s.phase = Phase::Idle;
        s.rollback.clear();
        s.change_error.clear();
    });
    publish();
    refresh();
}

fn run_draft(draft: Vec<Monitor>, phase: Phase) -> bool {
    if run(draft, phase) {
        return true;
    }
    with(|s| {
        s.rollback.clear();
        s.reset_draft();
    });
    publish();
    false
}

fn apply_draft() {
    let draft = with(|s| {
        (s.pending() && !s.busy()).then(|| {
            s.rollback = s.monitors.clone();
            s.draft.clone()
        })
    });
    if let Some(draft) = draft {
        run_draft(draft, Phase::Applying);
    }
}

fn set_layout(mode: &str) -> bool {
    if mode == "single" {
        edit(|s| s.draft_layout(mode));
        return true;
    }
    let draft = with(|s| {
        (!s.busy() && s.monitors.len() > 1).then(|| {
            s.reset_draft();
            s.draft_layout(mode);
            s.rollback = s.monitors.clone();
            s.draft.clone()
        })
    });
    draft.is_some_and(|d| run_draft(d, Phase::Layout))
}

pub fn can_mirror() -> bool {
    with(|s| s.monitors.len() > 1)
}

pub fn mirrored() -> bool {
    with(|s| layout_of(&s.monitors) == "mirror")
}

pub fn toggle_mirror() -> String {
    let mirrored = with(|s| {
        (!s.busy()).then(|| {
            s.selected = hyprland::focused_monitor();
            s.reset_draft();
            layout_of(&s.monitors) == "mirror"
        })
    });
    let started = mirrored.is_some_and(|mirrored| set_layout(if mirrored { "extend" } else { "mirror" }));
    with(|s| s.announce = started);
    match mirrored {
        Some(mirrored) if started => if mirrored { "extending" } else { "mirroring" }.into(),
        _ => {
            osd::show("display", "Displays unchanged", if mirrored.is_none() { "Another change is in progress" } else { "" });
            if mirrored.is_none() { "error: another change is in progress" } else { "error: one display only" }.into()
        }
    }
}

fn edit(f: impl FnOnce(&mut State)) {
    with(|s| {
        if !s.busy() {
            f(s);
        }
    });
    publish();
}

fn select(index: i32) {
    with(|s| {
        if let Some(m) = s.draft.get(index as usize) {
            s.selected = m.name.clone();
        }
    });
    publish();
}

fn set_enabled(on: bool) {
    edit(|s| {
        let Some(name) = s.selected().map(|m| m.name.clone()) else { return };
        if !on && s.active().count() <= 1 {
            return;
        }
        let (left, top, w, _) = bounds(s.active());
        s.draft(format!("{} {name}", if on { "Enable" } else { "Turn off" }), |m| {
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

fn edit_selected<T>(pick: impl FnOnce(&Monitor) -> Option<(String, T)>, apply_fn: impl Fn(&mut Monitor, &T)) {
    edit(|s| {
        let Some((summary, val)) = s.selected().filter(|m| m.on).and_then(pick) else { return };
        s.resize_selected(summary, |m| apply_fn(m, &val));
    });
}

fn set_mode(index: i32) {
    edit_selected(
        |m| {
            let key = m.modes.get(index as usize)?;
            let dims = parse_mode(key)?;
            Some((format!("Set {} to {}", m.name, mode_label(key)), dims))
        },
        |m, &(w, h, r)| {
            (m.mode, m.width, m.height) = (mode_key((w, h, r)), w, h);
            let offered = scales(&Monitor { scale: 1.0, ..m.clone() });
            if !offered.iter().any(|s| (s - m.scale).abs() < 0.001) {
                m.scale = offered.iter().copied().min_by(|a, b| (a - m.scale).abs().total_cmp(&(b - m.scale).abs())).unwrap_or(1.0);
            }
        },
    );
}

fn set_scale(index: i32) {
    edit_selected(
        |m| {
            let &scale = scales(m).get(index as usize)?;
            Some((format!("Set {} to {}%", m.name, (scale * 100.0).round()), scale))
        },
        |m, &scale| m.scale = scale,
    );
}

fn set_rotation(index: i32) {
    edit_selected(
        |m| {
            let &transform = rotations(m).get(index as usize)?;
            Some((format!("Turn {} to {}", m.name, ROTATIONS[transform as usize].to_lowercase()), transform))
        },
        |m, &transform| m.transform = transform,
    );
}

/// Places the selected display beside its anchor, keeping other active displays non-overlapping.
fn arrange(index: i32) {
    edit(|s| {
        let (Some(sel), Some(anchor)) = (s.selected().cloned(), s.anchor().cloned()) else { return };
        let edge = EDGES.get(index as usize).copied().unwrap_or("right");
        let (sw, sh) = sel.size();
        let (aw, ah) = anchor.size();
        let (sx, sy) = match edge {
            "left" => (anchor.x - sw, anchor.y),
            "above" => (anchor.x, anchor.y - sh),
            "below" => (anchor.x, anchor.y + ah),
            _ => (anchor.x + aw, anchor.y),
        };
        s.draft(format!("Place {} {edge} of {}", sel.name, anchor.name), |m| {
            if m.name == sel.name {
                m.on = true;
                m.mirror_of.clear();
                (m.x, m.y) = (sx, sy);
            } else if m.name == anchor.name {
                m.on = true;
                m.mirror_of.clear();
            } else if m.on {
                let (mw, mh) = m.size();
                if m.x < sx + sw && m.x + mw > sx && m.y < sy + sh && m.y + mh > sy {
                    match edge {
                        "left" => m.x -= sw,
                        "above" => m.y -= sh,
                        "below" => m.y += sh,
                        _ => m.x += sw,
                    }
                }
            }
        });
    });
}

pub fn describe() -> String {
    with(|s| {
        let one = |m: &Monitor| {
            let mirror = if m.mirror_of.is_empty() { String::new() } else { format!(" mirror {}", m.mirror_of) };
            format!("{}{} {} {}x{} {}% t{}{mirror}", m.name, if m.on { "" } else { "(off)" }, m.mode, m.x, m.y, (m.scale * 100.0).round(), m.transform)
        };
        let list: Vec<String> = s.draft.iter().map(one).collect();
        format!(
            "phase={:?}, layout={}, pending={:?}, selected={}, error={:?}, rollback={}, displays=[{}]",
            s.phase,
            layout_of(&s.monitors),
            s.summary,
            s.selected,
            notice(s),
            s.rollback.len(),
            list.join("; ")
        )
    })
}

pub fn start() {
    let (names, icons, tiles) = (TAB_NAMES.with(Rc::clone), TAB_ICONS.with(Rc::clone), TILES.with(Rc::clone));
    windows::publish("display.monitors.lists", move |w| {
        crate::slint_set!(w.global::<crate::Display>(),
            set_tab_names => ModelRc::from(names.clone()), set_tab_icons => ModelRc::from(icons.clone()),
            set_tiles => ModelRc::from(tiles.clone()), on_select => select, on_set_enabled => set_enabled,
            on_set_layout => |i| { set_layout(LAYOUTS.get(i as usize).copied().unwrap_or("extend")); },
            on_arrange => arrange, on_set_mode => set_mode, on_set_scale => set_scale, on_set_rotation => set_rotation,
            on_apply => apply_draft, on_reset => || edit(State::reset_draft), on_keep => keep, on_revert => || { revert(); },
        );
    });
    publish();
    if !hyprland::running() {
        return;
    }
    hyprland::on_monitors_changed(refresh_soon);
    refresh();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_hyprland_monitors_and_speshell_lid_json() {
        let raw: Value = serde_json::from_str(
            r#"[{"id": 0, "name": "eDP-1", "width": 1920, "height": 1200, "refreshRate": 60.00200, "x": 0, "y": 0, "scale": 1.25,
                 "transform": 1, "disabled": false, "mirrorOf": "none", "availableModes": ["1920x1200@60.00Hz", "1280x800@59.81Hz"]},
                {"id": 1, "name": "DP-2", "width": 2560, "height": 1440, "refreshRate": 143.99800, "x": 960, "y": 0, "scale": 1.00,
                 "disabled": false, "mirrorOf": "0"},
                {"id": 2, "name": "HDMI-A-1", "width": 0, "height": 0, "refreshRate": 0, "x": 0, "y": 0, "scale": 1, "disabled": true}]"#,
        )
        .unwrap();
        let m = read(&raw).unwrap();
        assert_eq!(
            m.iter().map(|m| (m.name.as_str(), m.on, m.internal())).collect::<Vec<_>>(),
            [("DP-2", true, false), ("eDP-1", true, true), ("HDMI-A-1", false, false)]
        );
        assert_eq!((m[1].mode.as_str(), m[1].scale, m[0].x, m[2].mode.as_str()), ("1920x1200@60.00", 1.25, 960, "preferred"));
        assert_eq!((m[1].modes.clone(), m[0].mode.as_str()), (vec!["1920x1200@60.00".to_string(), "1280x800@59.81".into()], "2560x1440@144.00"));
        assert_eq!((m[1].mirror_of.as_str(), m[0].mirror_of.as_str()), ("", "eDP-1"));
        assert_eq!(m[1].size(), (960, 1536));
        assert_eq!(scales(&m[1]), [1.0, 1.25, 1.5, 1.6, 2.0, 2.5, 3.0]);
        assert_eq!(layout_of(&m), "mirror");

        let speshell: Value = serde_json::from_str(
            r#"{"name": "eDP-1", "description": "", "disabled": false, "focused": true, "width": 1920, "height": 1200,
                "mode": "1920x1200@60.00", "scale": 1.25, "x": 0, "y": 0, "mirrorOf": "", "modes": []}"#,
        )
        .unwrap();
        let parked = Monitor::from_json(&speshell).unwrap();
        assert_eq!(parked, Monitor { transform: 0, focused: false, modes: Vec::new(), ..m[1].clone() });
        assert_eq!(Monitor::from_json(&parked.to_json()), Some(parked));
        assert_eq!(Monitor::from_json(&Value::Null), None);
    }
}
