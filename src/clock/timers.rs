//! Countdown timers share a single adaptive ticker that stops when no timer is running.
//! Each timer has a bar chip. Expiry alerts show through Do Not Disturb.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use chrono::{DateTime, Local, TimeZone};
use slint::{ModelRc, SharedString, VecModel};

use crate::TimerChipData;
use crate::bar::panels;
use crate::core::{hyprland, ipc, windows};

const LONGEST_SECS: u64 = 24 * 3600;

pub(crate) fn format_clock(s: u64) -> String {
    let (h, m, r) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{r:02}") } else { format!("{m}:{r:02}") }
}

pub(crate) fn format_duration(s: u64) -> String {
    let (h, m, r) = (s / 3600, (s % 3600) / 60, s % 60);
    let mut parts = Vec::new();
    if h > 0 {
        parts.push(format!("{h} h"));
    }
    if m > 0 {
        parts.push(format!("{m} min"));
    }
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
        let make = |d: chrono::NaiveDate| Local.from_local_datetime(&d.and_hms_opt(hours, minutes, 0)?).earliest();
        let mut day = now.date_naive();
        let mut target = make(day)?;
        if target <= now {
            day = day.succ_opt()?;
            target = make(day)?;
        }
        let name = words.iter().enumerate().filter(|&(idx, _)| idx != i && idx != i + 1).map(|(_, w)| *w).collect::<Vec<_>>().join(" ");
        return Some(((target - now).num_seconds().max(1) as u64, name));
    }
    None
}

/// Parses `"10 pasta"`, `"tea 4m"`, `"bread at 21:30"`, or `"at 7"` -> `(seconds, name)`.
fn parse_timer(text: &str, now: DateTime<Local>) -> (u64, String) {
    let words: Vec<_> = text.split_whitespace().collect();
    if let Some(at) = parse_at_clause(&words, now) {
        return at;
    }
    // A duration has at most three ordered units, each with a number and an
    // optional separate unit word. Never reparse the whole name at each split.
    const MAX_WORDS: usize = 6;
    for count in (1..=words.len().min(MAX_WORDS)).rev() {
        let lead = parse_duration(&words[..count].join(" "));
        if lead > 0 {
            return (lead, words[count..].join(" "));
        }
        let trail = parse_duration(&words[words.len() - count..].join(" "));
        if trail > 0 {
            return (trail, words[..words.len() - count].join(" "));
        }
    }
    (0, words.join(" "))
}

#[derive(Clone, Copy)]
enum TimerPhase {
    Unset,
    Running { ends_at: Instant, ends_wall: DateTime<Local> },
    Paused,
}

struct Countdown {
    key: i32,
    name: String,
    total: u64,
    remaining: u64,
    phase: TimerPhase,
}

impl Countdown {
    fn is_set(&self) -> bool {
        !matches!(self.phase, TimerPhase::Unset)
    }
    fn paused(&self) -> bool {
        matches!(self.phase, TimerPhase::Paused)
    }
    fn running(&self) -> bool {
        matches!(self.phase, TimerPhase::Running { .. })
    }

    fn sync_remaining(&mut self, now: Instant) -> u64 {
        if let TimerPhase::Running { ends_at, .. } = self.phase {
            self.remaining = if ends_at <= now {
                0
            } else {
                let left = ends_at - now;
                left.as_secs() + u64::from(left.subsec_nanos() > 0)
            };
        }
        self.remaining
    }

    fn to_chip(&self) -> TimerChipData {
        let text = if self.is_set() {
            format_clock(self.remaining)
        } else if self.name.is_empty() {
            "New timer".into()
        } else {
            self.name.clone()
        };
        let ends = match &self.phase {
            TimerPhase::Running { ends_wall, .. } => ends_wall.format("%H:%M").to_string(),
            _ => String::new(),
        };
        TimerChipData { key: self.key, name: self.name.as_str().into(), text: text.into(), is_set: self.is_set(), paused: self.paused(), ends: ends.into() }
    }
}

#[derive(Default)]
struct Store {
    timers: Vec<Countdown>,
    last_key: i32,
    open_key: i32,
    open_epoch: i32,
    typed_seconds: i32,
    ticker: slint::Timer,
}

thread_local! {
    static STORE: RefCell<Store> = RefCell::default();
    static CHIPS: Rc<VecModel<TimerChipData>> = Rc::new(VecModel::default());
}

