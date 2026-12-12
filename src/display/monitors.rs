//! Hyprland's monitors for the Displays panel: a draft of each display's mode, scale,
//! rotation, place and on or off, and of the layout, applied on request and put back unless
//! kept within 15 s. Extend and Mirror apply at once around the selected display, as the
//! launcher's !mirror does. While a change applies or a draft waits, the lid leaves the
//! displays alone. Under a Lua config each display is one `hl.monitor()` eval, else a monitor
//! rule; the first one Hyprland refuses stops the change, and what went before is put back.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use slint::{ModelRc, SharedString, VecModel};

use crate::core::{hyprland, windows};
use crate::notifications::osd;
use crate::{DisplayTile, TabItem};

/// How long a change waits to be kept.
const KEEP: i32 = 15;
/// The scales offered, those that divide the mode evenly.
const SCALES: [f64; 8] = [1.0, 1.25, 1.5, 1.6, 1.75, 2.0, 2.5, 3.0];
/// Hyprland's transforms, by number.
const ROTATIONS: [&str; 8] = ["Normal", "90°", "180°", "270°", "Flipped", "Flipped 90°", "Flipped 180°", "Flipped 270°"];
const LAYOUTS: [&str; 3] = ["extend", "mirror", "single"];
const EDGES: [&str; 4] = ["left", "right", "above", "below"];

/// A display as Hyprland's `j/monitors all` has it, and as a monitor rule sets it up.
#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub name: String,
    model: String,
    pub on: bool,
    focused: bool,
    /// The mode's size in pixels, before rotation.
    width: i64,
    height: i64,
    /// Its key, "2560x1440@165.00", or "preferred"; and the ones it has, largest first.
    mode: String,
    modes: Vec<String>,
    scale: f64,
    transform: i64,
    /// In logical pixels.
    x: i64,
    y: i64,
    /// The display it mirrors, or "".
    mirror_of: String,
}

/// A mode as Hyprland writes it, "2560x1440@165.00Hz", or as its key.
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

/// "2560x1440@165Hz", with the rate's decimals only when it has them.
fn mode_label(key: &str) -> String {
    let Some((w, h, r)) = parse_mode(key) else { return "Preferred".into() };
    let rate = if (r - r.round()).abs() < 0.01 { format!("{}", r.round()) } else { format!("{r:.2}") };
    format!("{w}x{h}@{rate}Hz")
}

impl Monitor {
    /// One of `j/monitors all`; `names` names the displays by id, as mirrorOf has them.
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
            // The mirrored display's id, as a string, or "none".
            mirror_of: m.get("mirrorOf").and_then(|v| v.as_str()?.parse().ok()).and_then(|id: i64| names.get(&id).cloned()).unwrap_or_default(),
        })
    }

    /// A display saved in lid.json while the lid is closed.
    pub fn from_json(m: &Value) -> Option<Monitor> {
        let mode = m.get("mode").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("preferred").to_string();
        let (width, height, _) = parse_mode(&mode).unwrap_or((1, 1, 0.0));
        let number = |key: &str| m.get(key).and_then(Value::as_f64).unwrap_or(0.0).round() as i64;
        Some(Monitor {
            name: m.get("name")?.as_str().filter(|n| !n.is_empty())?.to_string(),
            model: String::new(),
            on: true,
            focused: false,
            width,
            height,
            mode,
            modes: Vec::new(),
            scale: m.get("scale").and_then(Value::as_f64).filter(|s| *s > 0.0).unwrap_or(1.0),
            transform: number("transform").clamp(0, 7),
            x: number("x"),
            y: number("y"),
            mirror_of: m.get("mirrorOf").and_then(Value::as_str).unwrap_or("").to_string(),
        })
    }

    pub fn to_json(&self) -> Value {
        json!({ "name": self.name, "disabled": false, "mode": self.mode, "x": self.x, "y": self.y, "scale": self.scale,
                "transform": self.transform, "mirrorOf": self.mirror_of })
    }

    pub fn internal(&self) -> bool {
        ["eDP-", "LVDS-", "DSI-"].iter().any(|p| self.name.starts_with(p))
    }

    /// Its size on the desktop, in logical pixels: turned, then scaled.
    fn size(&self) -> (i64, i64) {
        let (w, h) = if self.transform % 2 == 1 { (self.height, self.width) } else { (self.width, self.height) };
        (((w as f64 / self.scale).round() as i64).max(1), ((h as f64 / self.scale).round() as i64).max(1))
    }

    /// This display turned off, as the lid does.
    pub fn off(&self) -> Monitor {
        Monitor { on: false, ..self.clone() }
    }

    /// The `hl.monitor()` that sets it up, and the monitor rule for a legacy config. Mirror
    /// and disabled are always sent: Hyprland merges the rule into the last one, so a mirror
    /// left out stays mirrored, and a display the lid turned off stays off.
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

