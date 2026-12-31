//! What a set of displays is: how they stand to each other, what each offers, where one that is moved lands, and the
//! arrangements that are remembered for the displays they were made with.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::compositor::{Monitor, parse_mode};
use crate::core::{files, paths};

const SCALES: [f64; 8] = [1.0, 1.25, 1.5, 1.6, 1.75, 2.0, 2.5, 3.0];
pub const ROTATIONS: [&str; 8] = ["Normal", "90°", "180°", "270°", "Flipped", "Flipped 90°", "Flipped 180°", "Flipped 270°"];

/// How the displays stand to each other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout {
    Extend,
    Mirror,
    Single,
}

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
    pub fn size(&self) -> (i64, i64) {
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

/// The active ones first, each by its output.
pub fn sorted(mut monitors: Vec<Monitor>) -> Vec<Monitor> {
    monitors.sort_by(|a, b| b.on.cmp(&a.on).then_with(|| a.name.cmp(&b.name)));
    monitors
}

/// The displays with one moved, the first pixel of them all at 0, 0.
pub fn moved(monitors: &[Monitor], name: &str, at: (i64, i64)) -> Vec<Monitor> {
    let mut out = monitors.to_vec();
    out.iter_mut().filter(|m| m.name == name).for_each(|m| (m.x, m.y) = at);
    let (left, top, ..) = bounds(out.iter().filter(|m| m.on));
    out.iter_mut().for_each(|m| (m.x, m.y) = (m.x - left, m.y - top));
    out
}

pub fn bounds<'a>(monitors: impl Iterator<Item = &'a Monitor> + Clone) -> (i64, i64, i64, i64) {
    let left = monitors.clone().map(|m| m.x).min().unwrap_or(0);
    let top = monitors.clone().map(|m| m.y).min().unwrap_or(0);
    let right = monitors.clone().map(|m| m.x + m.size().0).max().unwrap_or(1);
    let bottom = monitors.map(|m| m.y + m.size().1).max().unwrap_or(1);
    (left, top, (right - left).max(1), (bottom - top).max(1))
}

pub fn layout_of(monitors: &[Monitor]) -> Layout {
    let on: Vec<&Monitor> = monitors.iter().filter(|m| m.on).collect();
    if on.len() <= 1 {
        return Layout::Single;
    }
    let shared = on.iter().enumerate().any(|(i, a)| on[..i].iter().any(|b| (a.x, a.y) == (b.x, b.y)));
    if shared || on.iter().any(|m| !m.mirror_of.is_empty()) { Layout::Mirror } else { Layout::Extend }
}

pub fn scales(m: &Monitor) -> Vec<f64> {
    let even = |s: f64| [m.width, m.height].iter().all(|&px| (px as f64 / s - (px as f64 / s).round()).abs() < 0.01);
    let mut out: Vec<f64> = SCALES.into_iter().filter(|&s| even(s)).collect();
    if !out.iter().any(|s| (s - m.scale).abs() < 0.001) {
        out.push(m.scale);
        out.sort_by(f64::total_cmp);
    }
    out
}

/// The sizes a display offers, the largest first.
pub fn resolutions(m: &Monitor) -> Vec<(i64, i64)> {
    let mut out: Vec<(i64, i64)> = m.modes.iter().filter_map(|k| parse_mode(k)).map(|(w, h, _)| (w, h)).collect();
    out.dedup();
    out
}

/// The refresh rates at its size, the fastest first; of those that read the same (59.94 and 60), the first.
pub fn rates(m: &Monitor, size: (i64, i64)) -> Vec<f64> {
    let mut out: Vec<f64> = m.modes.iter().filter_map(|k| parse_mode(k)).filter(|&(w, h, _)| (w, h) == size).map(|(.., r)| r).collect();
    out.dedup_by_key(|r| r.round() as i64);
    out
}

/// What people call it: its model, with the port when two are alike.
pub fn title(m: &Monitor, all: &[Monitor]) -> String {
    let alike = all.iter().filter(|o| o.model == m.model).count() > 1;
    match (m.internal(), m.model.as_str()) {
        (true, _) => "Built-in display".into(),
        (_, "") => m.name.clone(),
        (_, model) if alike => format!("{model} ({})", m.name),
        (_, model) => model.into(),
    }
}

