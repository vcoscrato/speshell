//! Countdown timers share a single adaptive ticker that stops when no timer is running.
//! Deadlines use wall-clock time so timers stay accurate across suspend/hibernate.
//! Each timer has a bar chip. Expiry alerts show through Do Not Disturb.

use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, SystemTime},
};

use chrono::{DateTime, Local, TimeZone};
use serde::{Deserialize, Serialize};
use slint::{ModelRc, VecModel};

use crate::bar::panels;
use crate::components::sync_rows;
use crate::core::{files, ipc, windows};
use crate::launcher::Ask;
use crate::{PanelName, TimerChipData, TimersState};

const LONGEST_SECS: u64 = 24 * 3600;

pub(crate) fn format_clock(s: u64) -> String {
    let (h, m, r) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{r:02}") } else { format!("{m}:{r:02}") }
}

pub(crate) fn format_duration(s: u64) -> String {
    let (h, m, r) = (s / 3600, (s % 3600) / 60, s % 60);
    let mut parts: Vec<String> = [(h, "h"), (m, "min")].into_iter().filter(|(n, _)| *n > 0).map(|(n, u)| format!("{n} {u}")).collect();
    if r > 0 || parts.is_empty() {
        parts.push(format!("{r} s"));
    }
    parts.join(" ")
}

fn unit_rank(u: &str) -> Option<usize> {
    match u {
        "h" | "hr" | "hrs" | "hour" | "hours" => Some(0),
        "m" | "min" | "mins" | "minute" | "minutes" => Some(1),
        "s" | "sec" | "secs" | "second" | "seconds" => Some(2),
        _ => None,
    }
}

/// Parses a length up to 24 h (`"1h30m"`, `"1h 30"`, `"90s"`, `"25"` -> 25 min), or `0`.
fn parse_duration(text: &str) -> u64 {
    let owned = text.trim().to_ascii_lowercase();
    let mut rest = owned.as_str();
    if rest.is_empty() {
        return 0;
    }
    const UNIT_SECS: [f64; 3] = [3600.0, 60.0, 1.0];
    let (mut next_rank, mut total) = (0usize, 0.0f64);
    while !rest.is_empty() {
        let b = rest.as_bytes();
        let mut i = b.iter().take_while(|c| c.is_ascii_digit()).count();
        if i == 0 {
            return 0;
        }
        if matches!(b.get(i), Some(b'.' | b',')) && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
            i += 1 + b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
        }
        let Ok(num) = rest[..i].replace(',', ".").parse::<f64>() else { return 0 };
        rest = rest[i..].trim_start();
        let u_len = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
        let rank = if u_len > 0 {
            let Some(r) = unit_rank(&rest[..u_len]) else { return 0 };
            rest = rest[u_len..].trim_start();
            r
        } else {
            next_rank.max(1)
        };
        if rank < next_rank || rank >= UNIT_SECS.len() {
            return 0;
        }
        total += num * UNIT_SECS[rank];
        next_rank = rank + 1;
    }
    let rounded = total.round();
    if rounded >= 1.0 && rounded <= LONGEST_SECS as f64 { rounded as u64 } else { 0 }
}

fn next_local_hm(now: DateTime<Local>, hours: u32, minutes: u32) -> Option<DateTime<Local>> {
    let resolve = |d: chrono::NaiveDate| -> Option<DateTime<Local>> {
        let naive = d.and_hms_opt(hours, minutes, 0)?;
        match Local.from_local_datetime(&naive) {
            chrono::LocalResult::Single(dt) => Some(dt),
            chrono::LocalResult::Ambiguous(early, late) => Some(if early > now { early } else { late }),
            // Spring-forward DST gap: shift forward by an hour to the first valid local instant.
            chrono::LocalResult::None => Local.from_local_datetime(&(naive + chrono::Duration::hours(1))).earliest(),
        }
    };
    let day = now.date_naive();
    let target = resolve(day)?;
    if target > now { Some(target) } else { resolve(day.succ_opt()?) }
}