/// The displays in `j/monitors all`, the ones on first, then by name; None when it isn't a list.
pub fn read(raw: &Value) -> Option<Vec<Monitor>> {
    let all = raw.as_array()?;
    let names: HashMap<i64, String> = all.iter().filter_map(|m| Some((m.get("id")?.as_i64()?, m.get("name")?.as_str()?.to_string()))).collect();
    Some(sorted(all.iter().filter_map(|m| Monitor::from_hyprland(m, &names)).collect()))
}

fn sorted(mut monitors: Vec<Monitor>) -> Vec<Monitor> {
    monitors.sort_by(|a, b| b.on.cmp(&a.on).then_with(|| a.name.cmp(&b.name)));
    monitors
}

/// Sets each display up in turn, stopping at the first Hyprland refuses.
pub async fn apply(monitors: &[Monitor]) -> Result<(), String> {
    for m in monitors {
        let (lua, legacy) = m.rule();
        hyprland::configure(&lua, "monitor", &legacy).await.map_err(|e| if e.is_empty() { "Display change failed.".into() } else { e })?;
    }
    Ok(())
}

/// The area the displays cover: left, top, width, height.
fn bounds<'a>(monitors: impl Iterator<Item = &'a Monitor> + Clone) -> (i64, i64, i64, i64) {
    let left = monitors.clone().map(|m| m.x).min().unwrap_or(0);
    let top = monitors.clone().map(|m| m.y).min().unwrap_or(0);
    let right = monitors.clone().map(|m| m.x + m.size().0).max().unwrap_or(1);
    let bottom = monitors.map(|m| m.y + m.size().1).max().unwrap_or(1);
    (left, top, (right - left).max(1), (bottom - top).max(1))
}

/// "single" with one display on; "mirror" when one mirrors another or two share a place;
/// else "extend".
fn layout_of(monitors: &[Monitor]) -> &'static str {
    let on: Vec<&Monitor> = monitors.iter().filter(|m| m.on).collect();
    if on.len() <= 1 {
        return "single";
    }
    let shared = on.iter().enumerate().any(|(i, a)| on[..i].iter().any(|b| (a.x, a.y) == (b.x, b.y)));
    if shared || on.iter().any(|m| !m.mirror_of.is_empty()) { "mirror" } else { "extend" }
}

/// The scales that divide `m`'s mode evenly, and its own.
fn scales(m: &Monitor) -> Vec<f64> {
    let even = |s: f64| [m.width, m.height].iter().all(|&px| (px as f64 / s - (px as f64 / s).round()).abs() < 0.01);
    let mut out: Vec<f64> = SCALES.into_iter().filter(|&s| even(s)).collect();
    if !out.iter().any(|s| (s - m.scale).abs() < 0.001) {
        out.push(m.scale);
        out.sort_by(f64::total_cmp);
    }
    out
}

/// The four turns, and a flipped transform when it has one.
fn rotations(m: &Monitor) -> Vec<i64> {
    (0..4).chain((m.transform >= 4).then_some(m.transform)).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Idle,
    /// The draft, then waiting to be kept, the seconds left.
    Applying,
    Confirming(i32),
    /// Mirror or Extend, which need no keeping.
    Layout,
    /// A display came or went while waiting: the next read puts the displays back.
    Interrupted,
    /// After that, the countdown, Revert, or a change refused partway.
    Reverting,
}