fn publish() {
    let (chips, open_key, open_epoch, open_set, open_paused, open_name, open_rem, open_ends, open_prog, typed_secs) = STORE.with(|s| {
        let st = s.borrow();
        let chips: Vec<_> = st.timers.iter().map(Countdown::to_chip).collect();
        let (set, paused, name, rem, ends, prog) = match st.timers.iter().find(|t| t.key == st.open_key) {
            Some(t) if t.is_set() => (
                true,
                t.paused(),
                t.name.clone(),
                format_clock(t.remaining),
                match t.phase {
                    TimerPhase::Paused => "Paused".into(),
                    TimerPhase::Running { ends_wall, .. } => format!("Ends at {}", ends_wall.format("%H:%M")),
                    TimerPhase::Unset => String::new(),
                },
                if t.total > 0 { (t.remaining as f32 / t.total as f32).clamp(0.0, 1.0) } else { 0.0 },
            ),
            Some(t) => (false, false, t.name.clone(), String::new(), String::new(), 0.0),
            None => (false, false, String::new(), String::new(), String::new(), 0.0),
        };
        (chips, st.open_key, st.open_epoch, set, paused, SharedString::from(name), SharedString::from(rem), SharedString::from(ends), prog, st.typed_seconds)
    });
    CHIPS.with(|m| crate::components::sync_rows(m, chips));
    windows::publish("timers.state", move |w| {
        let g = w.global::<crate::Timers>();
        g.set_open_key(open_key);
        g.set_open_epoch(open_epoch);
        g.set_open_set(open_set);
        g.set_open_paused(open_paused);
        g.set_open_name(open_name.clone());
        g.set_open_remaining(open_rem.clone());
        g.set_open_ends_text(open_ends.clone());
        g.set_open_progress(open_prog);
        g.set_typed_seconds(typed_secs);
    });
}