fn parse_at_clause(words: &[&str], now: DateTime<Local>) -> Option<(u64, String)> {
    for i in 0..words.len().saturating_sub(1) {
        if !words[i].eq_ignore_ascii_case("at") && !words[i].eq_ignore_ascii_case("until") {
            continue;
        }
        let spec = words[i + 1];
        let (hs, ms) = spec.find([':', 'h', 'H', '.']).map_or((spec, None), |p| (&spec[..p], Some(&spec[p + 1..])));
        if !(1..=2).contains(&hs.len()) || !hs.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let hours: u32 = hs.parse().ok()?;
        let minutes: u32 = match ms {
            Some(m) if m.len() == 2 && m.bytes().all(|b| b.is_ascii_digit()) => m.parse().ok()?,
            Some(_) => continue,
            None => 0,
        };
        if hours >= 24 || minutes >= 60 {
            continue;
        }
        let target = next_local_hm(now, hours, minutes)?;
        let name = words.iter().enumerate().filter(|&(idx, _)| idx != i && idx != i + 1).map(|(_, w)| *w).collect::<Vec<_>>().join(" ");
        return Some((((target - now).num_seconds().max(1) as u64).min(LONGEST_SECS), name));
    }
    None
}

/// Parses `"10 pasta"`, `"tea 4m"`, `"bread at 21:30"`, or `"at 7"` -> `(seconds, name)`.
fn parse_timer(text: &str, now: DateTime<Local>) -> (u64, String) {
    let words: Vec<_> = text.split_whitespace().collect();
    if let Some(at) = parse_at_clause(&words, now) {
        return at;
    }
    const MAX_WORDS: usize = 6;
    let mut bare = None;
    for count in (1..=words.len().min(MAX_WORDS)).rev() {
        let (lead, after) = words.split_at(count);
        let (before, trail) = words.split_at(words.len() - count);
        for (duration, name) in [(lead, after), (trail, before)] {
            let text = duration.join(" ");
            let seconds = parse_duration(&text);
            if seconds > 0 {
                // A name can start with a number, as in "2 eggs 10m".
                if text.bytes().any(|b| b.is_ascii_alphabetic()) {
                    return (seconds, name.join(" "));
                }
                bare.get_or_insert((seconds, name));
            }
        }
    }
    let (seconds, name) = bare.unwrap_or((0, &words));
    (seconds, name.join(" "))
}

/// The seconds and the name of the timer a search asks for: one that begins with a length and its unit, or says "timer".
fn asked(query: &str) -> Option<(u64, String)> {
    let mut words: Vec<&str> = query.split_whitespace().collect();
    let all = words.len();
    words.retain(|w| !w.eq_ignore_ascii_case("timer"));
    let has_unit = |at: usize| words.get(at).is_some_and(|w| parse_duration(w) > 0 && w.contains(|c: char| c.is_ascii_alphabetic()));
    let has_length = || has_unit(0) || words.len() > 1 && parse_duration(&words[..2].join(" ")) > 0 && !words[1].starts_with(|c: char| c.is_ascii_digit());
    if words.len() == all && !has_length() {
        return None;
    }
    Some(parse_timer(&words.join(" "), Local::now())).filter(|(seconds, _)| *seconds > 0)
}

