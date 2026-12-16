//! The clock: the time in the bar, the clock panel, and countdown timers.
pub mod timers;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use chrono::{Datelike, Timelike};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::bar::panels;
use crate::core::{launch, settings, windows};
use crate::themes::{self, fx};
use crate::{Day, PanelWindow};

/// The locale's first day of the week, 0 for Sunday, as glibc's LC_TIME gives it.
const FIRST_WEEKDAY: usize = 0;

fn month_index(day: chrono::NaiveDate) -> i32 {
    day.year() * 12 + day.month0() as i32
}

/// Six weeks of the month, from the locale's first weekday, and its title.
fn month_days(month: i32, today: chrono::NaiveDate) -> (Vec<Day>, String) {
    let first = chrono::NaiveDate::from_ymd_opt(month.div_euclid(12), month.rem_euclid(12) as u32 + 1, 1).unwrap();
    let next = first.checked_add_months(chrono::Months::new(1)).unwrap();
    let count = (next - first).num_days() as i32;
    let blanks = (first.weekday().num_days_from_sunday() as i32 - FIRST_WEEKDAY as i32 + 7) % 7;
    let days = (0..42)
        .map(|i| {
            let n = i - blanks + 1;
            let weekday = (FIRST_WEEKDAY as i32 + i) % 7;
            Day {
                number: if n > 0 && n <= count { n } else { 0 },
                today: n > 0 && first.with_day(n as u32) == Some(today),
                weekend: weekday == 0 || weekday == 6,
            }
        })
        .collect();
    (days, first.format("%B %Y").to_string())
}

struct ClockPart {
    window: PanelWindow,
    month: Cell<i32>,
    days: Rc<VecModel<Day>>,
    face: Option<Rc<RefCell<fx::host::ClockFace>>>,
    _face_handle: Option<fx::host::HostHandle>,
    minute: slint::Timer,
}

thread_local! {
    static CLOCK: RefCell<Option<Rc<ClockPart>>> = const { RefCell::new(None) };
}

fn clock() -> Option<Rc<ClockPart>> {
    CLOCK.with(|c| c.borrow().clone())
}

impl ClockPart {
    fn publish(&self) {
        let now = chrono::Local::now();
        let today = now.date_naive();
        let month = self.month.get();
        let (days, title) = month_days(month, today);
        self.days.set_vec(days);
        let minutes = now.minute() as f32;
        let time: SharedString = now.format("%H:%M").to_string().into();
        let date: SharedString = format!("{}   ", now.format("%a %-d %b")).into();
        let long_date: SharedString = today.format("%A, %-d %B").to_string().into();
        let title: SharedString = title.into();
        let showing_today = month == month_index(today);
        let hour_turn = ((now.hour() % 12) as f32 + minutes / 60.0) / 12.0;
        let minute_turn = minutes / 60.0;
        windows::publish("clock", move |w| {
            crate::slint_set!(w.global::<crate::Clock>(),
                set_time => time.clone(), set_date => date.clone(), set_long_date => long_date.clone(),
                set_month => title.clone(), set_showing_today => showing_today, set_hour_turn => hour_turn, set_minute_turn => minute_turn,
            );
        });
    }

    fn shift(&self, by: i32) {
        self.month.set(self.month.get() + by);
        self.publish();
    }

    fn back_to_today(&self) {
        self.month.set(month_index(chrono::Local::now().date_naive()));
        self.publish();
    }
}

/// Sets the time at each minute's turn, accounting for sub-second offset.
fn arm(part: &Rc<ClockPart>) {
    let now = chrono::Local::now();
    let elapsed_ms = now.second() as u64 * 1000 + (now.nanosecond() / 1_000_000) as u64;
    let delay_ms = 60_000u64.saturating_sub(elapsed_ms).max(1) + 20;
    let weak = Rc::downgrade(part);
    part.minute.start(slint::TimerMode::SingleShot, Duration::from_millis(delay_ms), move || {
        if let Some(part) = weak.upgrade() {
            part.publish();
            arm(&part);
        }
    });
}

fn attach_face(window: &PanelWindow) -> (Rc<RefCell<fx::host::ClockFace>>, fx::host::HostHandle) {
    fx::host::attach_clock_face(
        window,
        |w, img| w.global::<crate::Clock>().set_face(img),
        |w| {
            let a = themes::active();
            Some((a.effects?, a.fx_palette, w.global::<crate::Clock>().get_face_size(), true))
        },
        |w| w.get_panel() == "clock",
    )
}

pub fn start() {
    let Some(window) = panels::window() else { return };
    let days = Rc::new(VecModel::default());
    let weekdays: Rc<VecModel<SharedString>> =
        Rc::new(VecModel::from((0..7).map(|i| SharedString::from(["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"][(FIRST_WEEKDAY + i) % 7])).collect::<Vec<_>>()));
    let face = themes::effects_can_draw().then(|| attach_face(&window));
    window.global::<crate::Clock>().set_has_face(themes::active().effects.is_some());
    let part = Rc::new(ClockPart {
        window,
        month: Cell::new(month_index(chrono::Local::now().date_naive())),
        days: days.clone(),
        face: face.as_ref().map(|(p, _)| p.clone()),
        _face_handle: face.map(|(_, t)| t),
        minute: slint::Timer::default(),
    });
    windows::publish("clock.lists", move |w| {
        crate::slint_set!(w.global::<crate::Clock>(),
            set_days => ModelRc::from(days.clone()), set_weekdays => ModelRc::from(weekdays.clone()),
            on_shift => |by| if let Some(c) = clock() { c.shift(by); },
            on_today => || if let Some(c) = clock() { c.back_to_today(); },
            on_open_calendar => || { launch::run("xdg-open", &["xdg-open".into(), settings::get().clock.calendar_url.clone()], None); panels::close(); },
        );
    });
    themes::on_change(|| {
        let Some(part) = clock() else { return };
        if let Some(face) = &part.face {
            let mut p = face.borrow_mut();
            p.effect = None;
            p.release();
        }
        part.window.global::<crate::Clock>().set_has_face(themes::active().effects.is_some());
    });
    publish_calendar(&settings::get());
    settings::on_change(publish_calendar);
    crate::power::session::on_resume(|| {
        if let Some(part) = clock() {
            part.publish();
            arm(&part);
        }
    });
    crate::core::ipc::register("clock", "", |_| {
        panels::toggle_on_focused("clock");
        "ok".to_string()
    });
    panels::register("clock", |shown| {
        let Some(part) = clock() else { return };
        if shown {
            part.back_to_today();
        } else if let Some(face) = &part.face {
            face.borrow_mut().pause();
        }
    });
    part.publish();
    arm(&part);
    CLOCK.set(Some(part));
    timers::start();
}

fn publish_calendar(s: &settings::Settings) {
    let has_calendar = !s.clock.calendar_url.is_empty() && launch::has_command("xdg-open");
    windows::publish("clock.calendar", move |w| w.global::<crate::Clock>().set_has_calendar(has_calendar));
}