struct State {
    monitors: Vec<Monitor>,
    loaded: bool,
    /// The displays as the panel edits them, and as read when the draft last took them in.
    draft: Vec<Monitor>,
    base: Vec<Monitor>,
    /// What the draft changes; "" for no draft.
    summary: String,
    selected: String,
    phase: Phase,
    /// The displays before the change being applied or kept, or before a revert that failed.
    rollback: Vec<Monitor>,
    /// The change refused partway that is being put back, shown once it is.
    revert_reason: String,
    /// Until then, displays coming and going are the change itself.
    grace_until: Option<Instant>,
    change_error: String,
    read_error: String,
    /// From the launcher: the outcome shows on the OSD.
    announce: bool,
    reading: bool,
    read_due: bool,
}

impl State {
    fn busy(&self) -> bool {
        self.phase != Phase::Idle || self.reading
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

    /// The display on that the selected one is placed against.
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
        self.base = self.monitors.clone();
        self.summary.clear();
        self.ensure_selected();
    }

    /// The draft over a new read, as when a display came or went: what it changed on each
    /// display still there carries over. It goes when nothing it changed is left, or when it
    /// would leave no display on.
    fn carry_draft(&mut self) {
        let names: Vec<String> = self.monitors.iter().map(|m| m.name.clone()).collect();
        let carried: Vec<Monitor> = self
            .monitors
            .iter()
            .map(|m| {
                let (Some(before), Some(drafted)) = (self.base.iter().find(|b| b.name == m.name), self.draft.iter().find(|d| d.name == m.name)) else {
                    return m.clone();
                };
                let mut next = m.clone();
                macro_rules! carry {
                    ($($f:ident),*) => {$( if drafted.$f != before.$f { next.$f = drafted.$f.clone(); } )*};
                }
                carry!(on, mode, width, height, scale, transform, x, y, mirror_of);
                if !names.contains(&next.mirror_of) {
                    next.mirror_of.clear();
                }
                next
            })
            .collect();
        if carried == self.monitors || carried.iter().all(|m| !m.on) {
            return self.reset_draft();
        }
        self.draft = sorted(carried);
        self.base = self.monitors.clone();
        self.ensure_selected();
    }

    /// Drafts `summary`: `change` gets each display to change.
    fn draft(&mut self, summary: String, change: impl Fn(&mut Monitor)) {
        let mut draft = std::mem::take(&mut self.draft);
        draft.iter_mut().for_each(change);
        self.draft = sorted(draft);
        self.summary = summary;
        self.ensure_selected();
    }

    /// Drafts a new size for the selected display, moving the displays right of it or
    /// below it along, so the layout keeps its shape.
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

    /// Drafts a layout around the selected display: "single" turns the others off, "mirror"
    /// has them mirror it, "extend" lines them up to its right.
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
    static STATE: RefCell<State> = const { RefCell::new(State {
        monitors: Vec::new(),
        loaded: false,
        draft: Vec::new(),
        base: Vec::new(),
        summary: String::new(),
        selected: String::new(),
        phase: Phase::Idle,
        rollback: Vec::new(),
        revert_reason: String::new(),
        grace_until: None,
        change_error: String::new(),
        read_error: String::new(),
        announce: false,
        reading: false,
        read_due: false,
    }) };
    static COUNTDOWN: slint::Timer = slint::Timer::default();
    static SOON: slint::Timer = slint::Timer::default();
    /// Whether the lid was told to wait, when last published.
    static HELD: Cell<bool> = const { Cell::new(false) };
    static TABS: Rc<VecModel<TabItem>> = Rc::new(VecModel::default());
    static TILES: Rc<VecModel<DisplayTile>> = Rc::new(VecModel::default());
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// Whether the lid waits: a change applies, or a draft waits to be applied or kept.
pub fn holds_lid() -> bool {
    with(|s| s.busy() || s.pending())
}

fn notice(s: &State) -> String {
    let error = if s.change_error.is_empty() { &s.read_error } else { &s.change_error };
    match s.phase {
        _ if !error.is_empty() => error.clone(),
        // The notice says so.
        Phase::Reverting | Phase::Interrupted | Phase::Confirming(_) => String::new(),
        Phase::Applying | Phase::Layout => "Applying display changes.".into(),
        Phase::Idle if s.reading && !s.loaded => "Reading display state.".into(),
        Phase::Idle if s.pending() => s.summary.clone(),
        Phase::Idle if s.loaded && s.monitors.is_empty() => "No displays reported by Hyprland.".into(),
        Phase::Idle => String::new(),
    }
}

/// Where each display on shows on the panel's map, in logical pixels from the map's corner:
/// side by side when mirrored, else as placed; and the map's size.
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
    let side = if dx.abs() >= dy.abs() {
        if dx < 0 { "Left of" } else { "Right of" }
    } else if dy < 0 {
        "Above"
    } else {
        "Below"
    };
    format!("{side} {}", anchor.name)
}