/// The timer a search of the launcher asks for, to start at once.
pub fn ask(query: &str) -> Option<Ask> {
    let (seconds, name) = asked(query)?;
    let length = format_duration(seconds);
    let title = if name.is_empty() { format!("{length} timer") } else { format!("{length} timer for {name}") };
    let ends = (Local::now() + Duration::from_secs(seconds)).format("Ends at %H:%M").to_string();
    let start = move || {
        begin(None, &name, seconds);
        Ok(())
    };
    Some(Ask::new("timer", title, "Start", start).about(ends))
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum Phase {
    Unset,
    /// Until it ends.
    Running(SystemTime),
    /// With these seconds left.
    Paused(u64),
}

#[derive(Serialize, Deserialize)]
struct Countdown {
    key: i32,
    name: String,
    total: u64,
    phase: Phase,
}

impl Countdown {
    fn is_set(&self) -> bool {
        !matches!(self.phase, Phase::Unset)
    }
    fn paused(&self) -> bool {
        matches!(self.phase, Phase::Paused(_))
    }
    fn running(&self) -> bool {
        matches!(self.phase, Phase::Running(_))
    }

    /// The seconds left, a started one counted whole.
    fn left(&self, now: SystemTime) -> u64 {
        match self.phase {
            Phase::Unset => 0,
            Phase::Running(ends_at) => ends_at.duration_since(now).map_or(0, |left| left.as_secs() + u64::from(left.subsec_nanos() > 0)),
            Phase::Paused(left) => left,
        }
    }

    fn ends_hm(&self) -> String {
        match self.phase {
            Phase::Running(ends_at) => (Local::now() + ends_at.duration_since(SystemTime::now()).unwrap_or_default()).format("%H:%M").to_string(),
            _ => String::new(),
        }
    }

    fn to_chip(&self, now: SystemTime) -> TimerChipData {
        let text = if self.is_set() {
            format_clock(self.left(now))
        } else if self.name.is_empty() {
            "New timer".into()
        } else {
            self.name.clone()
        };
        TimerChipData {
            key: self.key,
            name: self.name.as_str().into(),
            text: text.into(),
            is_set: self.is_set(),
            paused: self.paused(),
            ends: self.ends_hm().into(),
        }
    }
}

#[derive(Default)]
struct Store {
    timers: Vec<Countdown>,
    last_key: i32,
    open_key: i32,
    open_epoch: i32,
    ticker: slint::Timer,
}

impl Store {
    fn timer_mut(&mut self, key: i32) -> Option<&mut Countdown> {
        self.timers.iter_mut().find(|t| t.key == key)
    }

    fn push(&mut self, name: &str, total: u64, phase: Phase) -> i32 {
        self.last_key += 1;
        let key = self.last_key;
        self.timers.push(Countdown { key, name: name.trim().into(), total, phase });
        key
    }
}

thread_local! {
    static STORE: RefCell<Store> = RefCell::default();
    static CHIPS: Rc<VecModel<TimerChipData>> = Rc::new(VecModel::default());
}

fn with<T>(f: impl FnOnce(&mut Store) -> T) -> T {
    STORE.with(|s| f(&mut s.borrow_mut()))
}

/// The set timers, on file for a relaunch.
fn path() -> PathBuf {
    ipc::beside_socket("timers.json")
}

fn save() {
    let bytes = with(|st| serde_json::to_vec(&st.timers.iter().filter(|t| t.is_set()).collect::<Vec<_>>()));
    if let Ok(bytes) = bytes {
        let _ = files::write_atomic(&path(), bytes);
    }
}

fn restore() {
    let timers: Vec<Countdown> = std::fs::read(path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    with(|st| {
        st.last_key = timers.iter().map(|t| t.key).max().unwrap_or_default();
        st.timers = timers;
    });
    schedule_tick();
}

fn view(st: &Store, now: SystemTime) -> (TimersState, Vec<TimerChipData>) {
    let chips: Vec<_> = st.timers.iter().map(|t| t.to_chip(now)).collect();
    let next = st.timers.iter().enumerate().min_by_key(|(_, t)| (!t.running(), t.left(now)));
    let open = st.timers.iter().position(|t| t.key == st.open_key);
    let state = TimersState {
        next_chip: next.map(|(i, _)| chips[i].clone()).unwrap_or_default(),
        open: open.map(|i| chips[i].clone()).unwrap_or_default(),
        open_index: open.unwrap_or_default() as i32,
        open_epoch: st.open_epoch,
        open_progress: open.map(|i| &st.timers[i]).filter(|t| t.total > 0).map_or(0.0, |t| (t.left(now) as f32 / t.total as f32).clamp(0.0, 1.0)),
    };
    (state, chips)
}

fn publish() {
    let (state, chips) = with(|st| view(st, SystemTime::now()));
    CHIPS.with(|m| sync_rows(m, chips));
    windows::publish("timers.state", move |w| w.global::<crate::Timers>().set_state(state.clone()));
}

fn schedule_tick() {
    let now = SystemTime::now();
    with(|st| {
        let next = st
            .timers
            .iter()
            .filter_map(|t| match t.phase {
                Phase::Running(ends_at) => {
                    let ms = ends_at.duration_since(now).map_or(0, |d| d.as_millis() as u64);
                    Some(if ms == 0 { 0 } else { (ms - 1) % 1000 + 1 })
                }
                _ => None,
            })
            .min();
        match next {
            Some(ms) => st.ticker.start(slint::TimerMode::SingleShot, Duration::from_millis(ms + 20), tick),
            None => st.ticker.stop(),
        }
    });
}

fn tick() {
    let now = SystemTime::now();
    let expired = remove(|t| t.running() && t.left(now) == 0);
    if !expired.is_empty() {
        crate::audio::cues::timer();
    }
    for t in expired {
        let title = if t.name.is_empty() { "Time's up" } else { t.name.as_str() };
        crate::notifications::notice(&format!("timer-{}", t.key), title, &format!("Your {} timer has ended.", format_duration(t.total)), true, false);
    }
}

/// Takes the timers `which` picks off the bar, and closes the panel if it showed one of them.
fn remove(which: impl Fn(&Countdown) -> bool) -> Vec<Countdown> {
    let (gone, was_open) = with(|st| {
        let gone: Vec<Countdown> = st.timers.extract_if(.., |t| which(t)).collect();
        let was_open = gone.iter().any(|t| t.key == st.open_key);
        if was_open {
            st.open_key = 0;
        }
        (gone, was_open)
    });
    publish();
    if !gone.is_empty() {
        save();
        // It may name one of them.
        crate::bar::tooltip::hide();
    }
    if was_open && panels::showing() == PanelName::Timer {
        panels::back();
    }
    schedule_tick();
    gone
}

pub const PANEL: panels::Panel = panels::Panel {
    name: PanelName::Timer,
    id: "timer",
    title: "Active timers",
    icon: "timer",
    description: "Manage running timers",
    words: "active countdown",
    available: || with(|st| !st.timers.is_empty()),
    shown,
};

fn shown(shown: bool) {
    let changed = with(|st| {
        if !shown {
            st.timers.retain(Countdown::is_set);
            st.open_key = 0;
            return true;
        }
        if !st.timers.iter().any(|t| t.key == st.open_key)
            && let Some(last) = st.timers.last()
        {
            (st.open_key, st.open_epoch) = (last.key, st.open_epoch.wrapping_add(1));
            return true;
        }
        false
    });
    if changed {
        publish();
    }
}

/// Creates (or reuses) an unset timer and opens its panel at the corresponding chip.
pub fn create_and_open(screen: &str) {
    if crate::lock::engaged() {
        return;
    }
    let key = with(|st| {
        let existing = st.timers.iter().find(|t| !t.is_set()).map(|t| t.key);
        existing.unwrap_or_else(|| st.push("", 0, Phase::Unset))
    });
    open_panel(key, screen, None);
}

fn mutate(f: impl FnOnce(&mut Store) -> bool) -> bool {
    let ok = with(f);
    if ok {
        save();
        publish();
        schedule_tick();
    }
    ok
}

fn begin(key: Option<i32>, name: &str, seconds: u64) -> bool {
    if seconds == 0 || seconds > LONGEST_SECS {
        return false;
    }
    let phase = Phase::Running(SystemTime::now() + Duration::from_secs(seconds));
    mutate(|st| match key {
        Some(k) => st.timer_mut(k).is_some_and(|t| {
            (t.name, t.total, t.phase) = (name.trim().into(), seconds, phase);
            true
        }),
        None => {
            st.push(name, seconds, phase);
            true
        }
    })
}

fn add_timer(key: i32, delta: i64) -> bool {
    if delta == 0 {
        return false;
    }
    let now = SystemTime::now();
    mutate(|st| {
        let Some(t) = st.timer_mut(key).filter(|t| t.is_set()) else { return false };
        let left = t.left(now) as i64 + delta;
        if left <= 0 {
            return false;
        }
        let left = (left as u64).min(LONGEST_SECS);
        t.total = t.total.saturating_add_signed(delta).clamp(left, LONGEST_SECS);
        t.phase = match t.phase {
            Phase::Running(ends_at) if delta > 0 => Phase::Running((ends_at + Duration::from_secs(delta as u64)).min(now + Duration::from_secs(LONGEST_SECS))),
            Phase::Running(ends_at) => Phase::Running(ends_at - Duration::from_secs(delta.unsigned_abs())),
            _ => Phase::Paused(left),
        };
        true
    })
}

fn set_paused(key: i32, want_pause: Option<bool>) -> bool {
    let now = SystemTime::now();
    mutate(|st| {
        let Some(t) = st.timer_mut(key).filter(|t| t.is_set()) else { return false };
        let pause_now = want_pause.unwrap_or(!t.paused());
        if pause_now == t.paused() {
            return false;
        }
        let left = t.left(now);
        t.phase = if pause_now { Phase::Paused(left) } else { Phase::Running(now + Duration::from_secs(left)) };
        true
    })
}

fn stop(key: i32) -> bool {
    !remove(|t| t.key == key).is_empty()
}

/// Finds the soonest set timer matching `name` and optional running filter (`Some(true)` = running, `Some(false)` = paused).
fn find(name: &str, running_filter: Option<bool>) -> Option<i32> {
    let wanted = name.trim().to_lowercase();
    let now = SystemTime::now();
    with(|st| {
        st.timers
            .iter()
            .filter(|t| t.is_set() && running_filter.is_none_or(|want| t.running() == want) && (wanted.is_empty() || t.name.to_lowercase() == wanted))
            .min_by_key(|t| t.left(now))
            .map(|t| t.key)
    })
}

fn open_panel(key: i32, screen: &str, x: Option<f32>) {
    if panels::showing_on(PanelName::Timer, screen) && with(|st| st.open_key == key) {
        return panels::back();
    }
    let exists = with(|st| {
        st.timers.retain(|t| t.key == key || t.is_set());
        if !st.timers.iter().any(|t| t.key == key) {
            return false;
        }
        (st.open_key, st.open_epoch) = (key, st.open_epoch.wrapping_add(1));
        true
    });
    if exists {
        publish();
        panels::open_at(PanelName::Timer, screen, x);
    }
}

fn handle_ipc(args: &str) -> Option<String> {
    let (cmd, rest) = args.trim().split_once(char::is_whitespace).map_or((args.trim(), ""), |(c, r)| (c, r.trim()));
    Some(match cmd {
        "" | "get" => {
            let now = SystemTime::now();
            with(|st| {
                let lines: Vec<String> = st
                    .timers
                    .iter()
                    .filter(|t| t.is_set())
                    .map(|t| {
                        let clock = format_clock(t.left(now));
                        let state = if t.paused() { "paused" } else { "running" };
                        if t.name.is_empty() { format!("{state} {clock}") } else { format!("{state} {clock} {}", t.name) }
                    })
                    .collect();
                if lines.is_empty() { "idle".into() } else { lines.join("\n") }
            })
        }
        "new" if crate::lock::engaged() => crate::lock::REFUSAL.into(),
        "new" => {
            create_and_open("");
            "ok".into()
        }
        "start" if !rest.is_empty() => {
            let (secs, name) = parse_timer(rest, Local::now());
            if begin(None, &name, secs) { "ok".into() } else { format!("error: not a length: {rest} (minutes, or like 1h30 or 90s)") }
        }
        "add" if !rest.is_empty() => {
            let (secs, name) = parse_timer(rest, Local::now());
            if secs > 0 && find(&name, None).is_some_and(|k| add_timer(k, secs as i64)) {
                "ok".into()
            } else {
                format!("error: no timer to add to, or not a length: {rest}")
            }
        }
        "pause" | "resume" | "toggle" | "stop" => {
            let ok = match cmd {
                "pause" => find(rest, Some(true)).is_some_and(|k| set_paused(k, Some(true))),
                "resume" => find(rest, Some(false)).is_some_and(|k| set_paused(k, Some(false))),
                "toggle" => find(rest, None).is_some_and(|k| set_paused(k, None)),
                _ => find(rest, None).is_some_and(stop),
            };
            if ok {
                "ok".into()
            } else if rest.is_empty() {
                format!("error: no timer to {cmd}")
            } else {
                format!("error: no timer to {cmd}: {rest}")
            }
        }
        _ => return None,
    })
}

pub const COMMAND: ipc::Command =
    ipc::Command::new("timer", "[get | new | start LENGTH [NAME] | add LENGTH [NAME] | pause|resume|toggle|stop [NAME]]", handle_ipc).public("");

pub fn start() {
    let chips = CHIPS.with(Rc::clone);
    windows::publish("timers", move |w| {
        crate::slint_set!(w.global::<crate::Timers>(),
            set_chips => ModelRc::from(chips.clone()),
            on_open_panel => |k, s, x| open_panel(k, &s, Some(x)),
            on_step => |by| {
                with(|st| {
                    if let Some(i) = st.timers.iter().position(|t| t.key == st.open_key) {
                        let next = (i as i32 + by).rem_euclid(st.timers.len() as i32);
                        st.open_key = st.timers[next as usize].key;
                        st.open_epoch = st.open_epoch.wrapping_add(1);
                    }
                });
                publish();
            },
            on_add => |k, d| { add_timer(k, d as i64); },
            on_toggle => |k| { set_paused(k, None); },
            on_stop => |k| { stop(k); },
            on_rename => |k, n| { mutate(|st| st.timer_mut(k).is_some_and(|t| { t.name = n.trim().into(); true })); },
            on_begin_preset => |k, n, s| { if begin(Some(k), &n, s.max(0) as u64) { panels::back(); } },
            on_has_length => |t| parse_timer(&t, Local::now()).0 > 0,
            on_begin_typed => |k, t| {
                let (seconds, name) = parse_timer(&t, Local::now());
                if begin(Some(k), &name, seconds) { panels::back(); }
            },
            on_dismiss => panels::back,
        );
    });
    restore();
    publish();
    crate::power::session::on_resume(tick);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_durations_and_rejects_bad_order() {
        assert_eq!(parse_duration("25"), 1500);
        assert_eq!(parse_duration("1h30"), 5400);
        assert_eq!(parse_duration("1h 30m 15s"), 5415);
        assert_eq!(parse_duration("1h 30 15"), 5415);
        assert_eq!(parse_duration("90s"), 90);
        assert_eq!(parse_duration("1,5h"), 5400);
        assert_eq!(parse_duration("2 mins"), 120);
        assert_eq!(parse_duration("1m 2h"), 0);
        assert_eq!(parse_duration("25h"), 0);
        assert_eq!(parse_duration("0m"), 0);
        assert_eq!(parse_duration("abc"), 0);
    }

    #[test]
    fn parses_timer_text_and_at_clause() {
        let now = Local.with_ymd_and_hms(2026, 12, 9, 20, 0, 0).unwrap();
        assert_eq!(parse_timer("10 pasta", now), (600, "pasta".into()));
        assert_eq!(parse_timer("2 eggs 10m", now), (600, "2 eggs".into()));
        assert_eq!(parse_timer("10m eggs 2", now), (600, "eggs 2".into()));
        assert_eq!(parse_timer("tea 4m", now), (240, "tea".into()));
        assert_eq!(parse_timer("1h30", now), (5400, "".into()));
        assert_eq!(parse_timer("bread at 21:30", now), (5400, "bread".into()));
        assert_eq!(parse_timer("until 19:30", now), (23 * 3600 + 1800, "".into()));
        assert_eq!(parse_timer("meeting until 20h15", now), (900, "meeting".into()));
        assert_eq!(parse_timer("no length here", now), (0, "no length here".into()));
    }

    #[test]
    fn finds_full_duration_at_either_end_of_a_long_name() {
        let now = Local::now();
        let name = "morning walk ".repeat(5_000);
        for input in [format!("1 h 2 min 3 s {name}"), format!("{name} 1 h 2 min 3 s")] {
            let (seconds, label) = parse_timer(&input, now);
            assert_eq!(seconds, 3723);
            assert_eq!(label, name.trim_end());
        }
        assert_eq!(parse_timer("   ", now), (0, String::new()));
    }

    #[test]
    fn a_search_asks_for_a_timer_only_by_a_length_or_its_name() {
        assert_eq!(asked("25 min tea"), Some((1500, "tea".into())));
        assert_eq!(asked("1h30"), Some((5400, String::new())));
        assert_eq!(asked("timer 20"), Some((1200, String::new())));
        assert_eq!(asked("5 minute timer"), Some((300, String::new())));
        for other in ["7zip", "3 days", "2048", "tea", "timer", "timers 5", "10 downing street"] {
            assert_eq!(asked(other), None, "{other}");
        }
    }

    #[test]
    fn formats_clock_and_duration() {
        assert_eq!(format_clock(245), "4:05");
        assert_eq!(format_clock(3723), "1:02:03");
        assert_eq!(format_duration(5400), "1 h 30 min");
        assert_eq!(format_duration(45), "45 s");
        assert_eq!(format_duration(0), "0 s");
    }
}
