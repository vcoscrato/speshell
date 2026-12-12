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

type Face = fx::Picture<Option<Box<dyn fx::target::ClockEffect>>>;

struct ClockPart {
    /// The dropdown the panel shows in.
    window: PanelWindow,
    /// The month the panel shows, as year * 12 + month.
    month: Cell<i32>,
    days: Rc<VecModel<Day>>,
    /// The theme's face, made at the size of the dial once the panel shows it.
    face: Option<Rc<RefCell<Face>>>,
    _face_timer: Option<Rc<slint::Timer>>,
    minute: slint::Timer,
}

thread_local! {
    static CLOCK: RefCell<Option<Rc<ClockPart>>> = const { RefCell::new(None) };
}

fn clock() -> Option<Rc<ClockPart>> {
    CLOCK.with(|c| c.borrow().clone())
}

impl ClockPart {
    /// Publishes the time, and the panel's month and hands.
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
            let g = w.global::<crate::Clock>();
            g.set_time(time.clone());
            g.set_date(date.clone());
            g.set_long_date(long_date.clone());
            g.set_month(title.clone());
            g.set_showing_today(showing_today);
            g.set_hour_turn(hour_turn);
            g.set_minute_turn(minute_turn);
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

/// Sets the time at each minute's turn.
fn arm(part: &Rc<ClockPart>) {
    let secs = 60 - chrono::Local::now().timestamp() % 60;
    let weak = Rc::downgrade(part);
    part.minute.start(slint::TimerMode::SingleShot, Duration::from_millis(secs as u64 * 1000 + 20), move || {
        if let Some(part) = weak.upgrade() {
            part.publish();
            arm(&part);
        }
    });
}

/// The theme's face, drawn into the panel's window before each of its frames.
fn attach_face(window: &PanelWindow) -> (Rc<RefCell<Face>>, Rc<slint::Timer>) {
    let size = Rc::new(Cell::new(0.0));
    let picture = Rc::new(RefCell::new(fx::Picture::new(None, {
        let window = window.as_weak();
        move |image| {
            if let Some(w) = window.upgrade() {
                w.global::<crate::Clock>().set_face(image);
            }
        }
    })));
    let timer = fx::host::attach(
        window.window(),
        picture.clone(),
        {
            let window = window.as_weak();
            let size = size.clone();
            move |p| {
                let Some(window) = window.upgrade().filter(|w| w.get_panel() == "clock") else { return };
                // The face is made at the dial's size, and again if that changes.
                let want = window.global::<crate::Clock>().get_face_size();
                let active = themes::active();
                let Some(effects) = active.effects.filter(|_| want > 0.0) else { return };
                if p.effect.is_none() || size.get() != want {
                    size.set(want);
                    p.effect = Some(effects.clock_face(&active.fx_palette, 0.0, 0.0, want));
                }
                // The time, before the step, as ClockTime's binding gives it to the face.
                let now = chrono::Local::now();
                if let Some(face) = p.effect.as_mut() {
                    face.set_time(now.hour() as i32, now.minute() as i32, now.second() as i32);
                    // Power saver keeps it still.
                    face.set_running(fx::host::frame_rate().is_some());
                }
                // Drawn at the scale of the screen the panel shows on, its texture made as it
                // first shows.
                p.fit(want, want, window.window().scale_factor());
            }
        },
        |_| {},
        {
            let window = window.as_weak();
            move || {
                window.upgrade().is_some_and(|w| {
                    let showing = w.window().is_visible() && w.get_panel() == "clock";
                    if showing {
                        w.window().request_redraw();
                    }
                    showing
                })
            }
        },
    );
    {
        let picture = picture.clone();
        themes::add_report(move || picture.borrow().report(&format!("clock face {}px", size.get())));
    }
    (picture, timer)
}

pub fn start() {
    let Some(window) = panels::window() else { return };
    let days = Rc::new(VecModel::default());
    let weekdays: Rc<VecModel<SharedString>> =
        Rc::new(VecModel::from((0..7).map(|i| SharedString::from(["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"][(FIRST_WEEKDAY + i) % 7])).collect::<Vec<_>>()));
    // Where effects can draw, the face's host stays attached, idle while the theme has none.
    let face = themes::effects_can_draw().then(|| attach_face(&window));
    window.global::<crate::Clock>().set_has_face(themes::active().effects.is_some());
    let part = Rc::new(ClockPart {
        window,
        month: Cell::new(month_index(chrono::Local::now().date_naive())),
        days: days.clone(),
        face: face.as_ref().map(|(p, _)| p.clone()),
        _face_timer: face.map(|(_, t)| t),
        minute: slint::Timer::default(),
    });
    windows::publish("clock.lists", move |w| {
        let (days, weekdays) = (days.clone(), weekdays.clone());
        let g = w.global::<crate::Clock>();
        g.set_days(ModelRc::from(days));
        g.set_weekdays(ModelRc::from(weekdays));
        g.on_shift(|by| {
            if let Some(c) = clock() {
                c.shift(by)
            }
        });
        g.on_today(|| {
            if let Some(c) = clock() {
                c.back_to_today()
            }
        });
        g.on_open_calendar(|| {
            let url = settings::get().clock.calendar_url.clone();
            launch::run("xdg-open", &["xdg-open".to_string(), url], None);
            panels::close();
        });
    });
    // Another theme: the old face goes, and the new one's is made as the panel next shows.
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
    crate::core::ipc::register("clock", "", |_| {
        panels::toggle_on_focused("clock");
        "ok".to_string()
    });
    panels::register("clock", |shown| {
        let Some(part) = clock() else { return };
        if shown {
            part.back_to_today();
        } else if let Some(face) = &part.face {
            // Shown again, the face steps from then, not by the time it was hidden.
            face.borrow_mut().pause();
        }
    });
    part.publish();
    arm(&part);
    CLOCK.set(Some(part));
    timers::start();
}

/// The calendar button, with [Clock] calendarUrl set and something to open it.
fn publish_calendar(s: &settings::Settings) {
    let has_calendar = !s.clock.calendar_url.is_empty() && launch::has_command("xdg-open");
    windows::publish("clock.calendar", move |w| w.global::<crate::Clock>().set_has_calendar(has_calendar));
}
