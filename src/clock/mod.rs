//! The clock: the time in the bar, the clock panel, and countdown timers.
mod agenda;
mod ics;
pub mod timers;
pub use agenda::asks;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use chrono::{DateTime, Datelike, Local, NaiveDate, Timelike};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::bar::panels;
use crate::core::{launch, settings, windows};
use crate::themes::{self, fx};
use crate::{ClockState, Day, PanelName, PanelWindow};

/// How far round the dial the hour and the minute hand are.
pub fn hands(now: &DateTime<Local>) -> (f32, f32) {
    let minutes = now.minute() as f32 / 60.0;
    (((now.hour() % 12) as f32 + minutes) / 12.0, minutes)
}

/// How long until the minute has just turned.
pub fn until_next_minute(now: &DateTime<Local>) -> Duration {
    Duration::from_millis(60_020 - now.timestamp_millis().rem_euclid(60_000) as u64)
}

/// The first day of the month a number of months away.
fn months_on(day: NaiveDate, by: i32) -> NaiveDate {
    let month = day.year() * 12 + day.month0() as i32 + by;
    NaiveDate::from_ymd_opt(month.div_euclid(12), month.rem_euclid(12) as u32 + 1, 1).unwrap_or(day)
}

/// The weeks of the month from its first day, from Sunday.
fn month_days(first: NaiveDate, today: NaiveDate, chosen: NaiveDate) -> Vec<Day> {
    let count = (months_on(first, 1) - first).num_days() as i32;
    let blanks = first.weekday().num_days_from_sunday() as i32;
    (0..(blanks + count + 6) / 7 * 7)
        .map(|i| {
            let day = u32::try_from(i - blanks + 1).ok().and_then(|n| first.with_day(n));
            Day {
                number: day.map_or(0, |d| d.day() as i32),
                today: day == Some(today),
                weekend: matches!(i % 7, 0 | 6),
                chosen: day == Some(chosen),
                busy: day.is_some_and(agenda::busy),
            }
        })
        .collect()
}

struct ClockPart {
    /// The first day of the month shown, and the day in the calendars.
    month: Cell<NaiveDate>,
    chosen: Cell<NaiveDate>,
    days: Rc<VecModel<Day>>,
    has_calendar: Cell<bool>,
    /// The theme's face, drawn over the dropdown's dial.
    face: Option<(Rc<RefCell<fx::host::ClockFace>>, fx::host::HostHandle)>,
    minute: slint::Timer,
    /// The date at the last tick.
    today: Cell<NaiveDate>,
}

thread_local! {
    static CLOCK: RefCell<Option<Rc<ClockPart>>> = const { RefCell::new(None) };
}

fn clock() -> Option<Rc<ClockPart>> {
    CLOCK.with(|c| c.borrow().clone())
}

/// Shows the time and what's on again.
pub fn publish() {
    if let Some(part) = clock() {
        part.publish();
    }
}

/// Opens the panel at a day.
fn open_day(day: NaiveDate) {
    panels::open_at(PanelName::Clock, "", None);
    if let Some(part) = clock() {
        part.choose(Some(day));
    }
}

fn has_calendar(s: &settings::Settings) -> bool {
    !s.clock.calendar_url.is_empty() && launch::has_command("xdg-open")
}

impl ClockPart {
    fn publish(&self) {
        let now = Local::now();
        let today = now.date_naive();
        let (first, chosen) = (self.month.get(), self.chosen.get());
        agenda::publish(first, chosen);
        let days = month_days(first, today, chosen);
        let at = days.iter().position(|d| d.today).map(|i| i as i32);
        let weeks = days.len() as i32 / 7;
        crate::components::sync_rows(&self.days, days);
        let (hour_turn, minute_turn) = hands(&now);
        let state = ClockState {
            time: now.format("%H:%M").to_string().into(),
            date: now.format("%a %-d %b").to_string().into(),
            long_date: today.format("%A, %-d %B").to_string().into(),
            month: first.format("%B").to_string().into(),
            year: first.format("%Y").to_string().into(),
            weeks,
            today_week: at.map_or(-1, |at| at / 7),
            today_weekday: at.map_or(-1, |at| at % 7),
            away: at.is_none() || chosen != today,
            hour_turn,
            minute_turn,
            has_calendar: self.has_calendar.get(),
            has_face: themes::active().effects.is_some(),
        };
        windows::publish("clock", move |w| w.global::<crate::Clock>().set_state(state.clone()));
    }

