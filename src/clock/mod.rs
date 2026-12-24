//! The clock: the time in the bar, the clock panel, and countdown timers.
pub mod timers;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use chrono::{DateTime, Datelike, Local, Timelike};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::bar::panels;
use crate::core::{launch, settings, windows};
use crate::themes::{self, fx};
use crate::{ClockState, Day, PanelWindow};

/// How far round the dial the hour and the minute hand are.
pub fn hands(now: &DateTime<Local>) -> (f32, f32) {
    let minutes = now.minute() as f32 / 60.0;
    (((now.hour() % 12) as f32 + minutes) / 12.0, minutes)
}

/// How long until the minute has just turned.
pub fn until_next_minute(now: &DateTime<Local>) -> Duration {
    Duration::from_millis(60_020 - now.timestamp_millis().rem_euclid(60_000) as u64)
}

fn month_index(day: chrono::NaiveDate) -> i32 {
    day.year() * 12 + day.month0() as i32
}

/// The weeks of the month, from Sunday, and its first day.
fn month_days(month: i32, today: chrono::NaiveDate) -> (Vec<Day>, chrono::NaiveDate) {
    let first = chrono::NaiveDate::from_ymd_opt(month.div_euclid(12), month.rem_euclid(12) as u32 + 1, 1).unwrap();
    let next = first.checked_add_months(chrono::Months::new(1)).unwrap();
    let count = (next - first).num_days() as i32;
    let blanks = first.weekday().num_days_from_sunday() as i32;
    let days = (0..(blanks + count + 6) / 7 * 7)
        .map(|i| {
            let n = i - blanks + 1;
            Day { number: if n > 0 && n <= count { n } else { 0 }, today: n > 0 && first.with_day(n as u32) == Some(today), weekend: matches!(i % 7, 0 | 6) }
        })
        .collect();
    (days, first)
}

struct ClockPart {
    month: Cell<i32>,
    days: Rc<VecModel<Day>>,
    has_calendar: Cell<bool>,
    /// The theme's face, drawn over the dropdown's dial.
    face: Option<(Rc<RefCell<fx::host::ClockFace>>, fx::host::HostHandle)>,
    minute: slint::Timer,
}

thread_local! {
    static CLOCK: RefCell<Option<Rc<ClockPart>>> = const { RefCell::new(None) };
}

fn clock() -> Option<Rc<ClockPart>> {
    CLOCK.with(|c| c.borrow().clone())
}

fn has_calendar(s: &settings::Settings) -> bool {
    !s.clock.calendar_url.is_empty() && launch::has_command("xdg-open")
}

impl ClockPart {
    fn publish(&self) {
        let now = Local::now();
        let today = now.date_naive();
        let month = self.month.get();
        let (days, first) = month_days(month, today);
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
            hour_turn,
            minute_turn,
            has_calendar: self.has_calendar.get(),
            has_face: themes::active().effects.is_some(),
        };
        windows::publish("clock", move |w| w.global::<crate::Clock>().set_state(state.clone()));
    }

    fn shift(&self, by: i32) {
        self.month.set(self.month.get() + by);
        self.publish();
    }

    fn back_to_today(&self) {
        self.month.set(month_index(Local::now().date_naive()));
        self.publish();
    }
}

/// Sets the time at each minute's turn.
fn arm(part: &Rc<ClockPart>) {
    let weak = Rc::downgrade(part);
    part.minute.start(slint::TimerMode::SingleShot, until_next_minute(&Local::now()), move || {
        if let Some(part) = weak.upgrade() {
            part.publish();
            arm(&part);
        }
    });
}

fn attach_face(window: &PanelWindow) -> (Rc<RefCell<fx::host::ClockFace>>, fx::host::HostHandle) {
    let (face, handle) = fx::host::attach_dial(window, |w| w.get_panel() == "clock");
    window.global::<crate::Fx>().on_dial(face.borrow().effect.reporter());
    (face, handle)
}

pub const COMMAND: crate::core::ipc::Command = crate::core::ipc::Command::new("clock", "", |_| {
    panels::toggle_on_focused("clock");
    Some("ok".into())
});

pub fn start() {
    let Some(window) = panels::window() else { return };
    let days = Rc::new(VecModel::default());
    let part = Rc::new(ClockPart {
        month: Cell::new(month_index(Local::now().date_naive())),
        days: days.clone(),
        has_calendar: Cell::new(has_calendar(&settings::get())),
        face: themes::effects_can_draw().then(|| attach_face(&window)),
        minute: slint::Timer::default(),
    });
    windows::publish("clock.lists", move |w| {
        crate::slint_set!(w.global::<crate::Clock>(),
            set_days => ModelRc::from(days.clone()),
            on_shift => |by| if let Some(c) = clock() { c.shift(by); },
            on_today => || if let Some(c) = clock() { c.back_to_today(); },
            on_open_calendar => || { launch::run("xdg-open", &["xdg-open".into(), settings::get().clock.calendar_url.clone()], None); panels::close(); },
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
            part.publish();
            arm(&part);
        }
    });
    panels::register("clock", |shown| {
        let Some(part) = clock() else { return };
        if shown {
            part.back_to_today();
        } else if let Some((face, _)) = &part.face {
            face.borrow_mut().pause();
        }
    });
    part.publish();
    arm(&part);
    CLOCK.set(Some(part));
    timers::start();
}
