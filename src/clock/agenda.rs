//! What's on in the calendars `[Clock.Calendars]` names, each an iCalendar address or file: Google's
//! "secret address in iCal format", or what Outlook, Nextcloud and Fastmail publish.
//!
//! None of them tells of a change, so each is asked when the answer can matter: as the panel opens, and just
//! before the bar would show that something begins.
use std::{
    cell::RefCell,
    collections::HashSet,
    path::PathBuf,
    process::Stdio,
    rc::Rc,
    time::{Duration, Instant},
};

use chrono::{Datelike, NaiveDate};
use futures_lite::AsyncWriteExt;
use jiff::{ToSpan, ZonedDateTime, civil::Date, tz::TimeZone};
use slint::{ModelRc, VecModel};

use super::ics::{self, Event};
use crate::components::sync_rows;
use crate::core::{self, Task, files, launch, paths, settings, windows};
use crate::launcher::Ask;
use crate::{AgendaRow, AgendaState};

/// How many minutes before an event the bar shows it, and how long after it began.
const SOON: (i64, i64) = (10, 5);
/// How many minutes before events begin the calendars are asked: as the bar would show one, so one called off never
/// comes up, and again for a call made at the last moment.
const LOOKS: [i64; 2] = [SOON.0 + 1, 2];
/// How many minutes after its end a call can still be joined, as some run over.
const OVERTIME: i64 = 30;

#[derive(Clone, Copy, PartialEq)]
enum Trouble {
    Offline,
    /// The address isn't one of a calendar, or no longer.
    Refused,
}

struct Calendar {
    name: String,
    source: String,
    text: String,
    /// Still to be asked for: later, while nobody is there or the network is away.
    due: bool,
    asking: bool,
    asked: Option<Instant>,
    trouble: Option<Trouble>,
    fetch: Option<Task>,
}

impl Calendar {
    /// Whether it wasn't asked for within `rest`.
    fn rested(&self, rest: Duration) -> bool {
        self.asked.is_none_or(|at| at.elapsed() >= rest)
    }
}