    fn shift(&self, by: i32) {
        self.month.set(months_on(self.month.get(), by));
        self.publish();
    }

    fn choose(&self, day: Option<NaiveDate>) {
        let Some(day) = day else { return };
        self.chosen.set(day);
        self.month.set(months_on(day, 0));
        self.publish();
    }

    /// Shows the time now. One left open at today is at the new day after midnight.
    fn tick(&self) {
        let today = Local::now().date_naive();
        let was = self.today.replace(today);
        if self.chosen.get() == was && self.month.get() == months_on(was, 0) {
            self.choose(Some(today));
        } else {
            self.publish();
        }
    }

    fn back_to_today(&self) {
        self.choose(Some(Local::now().date_naive()));
    }
}

/// Sets the time at each minute's turn.
fn arm(part: &Rc<ClockPart>) {
    let weak = Rc::downgrade(part);
    part.minute.start(slint::TimerMode::SingleShot, until_next_minute(&Local::now()), move || {
        if let Some(part) = weak.upgrade() {
            agenda::tick();
            part.tick();
            arm(&part);
        }
    });
}

fn attach_face(window: &PanelWindow) -> (Rc<RefCell<fx::host::ClockFace>>, fx::host::HostHandle) {
    let (face, handle) = fx::host::attach_dial(window, |w| w.get_dashboard() || w.get_panel() == PanelName::Clock);
    window.global::<crate::Fx>().on_dial(face.borrow().effect.reporter(window));
    (face, handle)
}

pub const PANEL: panels::Panel = panels::Panel {
    name: PanelName::Clock,
    id: "clock",
    title: "Clock",
    icon: "calendar",
    description: "Clock and calendar",
    words: "date time calendar",
    available: || true,
    shown,
};

fn shown(shown: bool) {
    let Some(part) = clock() else { return };
    if shown {
        part.back_to_today();
        agenda::ask_as_opened();
    } else if let Some((face, _)) = &part.face {
        face.borrow_mut().pause();
    }
}

pub fn start() {
    let Some(window) = panels::window() else { return };
    let days = Rc::new(VecModel::default());
    let today = Local::now().date_naive();
    let part = Rc::new(ClockPart {
        month: Cell::new(months_on(today, 0)),
        chosen: Cell::new(today),
        days: days.clone(),
        has_calendar: Cell::new(has_calendar(&settings::get())),
        face: themes::effects_can_draw().then(|| attach_face(&window)),
        minute: slint::Timer::default(),
        today: Cell::new(today),
    });
    windows::publish("clock.lists", move |w| {
        crate::slint_set!(w.global::<crate::Clock>(),
            set_days => ModelRc::from(days.clone()),
            on_shift => |by| if let Some(c) = clock() { c.shift(by); },
            on_choose => |number| if let Some(c) = clock() { c.choose(c.month.get().with_day(number as u32)); },
            on_step => |days| if let Some(c) = clock() { c.choose(c.chosen.get().checked_add_signed(chrono::Duration::days(days.into()))); },
            on_today => || if let Some(c) = clock() { c.back_to_today(); },
            on_open_calendar => || { launch::open(&settings::get().clock.calendar_url); panels::close(); },
        );
    });
    themes::on_change(|| {
        let Some(part) = clock() else { return };
        if let Some((face, _)) = &part.face {
            let mut p = face.borrow_mut();
            p.effect.clear();
            p.release();
        }
        part.publish();
    });
    settings::on_change(|s| {
        if let Some(part) = clock() {
            part.has_calendar.set(has_calendar(s));
            part.publish();
        }
    });
    crate::power::session::on_resume(|| {
        if let Some(part) = clock() {
            part.tick();
            arm(&part);
        }
    });
    part.publish();
    arm(&part);
    CLOCK.set(Some(part));
    agenda::start();
    timers::start();
}