fn publish() {
    let (tabs, tiles) = with(|s| {
        let tabs = s.draft.iter().map(|m| TabItem {
            text: if m.on { m.name.clone() } else { format!("{} · Off", m.name) }.into(),
            icon: if m.on { "display".into() } else { SharedString::new() },
        });
        (tabs.collect(), tiles(s))
    });
    TABS.with(|m| crate::components::sync_rows(m, tabs));
    TILES.with(|m| crate::components::sync_rows(m, tiles.0));
    windows::publish("display.monitors", move |w| {
        with(|s| {
            let shown = hyprland::running();
            let sel = s.selected().cloned();
            let on = sel.as_ref().is_some_and(|m| m.on);
            let active = s.active().count();
            let strings = |v: Vec<String>| ModelRc::new(VecModel::from(v.into_iter().map(SharedString::from).collect::<Vec<_>>()));
            let index = |i: Option<usize>| i.map_or(-1, |i| i as i32);
            let modes = sel.as_ref().filter(|_| on).map(|m| m.modes.clone()).unwrap_or_default();
            let scale_list = sel.as_ref().map(scales).unwrap_or_default();
            let rotation_list = sel.as_ref().map(rotations).unwrap_or_default();
            let layout = layout_of(if s.pending() { &s.draft } else { &s.monitors });
            let status = match notice(s) {
                n if n.is_empty() && s.draft.len() > 1 => format!("{active} active / {} detected", s.draft.len()),
                n => n,
            };
            let g = w.global::<crate::Display>();
            g.set_monitors_shown(shown);
            g.set_multiple(s.draft.len() > 1);
            g.set_selected_index(index(s.draft.iter().position(|m| m.name == s.selected)));
            g.set_map_width(tiles.1.0);
            g.set_map_height(tiles.1.1);
            g.set_layout(index(LAYOUTS.iter().position(|l| *l == layout)).max(0));
            g.set_layout_label(match layout_of(&s.draft) {
                "mirror" => "Mirror".into(),
                "extend" => "Extend".into(),
                _ => "Single".into(),
            });
            g.set_status(status.as_str().into());
            g.set_status_tone(if !s.change_error.is_empty() || !s.read_error.is_empty() { 2 } else { s.pending() as i32 });
            g.set_pending(s.pending());
            g.set_busy(s.busy());
            g.set_seconds_left(if let Phase::Confirming(n) = s.phase { n } else { -1 });
            g.set_restoring(matches!(s.phase, Phase::Reverting | Phase::Interrupted));
            g.set_can_retry(s.phase == Phase::Idle && !s.rollback.is_empty());
            g.set_selected_name(sel.as_ref().map(|m| m.name.as_str()).unwrap_or_default().into());
            g.set_selected_caption(sel.as_ref().map_or(String::new(), |m| if m.internal() { "Built-in".into() } else { m.model.clone() }).into());
            g.set_selected_on(on);
            g.set_can_toggle(sel.is_some() && !s.busy() && (!on || active > 1));
            g.set_can_position(on && s.anchor().is_some() && layout_of(&s.draft) == "extend");
            g.set_position_label(position_label(s).into());
            g.set_arrange_index(-1);
            g.set_mode_index(index(sel.as_ref().and_then(|m| modes.iter().position(|k| *k == m.mode))));
            g.set_modes(strings(modes.iter().map(|k| mode_label(k)).collect()));
            g.set_mode_text(match &sel {
                Some(m) if !m.on => "Off".into(),
                Some(m) => mode_label(&m.mode).into(),
                None => SharedString::new(),
            });
            g.set_scale_index(index(sel.as_ref().and_then(|m| scale_list.iter().position(|v| (v - m.scale).abs() < 0.001))));
            g.set_scales(strings(scale_list.iter().map(|v| format!("{}%", (v * 100.0).round())).collect()));
            g.set_rotation_index(index(sel.as_ref().and_then(|m| rotation_list.iter().position(|t| *t == m.transform))));
            g.set_rotations(strings(rotation_list.iter().map(|&t| ROTATIONS[t as usize].to_string()).collect()));
            // The backlight shows beside the display it lights: the built-in one, or the only one on.
            g.set_brightness_here(super::backlight::available() && (!shown || on && (sel.as_ref().is_some_and(Monitor::internal) || active <= 1)));
        })
    });
    // What waited for the panel follows once it's done.
    let holds = holds_lid();
    if HELD.replace(holds) && !holds {
        crate::power::lid::follow();
    }
}