#[derive(Default)]
struct State {
    calendars: Vec<Calendar>,
    /// The days worked out, on the clocks of a zone, and what is on in them.
    window: Option<(Date, Date, TimeZone)>,
    events: Vec<Event>,
    /// What the panel lists, and what the bar shows.
    listed: Vec<Event>,
    soon: Option<Event>,
    joined: Option<Event>,
    rows: Rc<VecModel<AgendaRow>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

// ── Asking ──

fn cache_dir() -> PathBuf {
    paths::data_dir().join("calendars")
}

fn cached(source: &str) -> PathBuf {
    let name = source.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    cache_dir().join(format!("{name:016x}.ics"))
}

async fn get(source: &str) -> Result<String, Trouble> {
    if !source.starts_with("https://") {
        let path = source.strip_prefix("~/").map_or_else(|| source.into(), |p| paths::home().join(p));
        return blocking::unblock(move || std::fs::read_to_string(path).map_err(|_| Trouble::Refused)).await;
    }
    // The address is the key to the calendar, so it goes where no other user can list it.
    let mut curl = core::command("curl")
        .args(["--silent", "--compressed", "--write-out", "\n%{http_code}", "--location", "--proto", "=https"])
        .args(["--max-time", "20", "--max-filesize", "50M", "--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| Trouble::Offline)?;
    let line = format!("url = \"{}\"\n", source.replace(['"', '\\', '\n'], ""));
    curl.stdin.take().ok_or(Trouble::Offline)?.write_all(line.as_bytes()).await.map_err(|_| Trouble::Offline)?;
    let done = core::within(Duration::from_secs(22), curl.output()).await.and_then(Result::ok).ok_or(Trouble::Offline)?;
    let said = String::from_utf8_lossy(&done.stdout);
    let (text, status) = said.rsplit_once('\n').ok_or(Trouble::Offline)?;
    match status {
        "200" if done.status.success() && text.trim_start().starts_with("BEGIN:VCALENDAR") => Ok(text.to_owned()),
        "200" if !done.status.success() => Err(Trouble::Offline),
        "200" | "401" | "403" | "404" | "410" => Err(Trouble::Refused),
        _ => Err(Trouble::Offline),
    }
}

fn answered(index: usize, got: Result<String, Trouble>) {
    with(|s| {
        let Some(c) = s.calendars.get_mut(index) else { return };
        c.asking = false;
        c.trouble = got.as_ref().err().copied();
        let text = match got {
            Err(Trouble::Offline) => {
                c.due = true;
                return;
            }
            Err(Trouble::Refused) => {
                let _ = std::fs::remove_file(cached(&c.source));
                String::new()
            }
            Ok(text) => text,
        };
        if c.text != text {
            if !text.is_empty() && c.source.starts_with("https://") {
                let _ = std::fs::create_dir_all(cache_dir());
                let _ = files::write_atomic(&cached(&c.source), &text);
            }
            c.text = text;
            s.window = None;
        }
    });
    super::publish();
}

/// Asks for the calendars that are due and weren't asked for within `rest`, unless nobody is there to see them.
fn look(rest: Duration) {
    if crate::lock::engaged() || crate::power::idle::screen_off() {
        return;
    }
    let due: Vec<(usize, String)> = with(|s| {
        let due = s.calendars.iter_mut().enumerate().filter(|(_, c)| c.due && !c.asking && c.rested(rest));
        due.map(|(i, c)| {
            (c.due, c.asking, c.asked) = (false, true, Some(Instant::now()));
            (i, c.source.clone())
        })
        .collect()
    });
    for (i, source) in due {
        let fetch = core::spawn(async move { answered(i, get(&source).await) });
        with(|s| s.calendars[i].fetch = Some(fetch));
    }
}

pub fn ask() {
    with(|s| s.calendars.iter_mut().for_each(|c| c.due = true));
    look(Duration::ZERO);
}

/// As the panel opens: what was asked for in the last minute is still new, or still out of reach.
pub fn ask_as_opened() {
    let rest = Duration::from_secs(60);
    with(|s| s.calendars.iter_mut().filter(|c| c.rested(rest)).for_each(|c| c.due = true));
    look(rest);
}

/// At each minute's turn. Something new most likely begins on a quarter of an hour.
pub fn tick() {
    let now = ZonedDateTime::now();
    let begins = |minutes: i64| (i64::from(now.minute()) + minutes) % 15 == 0 || with(|s| s.events.iter().any(|e| !e.all_day && until(e, &now) == minutes));
    if LOOKS.into_iter().any(begins) { ask() } else { look(Duration::ZERO) }
}

// ── Showing ──

/// Whose calendar an address is, as Google's say.
fn owner(source: &str) -> String {
    source.split_once("/ical/").and_then(|(_, rest)| rest.split('/').next()).unwrap_or("").replace("%40", "@").to_ascii_lowercase()
}

fn date(day: NaiveDate) -> Date {
    Date::constant(day.year() as i16, day.month() as i8, day.day() as i8)
}

fn chrono_date(day: Date) -> NaiveDate {
    NaiveDate::from_ymd_opt(day.year().into(), day.month() as u32, day.day() as u32).unwrap_or_default()
}

/// Whole minutes until it begins, the one that is running counted.
fn until(e: &Event, now: &ZonedDateTime) -> i64 {
    (e.start.timestamp().as_second() - now.timestamp().as_second() + 59).div_euclid(60)
}

fn hour(at: &ZonedDateTime) -> String {
    at.strftime("%H:%M").to_string()
}

impl State {
    /// Works out the days of a month and the coming ones, once for each month looked at.
    fn cover(&mut self, month: Date, today: Date) {
        let from = month.min(today);
        let to = month.last_of_month().max(today.saturating_add(14.days()));
        let window = Some((from, to, TimeZone::system()));
        if self.window == window {
            return;
        }
        self.window = window;
        let zone = TimeZone::system();
        let events = self.calendars.iter().flat_map(|c| ics::events(&c.text, &owner(&c.source), from, to, &zone));
        let mut seen = HashSet::new();
        self.events = events.filter(|e| e.occurrence.as_ref().is_none_or(|id| seen.insert(id.clone()))).collect();
        self.events.sort_by(|a, b| a.order().cmp(&b.order()));
    }

    /// The next start, falling back to the most recent one still in its grace period.
    fn reminder(&self, now: &ZonedDateTime) -> Option<&Event> {
        self.events
            .iter()
            .filter(|e| !e.all_day && !e.alone && e.end > *now && self.joined.as_ref() != Some(e))
            .filter_map(|e| {
                let minutes = until(e, now);
                (-SOON.1 + 1..=SOON.0).contains(&minutes).then_some((minutes, e))
            })
            .min_by_key(|(minutes, _)| (*minutes < 0, minutes.abs()))
            .map(|(_, e)| e)
    }

    fn on(&self, day: Date) -> impl Iterator<Item = &Event> {
        self.events.iter().filter(move |e| e.start.date() <= day && day <= e.last_day())
    }

    fn trouble(&self) -> String {
        let say = |trouble: Trouble, before: &str, after: &str| {
            let names: Vec<&str> = self.calendars.iter().filter(|c| c.trouble == Some(trouble)).map(|c| c.name.as_str()).collect();
            (!names.is_empty()).then(|| format!("{before} {}{after}", names.join(" and ")))
        };
        let refused = say(Trouble::Refused, "Couldn’t load", ". Check its address in the settings.");
        refused.into_iter().chain(say(Trouble::Offline, "Couldn’t reach", " just now.")).collect::<Vec<_>>().join(" ")
    }
}

/// How a day is called, seen from today.
fn day_name(day: Date, today: Date) -> String {
    match day.since(today).map_or(0, |d| d.get_days()) {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        2..7 => day.strftime("%A").to_string(),
        _ => day.strftime("%A, %-d %B").to_string(),
    }
}

/// What the launcher finds: the next of each event to come. One of today is joined, another opens its day.
pub fn asks() -> Vec<Ask> {
    let now = ZonedDateTime::now();
    let today = now.date();
    let mut seen = HashSet::new();
    let coming: Vec<Event> = with(|s| s.events.iter().filter(|e| !e.alone && e.end > now && seen.insert(e.title.clone())).cloned().collect());
    let ask = |e: Event| {
        let day = e.start.date().max(today);
        let when = if e.all_day || e.start.date() < today { day_name(day, today) } else { format!("{} at {}", day_name(day, today), hour(&e.start)) };
        let call = e.link.is_some() && day == today;
        let about = if e.link.is_some() || e.place.is_empty() { when.clone() } else { format!("{when}  ·  {}", e.place) };
        let words = format!("{when} {} calendar event meeting", e.place);
        let title = e.title.clone();
        let run = move || {
            if call {
                join(Some(e.clone()))
            } else {
                super::open_day(chrono_date(day))
            }
            Ok(())
        };
        Ask::new("calendar", title, if call { "Join" } else { "Open" }, run).about(about).words(words).written()
    };
    coming.into_iter().map(ask).collect()
}

fn row(e: &Event, now: &ZonedDateTime, day: Date, notes: &[String]) -> AgendaRow {
    let whole = e.all_day || e.start.date() < day && day < e.last_day();
    let (from, to) = if whole {
        ("All day".into(), String::new())
    } else if e.start.date() < day {
        ("Until".into(), hour(&e.end))
    } else {
        (hour(&e.start), if e.end > e.start { hour(&e.end) } else { String::new() })
    };
    AgendaRow {
        from: from.into(),
        to: to.into(),
        title: e.title.as_str().into(),
        place: if e.alone { "Everyone else declined" } else { e.place.as_str() }.into(),
        call: e.link.is_some() && !e.alone && *now < &e.end + OVERTIME.minutes(),
        now: !e.all_day && e.start <= *now && *now < e.end,
        soon: !e.all_day && e.end > *now && until(e, now) <= SOON.0,
        over: e.alone || e.end <= *now,
        noted: crate::notes::about(&e.title, notes),
    }
}

/// A title short enough for the bar.
fn brief(title: &str) -> String {
    const MOST: usize = 26;
    if title.chars().count() <= MOST {
        return title.into();
    }
    let cut: String = title.chars().take(MOST).collect();
    let words = cut.rsplit_once(' ').map_or(cut.as_str(), |(words, _)| words);
    format!("{}…", words.trim_end_matches([' ', ',', '-', '–', ':']))
}

/// Shows what's on that day, and works out the days of the month from `first` for `busy`.
pub fn publish(first: NaiveDate, day: NaiveDate) {
    let state = with(|s| {
        let (now, day) = (ZonedDateTime::now(), date(day));
        let today = now.date();
        s.cover(date(first), today);
        s.listed = s.on(day).cloned().collect();
        let notes = if s.listed.is_empty() { Vec::new() } else { crate::notes::titles() };
        let rows: Vec<AgendaRow> = s.listed.iter().map(|e| row(e, &now, day, &notes)).collect();
        let current = rows.iter().position(|r| !r.over).unwrap_or(rows.len()) as i32;
        sync_rows(&s.rows, rows);
        let name = |d: Date| match d.since(today).map_or(0, |d| d.get_days()) {
            0 => "Today".to_string(),
            1 => "Tomorrow".into(),
            _ => d.strftime("%A, %-d %B").to_string(),
        };
        let next = s.events.iter().find(|e| !e.all_day && !e.alone && e.start > now).filter(|_| day == today);
        let next = next.map(|e| {
            let on = match e.start.date().since(today).map_or(0, |d| d.get_days()) {
                1 => "tomorrow".into(),
                2..7 => e.start.strftime("%A").to_string(),
                _ => e.start.strftime("%A, %-d %B").to_string(),
            };
            format!("Nothing today. Next is {}, {on} at {}.", e.title, hour(&e.start))
        });
        let was_soon = s.soon.is_some();
        s.soon = s.reminder(&now).cloned();
        if was_soon && s.soon.is_none() {
            // It may name the event's chip, which goes.
            crate::bar::tooltip::hide();
        }
        let mut state = AgendaState {
            available: !s.calendars.is_empty(),
            day: name(day).into(),
            empty: next.unwrap_or_else(|| "Nothing on.".into()).into(),
            current,
            trouble: s.trouble().into(),
            ..Default::default()
        };
        if let Some(e) = &s.soon {
            let minutes = until(e, &now);
            state.soon = brief(&e.title).into();
            state.soon_when = if minutes > 0 { format!("{minutes} min") } else { "now".into() }.into();
            state.soon_call = e.link.is_some();
            state.soon_tip = format!("{}\n{} at {}", e.title, if e.link.is_some() { "Join the call" } else { "Begins" }, hour(&e.start)).into();
        }
        state
    });
    windows::publish("agenda", move |w| w.global::<crate::Agenda>().set_state(state.clone()));
}

/// Whether anything is on that day.
pub fn busy(day: NaiveDate) -> bool {
    with(|s| s.on(date(day)).next().is_some())
}

/// Opens an event's call, which has the bar's chip done with.
fn join(event: Option<Event>) {
    let Some((event, link)) = event.and_then(|e| e.link.clone().map(|link| (e, link))) else { return };
    launch::open(&link);
    with(|s| s.joined = Some(event));
    crate::bar::panels::close();
    super::publish();
}

/// Opens the note about an event, the same one each time it repeats.
fn take_notes(event: Option<Event>) {
    let Some(event) = event else { return };
    crate::notes::open_about(&crate::bar::panels::screen(), &event.title);
}

fn adopt(s: &settings::Settings) {
    let wanted = &s.clock.calendars;
    let changed = with(|state| {
        if state.calendars.iter().map(|c| (&c.name, &c.source)).eq(wanted.iter().map(|(name, source)| (name, source))) {
            return false;
        }
        let calendar = |(name, source): &(String, String)| Calendar {
            name: name.clone(),
            source: source.clone(),
            text: std::fs::read_to_string(cached(source)).unwrap_or_default(),
            due: true,
            asking: false,
            asked: None,
            trouble: None,
            fetch: None,
        };
        state.calendars = wanted.iter().map(calendar).collect();
        state.window = None;
        true
    });
    if !changed {
        return;
    }
    for file in std::fs::read_dir(cache_dir()).into_iter().flatten().flatten() {
        if !wanted.iter().any(|(_, source)| cached(source) == file.path()) {
            let _ = std::fs::remove_file(file.path());
        }
    }
    super::publish();
    look(Duration::ZERO);
}

pub fn start() {
    let rows = with(|s| s.rows.clone());
    windows::publish("agenda.calls", move |w| {
        crate::slint_set!(w.global::<crate::Agenda>(),
            set_rows => ModelRc::from(rows.clone()),
            on_join => |i| join(with(|s| s.listed.get(i as usize).cloned())),
            on_take_notes => |i| take_notes(with(|s| s.listed.get(i as usize).cloned())),
            on_join_soon => || join(with(|s| s.soon.clone())),
        );
    });
    adopt(&settings::get());
    settings::on_change(adopt);
    crate::power::session::on_resume(ask);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agenda(events: &[(&str, &str)]) -> State {
        let mut state = State::default();
        let text = events
            .iter()
            .map(|(uid, time)| format!("BEGIN:VEVENT\nUID:{uid}\nSUMMARY:Meeting\nDTSTART:20260302T{time}00\nDURATION:PT30M\nEND:VEVENT\n"))
            .collect();
        state.calendars.push(Calendar { text, name: String::new(), source: String::new(), asking: false, asked: None, due: false, trouble: None, fetch: None });
        let day = Date::constant(2026, 3, 2);
        state.cover(day.first_of_month(), day);
        state
    }

    #[test]
    fn only_copies_of_the_same_occurrence_are_merged() {
        let state = agenda(&[("a", "1300"), ("b", "1300"), ("a", "1300"), ("a", "1400")]);
        assert_eq!(state.events.len(), 3);
    }

    #[test]
    fn reminder_prefers_the_next_start_then_the_latest_in_progress() {
        let mut state = agenda(&[("started", "1258"), ("next", "1302"), ("later", "1309")]);
        let now = Date::constant(2026, 3, 2).at(13, 0, 0, 0).to_zoned_datetime(TimeZone::system()).unwrap();
        assert_eq!(state.reminder(&now).unwrap().start.minute(), 2);
        state.joined = state.reminder(&now).cloned();
        assert_eq!(state.reminder(&now).unwrap().start.minute(), 9);
        state.events.pop();
        assert_eq!(state.reminder(&now).unwrap().start.minute(), 58);
    }
}