fn schedule_tick() {
    let now = Instant::now();
    STORE.with(|s| {
        let st = s.borrow();
        let next = st
            .timers
            .iter()
            .filter_map(|t| match t.phase {
                TimerPhase::Running { ends_at, .. } => {
                    let ms = ends_at.saturating_duration_since(now).as_millis() as u64;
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
    let now = Instant::now();
    let (finished, close_panel) = STORE.with(|s| {
        let mut st = s.borrow_mut();
        let mut done = Vec::new();
        for t in &mut st.timers {
            if t.running() && t.sync_remaining(now) == 0 {
                done.push((t.key, t.name.clone(), t.total));
            }
        }
        let mut close = false;
        for (key, _, _) in &done {
            st.timers.retain(|t| t.key != *key);
            if st.open_key == *key {
                st.open_key = 0;
                close = true;
            }
        }
        (done, close)
    });
    for (key, name, total) in finished {
        let title = if name.is_empty() { "Time's up" } else { name.as_str() };
        crate::notifications::notice(&format!("timer-{key}"), title, &format!("Your {} timer has ended.", format_duration(total)), true, false);
    }
    publish();
    if close_panel && panels::showing() == "timer" {
        panels::close();
    }
    schedule_tick();
}

/// Whether there is a timer, as the timer panel needs.
pub fn any() -> bool {
    STORE.with(|s| !s.borrow().timers.is_empty())
}

/// Creates (or reuses) an unset timer and opens its panel on the focused screen.
pub fn create_and_open() {
    let key = STORE.with(|s| {
        let mut st = s.borrow_mut();
        if let Some(t) = st.timers.iter().find(|t| !t.is_set()) {
            return t.key;
        }
        st.last_key += 1;
        let key = st.last_key;
        st.timers.push(Countdown { key, name: String::new(), total: 0, remaining: 0, phase: TimerPhase::Unset });
        key
    });
    let screen = hyprland::focused_monitor();
    let x = crate::platform::screen_size(Some(&screen)).0 as f32 / 2.0;
    open_panel(key, &screen, x);
}

fn start_timer(seconds: u64, name: &str) -> bool {
    if seconds == 0 || seconds > LONGEST_SECS {
        return false;
    }
    let (now, wall) = (Instant::now(), Local::now() + chrono::Duration::seconds(seconds as i64));
    STORE.with(|s| {
        let mut st = s.borrow_mut();
        st.last_key += 1;
        let key = st.last_key;
        st.timers.push(Countdown {
            key,
            name: name.trim().into(),
            total: seconds,
            remaining: seconds,
            phase: TimerPhase::Running { ends_at: now + Duration::from_secs(seconds), ends_wall: wall },
        });
    });
    publish();
    schedule_tick();
    true
}

fn mutate(f: impl FnOnce(&mut Store) -> (bool, bool)) -> bool {
    let (ok, close_panel) = STORE.with(|s| f(&mut s.borrow_mut()));
    if ok {
        publish();
        if close_panel && panels::showing() == "timer" {
            panels::close();
        }
        schedule_tick();
    }
    ok
}

fn set_timer(key: i32, seconds: u64) -> bool {
    if seconds == 0 || seconds > LONGEST_SECS {
        return false;
    }
    let (now, wall) = (Instant::now(), Local::now() + chrono::Duration::seconds(seconds as i64));
    mutate(|st| {
        let Some(t) = st.timers.iter_mut().find(|t| t.key == key) else { return (false, false) };
        t.total = seconds;
        t.remaining = seconds;
        t.phase = TimerPhase::Running { ends_at: now + Duration::from_secs(seconds), ends_wall: wall };
        (true, false)
    })
}

fn add_timer(key: i32, delta: i64) -> bool {
    if delta == 0 {
        return false;
    }
    let now = Instant::now();
    mutate(|st| {
        let Some(t) = st.timers.iter_mut().find(|t| t.key == key && t.is_set()) else { return (false, false) };
        t.sync_remaining(now);
        let next_rem = t.remaining as i64 + delta;
        if next_rem <= 0 {
            return (false, false);
        }
        t.remaining = (next_rem as u64).min(LONGEST_SECS);
        t.total = ((t.total as i64 + delta).max(next_rem) as u64).min(LONGEST_SECS);
        if let TimerPhase::Running { ends_at, ends_wall } = &mut t.phase {
            *ends_at =
                if delta > 0 { *ends_at + Duration::from_secs(delta as u64) } else { ends_at.checked_sub(Duration::from_secs((-delta) as u64)).unwrap_or(now) };
            *ends_wall += chrono::Duration::seconds(delta);
        }
        (true, false)
    })
}

fn set_paused(key: i32, want_pause: Option<bool>) -> bool {
    let now = Instant::now();
    mutate(|st| {
        let Some(t) = st.timers.iter_mut().find(|t| t.key == key && t.is_set()) else { return (false, false) };
        let pause_now = want_pause.unwrap_or(!t.paused());
        if pause_now == t.paused() {
            return (false, false);
        }
        if pause_now {
            t.sync_remaining(now);
            t.phase = TimerPhase::Paused;
        } else {
            let wall = Local::now() + chrono::Duration::seconds(t.remaining as i64);
            t.phase = TimerPhase::Running { ends_at: now + Duration::from_secs(t.remaining), ends_wall: wall };
        }
        (true, false)
    })
}

fn rename(key: i32, name: &str) {
    mutate(|st| match st.timers.iter_mut().find(|t| t.key == key) {
        Some(t) => {
            t.name = name.trim().into();
            (true, false)
        }
        None => (false, false),
    });
}

fn stop(key: i32) -> bool {
    mutate(|st| {
        let n = st.timers.len();
        st.timers.retain(|t| t.key != key);
        let removed = st.timers.len() != n;
        let close = removed && st.open_key == key;
        if close {
            st.open_key = 0;
        }
        (removed, close)
    })
}

fn find(name: &str) -> Option<i32> {
    let wanted = name.trim().to_lowercase();
    let now = Instant::now();
    STORE.with(|s| {
        let mut st = s.borrow_mut();
        for t in &mut st.timers {
            t.sync_remaining(now);
        }
        st.timers.iter().filter(|t| t.is_set() && (wanted.is_empty() || t.name.to_lowercase() == wanted)).min_by_key(|t| t.remaining).map(|t| t.key)
    })
}

fn open_panel(key: i32, screen: &str, x: f32) {
    if panels::showing() == "timer" && STORE.with(|s| s.borrow().open_key == key) {
        return panels::close();
    }
    let exists = STORE.with(|s| {
        let mut st = s.borrow_mut();
        st.timers.retain(|t| t.key == key || t.is_set());
        if !st.timers.iter().any(|t| t.key == key) {
            return false;
        }
        st.open_key = key;
        st.open_epoch = st.open_epoch.wrapping_add(1);
        st.typed_seconds = 0;
        true
    });
    if exists {
        publish();
        panels::open_at("timer", screen, x);
    }
}

fn no_timer(action: &str, name: &str) -> String {
    if name.is_empty() { format!("error: no timer to {action}") } else { format!("error: no timer to {action}: {name}") }
}

fn handle_ipc(args: &str) -> String {
    let (cmd, rest) = args.trim().split_once(char::is_whitespace).map_or((args.trim(), ""), |(c, r)| (c, r.trim()));
    match cmd {
        "" | "get" => {
            let now = Instant::now();
            STORE.with(|s| {
                let mut st = s.borrow_mut();
                let lines: Vec<String> = st
                    .timers
                    .iter_mut()
                    .filter(|t| t.is_set())
                    .map(|t| {
                        let clock = format_clock(t.sync_remaining(now));
                        let state = if t.paused() { "paused" } else { "running" };
                        if t.name.is_empty() { format!("{state} {clock}") } else { format!("{state} {clock} {}", t.name) }
                    })
                    .collect();
                if lines.is_empty() { "idle".into() } else { lines.join("\n") }
            })
        }
        "new" => {
            create_and_open();
            "ok".into()
        }
        "start" if !rest.is_empty() => {
            let (secs, name) = parse_timer(rest, Local::now());
            if start_timer(secs, &name) { "ok".into() } else { format!("error: not a length: {rest} (minutes, or like 1h30 or 90s)") }
        }
        "add" if !rest.is_empty() => {
            let (secs, name) = parse_timer(rest, Local::now());
            if secs > 0 && find(&name).is_some_and(|k| add_timer(k, secs as i64)) {
                "ok".into()
            } else {
                format!("error: no timer to add to, or not a length: {rest}")
            }
        }
        "pause" => {
            if find(rest).is_some_and(|k| set_paused(k, Some(true))) {
                "ok".into()
            } else {
                no_timer("pause", rest)
            }
        }
        "resume" => {
            if find(rest).is_some_and(|k| set_paused(k, Some(false))) {
                "ok".into()
            } else {
                no_timer("resume", rest)
            }
        }
        "toggle" => {
            if find(rest).is_some_and(|k| set_paused(k, None)) {
                "ok".into()
            } else {
                no_timer("toggle", rest)
            }
        }
        "stop" => {
            if find(rest).is_some_and(stop) {
                "ok".into()
            } else {
                no_timer("stop", rest)
            }
        }
        _ => "timer [get|new|start LENGTH [NAME]|add LENGTH [NAME]|pause|resume|toggle|stop [NAME]]".into(),
    }
}

pub fn start() {
    let chips = CHIPS.with(Rc::clone);
    windows::publish("timers", move |w| {
        let chips = chips.clone();
        let g = w.global::<crate::Timers>();
        g.set_chips(ModelRc::from(chips));
        g.on_open_panel(|key, screen, x| open_panel(key, &screen, x));
        g.on_add(|key, delta| {
            add_timer(key, delta as i64);
        });
        g.on_toggle(|key| {
            set_paused(key, None);
        });
        g.on_stop(|key| {
            stop(key);
        });
        g.on_rename(|key, name| rename(key, &name));
        g.on_begin_preset(|key, name, secs| {
            rename(key, &name);
            if set_timer(key, secs.max(0) as u64) {
                panels::close();
            }
        });
        g.on_check_length(|text| {
            let (secs, _) = parse_timer(&text, Local::now());
            STORE.with(|s| s.borrow_mut().typed_seconds = secs as i32);
            publish();
        });
        g.on_begin_typed(|key, name_field, len_field| {
            let (secs, parsed) = parse_timer(&len_field, Local::now());
            if secs > 0 {
                rename(key, if name_field.trim().is_empty() { &parsed } else { name_field.trim() });
                if set_timer(key, secs) {
                    panels::close();
                }
            }
        });
        g.on_dismiss(panels::close);
    });
    publish();

    panels::register("timer", |shown| {
        if shown {
            let picked = STORE.with(|s| {
                let mut st = s.borrow_mut();
                if (st.open_key == 0 || !st.timers.iter().any(|t| t.key == st.open_key))
                    && let Some(last) = st.timers.last()
                {
                    st.open_key = last.key;
                    st.open_epoch = st.open_epoch.wrapping_add(1);
                    return true;
                }
                false
            });
            if picked {
                publish();
            }
        } else {
            STORE.with(|s| {
                let mut st = s.borrow_mut();
                st.timers.retain(Countdown::is_set);
                st.open_key = 0;
                st.typed_seconds = 0;
            });
            publish();
        }
    });
    ipc::register("timer", "[get|new|start LENGTH [NAME]|add LENGTH [NAME]|pause|resume|toggle|stop [NAME]]", handle_ipc);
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
    fn formats_clock_and_duration() {
        assert_eq!(format_clock(245), "4:05");
        assert_eq!(format_clock(3723), "1:02:03");
        assert_eq!(format_duration(5400), "1 h 30 min");
        assert_eq!(format_duration(45), "45 s");
        assert_eq!(format_duration(0), "0 s");
    }
}