/// Reads the displays again; asked while it reads, it reads once more after.
pub fn refresh() {
    if !hyprland::running() {
        return;
    }
    let start = with(|s| {
        s.read_due = true;
        !std::mem::replace(&mut s.reading, true)
    });
    if !start {
        return;
    }
    publish();
    let _ = slint::spawn_local(async {
        while with(|s| std::mem::take(&mut s.read_due)) {
            let raw = hyprland::json("monitors all").await;
            let interrupted = with(|s| {
                match read(&raw) {
                    Some(monitors) => {
                        s.monitors = monitors;
                        s.loaded = true;
                        s.read_error.clear();
                        // A read during a change of the shell's own, or with another to follow,
                        // may catch the displays halfway; the draft waits for the one after.
                        if !s.pending() {
                            s.reset_draft();
                        } else if s.phase == Phase::Idle && !s.read_due {
                            s.carry_draft();
                        } else {
                            s.ensure_selected();
                        }
                    }
                    None => s.read_error = "Could not read displays.".into(),
                }
                s.phase == Phase::Interrupted
            });
            if interrupted {
                revert();
            }
        }
        with(|s| s.reading = false);
        publish();
    });
}

/// Reads again a moment after the displays changed, unless a change of the shell's own runs.
fn refresh_soon() {
    if !with(|s| s.busy()) {
        SOON.with(|t| t.start(slint::TimerMode::SingleShot, Duration::from_millis(250), refresh));
    }
}