/// Where a display dropped at (x, y) lands: against the nearest side of another, lined up with it when close to that.
pub fn land(m: &Monitor, others: &[&Monitor], (x, y): (i64, i64)) -> (i64, i64) {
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

pub fn rotations(m: &Monitor) -> Vec<i64> {
    (0..4).chain((m.transform >= 4).then_some(m.transform)).collect()
}

/// An arrangement someone chose, and what the compositor's config had the same displays at.
#[derive(Clone)]
pub struct Kept {
    pub was: Vec<Monitor>,
    pub now: Vec<Monitor>,
}

/// Whether these are the same displays, on the same outputs.
pub fn same(a: &[Monitor], b: &[Monitor]) -> bool {
    a.len() == b.len() && a.iter().all(|a| b.iter().any(|b| (&a.name, &a.model) == (&b.name, &b.model)))
}

/// Whether the displays stand the same.
pub fn alike(a: &[Monitor], b: &[Monitor]) -> bool {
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

/// The arrangements that are remembered.
pub fn kept() -> Vec<Kept> {
    let all: Vec<[Vec<Value>; 2]> = files::read_json(&kept_path()).unwrap_or_default();
    let monitors = |list: &[Value]| list.iter().filter_map(Monitor::from_json).collect();
    all.iter().map(|[was, now]| Kept { was: monitors(was), now: monitors(now) }).collect()
}

/// Remembers what someone chose, for these displays to come back so.
pub fn keep_arrangement(was: Vec<Monitor>, now: Vec<Monitor>) {
    crate::power::lid::arranged(&was, &now);
    let mut kept = kept();
    remember(&mut kept, was, now);
    let json = |list: &[Monitor]| Value::from_iter(list.iter().map(Monitor::to_json));
    files::save_json(&kept_path(), &Value::from_iter(kept.iter().map(|k| Value::from_iter([json(&k.was), json(&k.now)]))));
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
        }
    }

    #[test]
    fn sizes_layouts_and_the_lid_json() {
        let laptop = monitor("eDP-1", "1920x1200@60.00", 1.25, 1, 0);
        let external = Monitor { mirror_of: "eDP-1".into(), ..monitor("DP-2", "2560x1440@144.00", 1.0, 0, 960) };
        let off = Monitor { on: false, ..monitor("HDMI-A-1", "1920x1080@60.00", 1.0, 0, 0) };
        let m = sorted(vec![off, external.clone(), laptop.clone()]);
        assert_eq!(
            m.iter().map(|m| (m.name.as_str(), m.on, m.internal())).collect::<Vec<_>>(),
            [("DP-2", true, false), ("eDP-1", true, true), ("HDMI-A-1", false, false)]
        );
        assert_eq!(laptop.size(), (960, 1536));
        assert_eq!(scales(&laptop), [1.0, 1.25, 1.5, 1.6, 2.0, 2.5, 3.0]);
        assert_eq!(layout_of(&m), Layout::Mirror);
        assert_eq!(layout_of(&[laptop.clone(), Monitor { mirror_of: String::new(), ..external }]), Layout::Extend);

        let json = laptop.to_json();
        assert_eq!(Monitor::from_json(&json), Some(laptop));
        assert_eq!(Monitor::from_json(&Value::Null), None);
    }

    #[test]
    fn modes_read_as_sizes_and_rates() {
        let modes = ["1920x1080@300.00", "1920x1080@60.00", "1920x1080@59.94", "1280x720@60.00"].map(String::from).to_vec();
        let m = Monitor { modes, model: "25G64".into(), ..monitor("DP-2", "1920x1080@300.00", 1.0, 0, 0) };
        assert_eq!(resolutions(&m), [(1920, 1080), (1280, 720)]);
        assert_eq!(rates(&m, (1920, 1080)), [300.0, 60.0]);
        assert_eq!(title(&m, std::slice::from_ref(&m)), "25G64");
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
