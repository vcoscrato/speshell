//! What the made-up computer holds: its files, a day in its calendar, the sky outside, and answers to the
//! programs the shell runs.
use std::{fmt::Write as _, fs, path::Path};

use chrono::{Local, NaiveTime, TimeDelta, Timelike as _};
use serde_json::{Value, json};

/// Puts the site's files on the disk: the text of each, by path; those the browser fetches come empty.
pub fn fill(files: &str) {
    let files: Vec<(String, String)> = serde_json::from_str(files).expect("the files");
    for (path, text) in files {
        fs::write(path, text).expect("a file");
    }
    fs::write(Path::new(fs::HOME).join("calendar.ics"), calendar()).expect("a calendar");
}

/// Days from today, start and length in minutes, and what and where.
const EVENTS: [(i64, u32, u32, &str, &str); 13] = [
    (0, 9 * 60 + 30, 30, "Stand-up", "https://meet.google.com/abc-defg-hij"),
    (0, 13 * 60, 60, "Lunch with Ana", "Corner Café"),
    (0, 16 * 60, 45, "Design review", "https://zoom.us/j/5550100"),
    (0, 19 * 60, 90, "Climbing", "The Boulder Hall"),
    (1, 9 * 60 + 30, 30, "Stand-up", "https://meet.google.com/abc-defg-hij"),
    (1, 11 * 60, 60, "Dentist", "12 Mill Lane"),
    (2, 9 * 60 + 30, 30, "Stand-up", "https://meet.google.com/abc-defg-hij"),
    (2, 15 * 60, 60, "Planning", "https://meet.google.com/abc-defg-hij"),
    (4, 18 * 60 + 10, 120, "Train to the coast", "Platform 4"),
    (5, 10 * 60, 240, "Long walk", "Cliff path"),
    (8, 9 * 60 + 30, 30, "Stand-up", "https://meet.google.com/abc-defg-hij"),
    (9, 20 * 60, 150, "Concert", "Night Bus Home at the Old Mill"),
    (12, 14 * 60, 60, "Call the bank", ""),
];

/// The events, and a call that starts in a few minutes, for there to be one to join.
fn calendar() -> String {
    let now = Local::now().naive_local();
    let today = now.date();
    let mut out = String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Speshell//Site//EN\r\n");
    let mut add = |n: usize, start: chrono::NaiveDateTime, minutes: u32, what: &str, place: &str| {
        let time = |t: chrono::NaiveDateTime| t.format("%Y%m%dT%H%M%S").to_string();
        let end = start + TimeDelta::minutes(minutes.into());
        let _ = write!(
            out,
            "BEGIN:VEVENT\r\nUID:{n}@example.org\r\nDTSTAMP:20260101T000000Z\r\nDTSTART:{}\r\nDTEND:{}\r\nSUMMARY:{what}\r\nLOCATION:{place}\r\nEND:VEVENT\r\n",
            time(start),
            time(end)
        );
    };
    let soon = now + TimeDelta::minutes(4);
    // On the next five minutes, as calls are.
    let soon = soon - TimeDelta::minutes(i64::from(soon.minute() % 5)) + TimeDelta::minutes(5) - TimeDelta::seconds(i64::from(soon.second()));
    add(100, soon, 30, "Weekly catch-up", "https://meet.google.com/abc-defg-hij");
    for (n, (days, at, minutes, what, place)) in EVENTS.into_iter().enumerate() {
        let start = (today + TimeDelta::days(days)).and_time(NaiveTime::from_num_seconds_from_midnight_opt(at * 60, 0).expect("a time"));
        let clash = days == 0 && (start - soon).num_minutes().abs() < 60;
        if !clash {
            add(n, start, minutes, what, place);
        }
    }
    out + "END:VCALENDAR\r\n"
}

/// The forecast as Open-Meteo gives it: a mild day with rain in the evening.
fn weather() -> Value {
    const HOUR: i64 = 3600;
    let now = Local::now();
    let offset = i64::from(now.offset().local_minus_utc());
    let midnight = (now.timestamp() + offset).div_euclid(24 * HOUR) * 24 * HOUR - offset;
    let this = i64::from(now.hour());
    let degrees = |h: i64| 14.0 + 5.0 * ((h as f64 - 9.0) / 24.0 * std::f64::consts::TAU).sin();
    let up = |h: i64| i32::from((7..19).contains(&(h % 24)));
    let sky = |h: i64| match h % 24 {
        9..=12 | 21..=23 => 2,
        13..=16 => 3,
        17..=20 => 61,
        _ => 1,
    };
    let hours = |f: &dyn Fn(i64) -> Value| (this..this + 24).map(f).collect::<Vec<_>>();
    let day = |d: i64, h: i64| midnight + (d * 24 + h) * HOUR;
    let days = |f: &dyn Fn(i64) -> Value| (0..7).map(f).collect::<Vec<_>>();
    json!({
        "utc_offset_seconds": offset,
        "current": {
            "time": now.timestamp(),
            "temperature_2m": degrees(this),
            "apparent_temperature": degrees(this) - 1.2,
            "relative_humidity_2m": 64,
            "wind_speed_10m": 11.0,
            "weather_code": sky(this),
            "is_day": up(this),
        },
        "hourly": {
            "time": hours(&|h| day(0, h).into()),
            "temperature_2m": hours(&|h| degrees(h).into()),
            "weather_code": hours(&|h| sky(h).into()),
            "is_day": hours(&|h| up(h).into()),
            "precipitation_probability": hours(&|h| if sky(h) == 61 { 65 } else { 5 }.into()),
        },
        "daily": {
            "time": days(&|d| day(d, 0).into()),
            "temperature_2m_max": [19.0, 20.5, 22.0, 20.0, 17.0, 19.5, 21.0],
            "temperature_2m_min": [9.0, 9.5, 10.0, 11.0, 9.0, 8.0, 9.5],
            "weather_code": [61, 2, 0, 3, 80, 1, 0],
            "precipitation_probability_max": [65, 10, 0, 20, 70, 5, 0],
            "sunrise": days(&|d| day(d, 7).into()),
            "sunset": days(&|d| day(d, 19).into()),
        },
    })
}

/// What the programs here answer.
pub fn answer(program: &str, args: &[String]) -> Option<Vec<u8>> {
    match program {
        "curl" => {
            let url = args.last()?;
            let place = json!({ "results": [{ "latitude": 41.15, "longitude": -8.63, "name": "Porto", "admin1": "Porto" }] });
            Some(if url.contains("geocoding") { place } else { weather() }.to_string().into_bytes())
        }
        // Presses the paste shortcut of the app with the keyboard.
        "wtype" => {
            let text = crate::platform::clipboard::text().unwrap_or_default();
            crate::platform::host().paste(&crate::core::compositor::focused_output(), &text);
            Some(Vec::new())
        }
        _ => None,
    }
}
