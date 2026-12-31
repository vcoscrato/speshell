//! The clock: the time in the bar, the clock panel, and countdown timers.
mod agenda;
mod ics;
mod timer_text;
pub mod timers;
pub use agenda::asks;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use jiff::{ToSpan, ZonedDateTime, civil::Date, tz};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::bar::panels;
use crate::core::{launch, settings, windows};
use crate::themes::{self, fx};
use crate::{ClockState, Day, PanelName, PanelWindow};

/// The time here, by the time zone as it is now: jiff alone would keep to one for minutes after it changes.
pub fn now() -> ZonedDateTime {
    tz::reset_system_time_zone_cache();
    ZonedDateTime::now()
}

/// A time as the shell writes it.
pub fn hour(at: &ZonedDateTime) -> String {
    at.strftime("%H:%M").to_string()
}

/// How far round the dial the hour and the minute hand are.
pub fn hands(now: &ZonedDateTime) -> (f32, f32) {
    let minutes = now.minute() as f32 / 60.0;
    (((now.hour() % 12) as f32 + minutes) / 12.0, minutes)
}

/// How long until the minute has just turned.
pub fn until_next_minute(now: &ZonedDateTime) -> Duration {
    Duration::from_millis(60_020 - now.timestamp().as_millisecond().rem_euclid(60_000) as u64)
}

/// The first day of the month a number of months away.
fn months_on(day: Date, by: i32) -> Date {
    day.first_of_month().saturating_add(by.months())
}

/// The weeks of the month from its first day, from Sunday.
fn month_days(first: Date, today: Date, chosen: Date) -> Vec<Day> {
    let count = i32::from(first.days_in_month());
    let blanks = i32::from(first.weekday().to_sunday_zero_offset());
    (0..(blanks + count + 6) / 7 * 7)
        .map(|i| {
            let day = (blanks..blanks + count).contains(&i).then(|| first.saturating_add((i - blanks).days()));
            Day {
                number: day.map_or(0, |d| d.day().into()),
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
    month: Cell<Date>,
    chosen: Cell<Date>,
    days: Rc<VecModel<Day>>,
    has_calendar: Cell<bool>,
    /// The theme's face, drawn over the dropdown's dial.
    face: Option<(Rc<RefCell<fx::host::ClockFace>>, fx::host::HostHandle)>,
    minute: slint::Timer,
    /// The date at the last tick.
    today: Cell<Date>,
}

thread_local! {
    static CLOCK: RefCell<Option<Rc<ClockPart>>> = const { RefCell::new(None) };
}

fn clock() -> Option<Rc<ClockPart>> {
    CLOCK.with_borrow(Clone::clone)
}

/// Shows the time and what's on again.
pub fn publish() {
    if let Some(part) = clock() {
        part.publish();
    }
}

/// Opens the panel at a day.
fn open_day(day: Date) {
    panels::open_at(PanelName::Clock, "", None);
    if let Some(part) = clock() {
        part.choose(day);
    }
}

fn has_calendar(s: &settings::Settings) -> bool {
    !s.clock.calendar_url.is_empty() && launch::has_command("xdg-open")
}

impl ClockPart {
    fn publish(&self) {
        let now = now();
        let today = now.date();
        let (first, chosen) = (self.month.get(), self.chosen.get());
        agenda::publish(first, chosen);
        let days = month_days(first, today, chosen);
        let at = days.iter().position(|d| d.today).map(|i| i as i32);
        let weeks = days.len() as i32 / 7;
        crate::components::sync_rows(&self.days, days);
        let (hour_turn, minute_turn) = hands(&now);
        let state = ClockState {
            time: hour(&now).into(),
            date: now.strftime("%a %-d %b").to_string().into(),
            long_date: today.strftime("%A, %-d %B").to_string().into(),
            month: first.strftime("%B").to_string().into(),
            year: first.strftime("%Y").to_string().into(),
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

    fn choose(&self, day: Date) {
        self.chosen.set(day);
        self.month.set(months_on(day, 0));
        self.publish();
    }

    /// Shows the time now. One left open at today is at the new day after midnight.
    fn tick(&self) {
        let today = now().date();
        let was = self.today.replace(today);
        if self.chosen.get() == was && self.month.get() == months_on(was, 0) {
            self.choose(today);
        } else {
            self.publish();
        }
    }

    fn back_to_today(&self) {
        self.choose(now().date());
    }
}

/// Sets the time at each minute's turn.
fn arm(part: &Rc<ClockPart>) {
    let weak = Rc::downgrade(part);
    part.minute.start(slint::TimerMode::SingleShot, until_next_minute(&now()), move || {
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
    let today = now().date();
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
            on_choose => |number| if let Some(c) = clock() { c.choose(c.month.get().saturating_add((number - 1).days())); },
            on_step => |days| if let Some(c) = clock() { c.choose(c.chosen.get().saturating_add(days.days())); },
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