/// Sets `monitors` up, in `phase` until done.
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
        // The draft stays, to fix and apply again.
        _ if failure.is_some() => undo_failed(failure.unwrap_or_default()),
        _ => {
            with(|s| {
                s.summary.clear();
                s.phase = Phase::Confirming(KEEP);
                s.grace_until = Some(Instant::now() + Duration::from_millis(1500));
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

/// Puts every display back after a change Hyprland refused partway.
fn undo_failed(failure: String) {
    with(|s| s.revert_reason = failure.clone());
    if !revert() {
        with(|s| s.change_error = failure);
    }
}

/// Back to the displays before the change, those of them still connected.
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

fn apply_draft() {
    let draft = with(|s| {
        (s.pending() && !s.busy()).then(|| {
            s.rollback = s.monitors.clone();
            s.draft.clone()
        })
    });
    if let Some(draft) = draft
        && !run(draft, Phase::Applying)
    {
        with(|s| {
            s.rollback.clear();
            s.reset_draft();
        });
        publish();
    }
}

/// Extend and Mirror apply at once around the selected display, dropping any draft: every
/// display stays on and the selected one keeps its place, so there is nothing to keep.
/// Single turns displays off, so it waits for Apply and Keep.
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
    let Some(draft) = draft else { return false };
    if run(draft, Phase::Layout) {
        return true;
    }
    with(|s| {
        s.rollback.clear();
        s.reset_draft();
    });
    publish();
    false
}

/// Whether there is a second display to mirror onto, on or off; and whether they mirror now.
pub fn can_mirror() -> bool {
    with(|s| s.monitors.len() > 1)
}

pub fn mirrored() -> bool {
    with(|s| layout_of(&s.monitors) == "mirror")
}

/// Mirrors every display onto the focused one, or extends them again: the launcher's !mirror.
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

fn set_mode(index: i32) {
    edit(|s| {
        let Some(m) = s.selected().filter(|m| m.on) else { return };
        let Some((key, (w, h, r))) = m.modes.get(index as usize).and_then(|k| Some((k.clone(), parse_mode(k)?))) else { return };
        let summary = format!("Set {} to {}", m.name, mode_label(&key));
        s.resize_selected(summary, |m| {
            (m.mode, m.width, m.height) = (mode_key((w, h, r)), w, h);
            // A scale the new mode doesn't divide evenly gives way to the nearest that does.
            let offered = scales(&Monitor { scale: 1.0, ..m.clone() });
            if !offered.iter().any(|s| (s - m.scale).abs() < 0.001) {
                m.scale = offered.iter().copied().min_by(|a, b| (a - m.scale).abs().total_cmp(&(b - m.scale).abs())).unwrap_or(1.0);
            }
        });
    });
}

fn set_scale(index: i32) {
    edit(|s| {
        let Some(m) = s.selected().filter(|m| m.on) else { return };
        let Some(&scale) = scales(m).get(index as usize) else { return };
        let summary = format!("Set {} to {}%", m.name, (scale * 100.0).round());
        s.resize_selected(summary, |m| m.scale = scale);
    });
}

fn set_rotation(index: i32) {
    edit(|s| {
        let Some(m) = s.selected().filter(|m| m.on) else { return };
        let Some(&transform) = rotations(m).get(index as usize) else { return };
        let summary = format!("Turn {} to {}", m.name, ROTATIONS[transform as usize].to_lowercase());
        s.resize_selected(summary, |m| m.transform = transform);
    });
}

/// Places the selected display left of, right of, above or below its anchor.
fn arrange(index: i32) {
    edit(|s| {
        let (Some(sel), Some(anchor)) = (s.selected().cloned(), s.anchor().cloned()) else { return };
        let edge = EDGES.get(index as usize).copied().unwrap_or("right");
        let at = match edge {
            "left" => (-sel.size().0, 0),
            "above" => (0, -sel.size().1),
            "below" => (0, anchor.size().1),
            _ => (anchor.size().0, 0),
        };
        s.draft(format!("Place {} {edge} of {}", sel.name, anchor.name), |m| {
            if m.name == anchor.name || m.name == sel.name {
                m.on = true;
                m.mirror_of.clear();
                (m.x, m.y) = if m.name == sel.name { at } else { (0, 0) };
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
        let layout = layout_of(&s.monitors);
        format!(
            "phase={:?}, layout={layout}, pending={:?}, selected={}, error={:?}, rollback={}, displays=[{}]",
            s.phase,
            s.summary,
            s.selected,
            notice(s),
            s.rollback.len(),
            list.join("; ")
        )
    })
}

pub fn start() {
    windows::publish("display.monitors.lists", |w| {
        let (tabs, tiles) = (TABS.with(Rc::clone), TILES.with(Rc::clone));
        let g = w.global::<crate::Display>();
        g.set_tabs(ModelRc::from(tabs));
        g.set_tiles(ModelRc::from(tiles));
        g.on_select(select);
        g.on_set_enabled(set_enabled);
        g.on_set_layout(|i| {
            set_layout(LAYOUTS.get(i as usize).copied().unwrap_or("extend"));
        });
        g.on_arrange(arrange);
        g.on_set_mode(set_mode);
        g.on_set_scale(set_scale);
        g.on_set_rotation(set_rotation);
        g.on_apply(apply_draft);
        g.on_reset(|| edit(State::reset_draft));
        g.on_keep(keep);
        g.on_revert(|| {
            revert();
        });
    });
    publish();
    if !hyprland::running() {
        return;
    }
    hyprland::on_monitors_changed(|| {
        let interrupted = with(|s| {
            let confirming = matches!(s.phase, Phase::Confirming(_)) && s.grace_until.is_none_or(|t| Instant::now() >= t);
            if confirming {
                s.phase = Phase::Interrupted;
            }
            confirming
        });
        if interrupted {
            COUNTDOWN.with(slint::Timer::stop);
            refresh();
        } else {
            refresh_soon();
        }
    });
    // Read once at start, so !mirror knows whether it applies.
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
        // Turned a quarter, then scaled.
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
