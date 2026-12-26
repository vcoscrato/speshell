//! Whether the sun is up here, worked out from the date and the place, without asking anyone.
use std::f64::consts::TAU;

use chrono::{Local, NaiveTime, TimeZone};

/// Whether the sun is up, and when that changes, in seconds since 1970.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sun {
    pub up: bool,
    pub until: i64,
}

impl Sun {
    pub fn now() -> Sun {
        Sun::over(crate::weather::place().or_else(zone_city), Local::now().timestamp())
    }

    fn over(place: Option<(f64, f64)>, now: i64) -> Sun {
        match place {
            Some((latitude, longitude)) => Sun::at(now, latitude, longitude),
            None => Sun::by_the_clock(now),
        }
    }

    /// When the sun next rises, or sets; None where it won't in the next day or so.
    pub fn next(rises: bool) -> Option<i64> {
        let place = crate::weather::place().or_else(zone_city);
        let mut sun = Sun::over(place, Local::now().timestamp());
        for _ in 0..3 {
            let then = Sun::over(place, sun.until);
            if sun.up != rises && then.up == rises {
                return Some(sun.until);
            }
            sun = then;
        }
        None
    }

    /// By the sunrise equation, right to about a minute.
    fn at(now: i64, latitude: f64, longitude: f64) -> Sun {
        const DAY: f64 = 86_400.0;
        // Days since noon on 1 January 2000, Greenwich.
        let noon = |unix: i64| unix as f64 / DAY - 10_957.5;
        let unix = |days: f64| ((days + 10_957.5) * DAY).round() as i64;
        let today = (noon(now) + longitude / 360.0).round();
        // When the sun crosses the horizon about the noon of a day; None while it stays on one side.
        let crossings = |day: f64| {
            let mean = day - longitude / 360.0;
            let anomaly = (357.5291 + 0.985_600_28 * mean).to_radians();
            let center = 1.9148 * anomaly.sin() + 0.02 * (2.0 * anomaly).sin() + 0.0003 * (3.0 * anomaly).sin();
            // The perihelion drifts through the seasons, a third of a degree in twenty years.
            let ecliptic = anomaly + (center + 282.9372 + 0.000_047_08 * mean).to_radians();
            let transit = mean + 0.0053 * anomaly.sin() - 0.0069 * (2.0 * ecliptic).sin();
            let declination = (ecliptic.sin() * 23.4397_f64.to_radians().sin()).asin();
            let latitude = latitude.to_radians();
            // The sun's upper edge, through the air's bending.
            let half = ((-0.833_f64).to_radians().sin() - latitude.sin() * declination.sin()) / (latitude.cos() * declination.cos());
            if half.abs() < 1.0 { Ok((unix(transit - half.acos() / TAU), unix(transit + half.acos() / TAU))) } else { Err(half < 0.0) }
        };
        match crossings(today) {
            Ok((rise, _)) if now < rise => Sun { up: false, until: rise },
            Ok((_, set)) if now < set => Sun { up: true, until: set },
            Ok(_) => Sun { up: false, until: crossings(today + 1.0).map_or(now + 43_200, |(rise, _)| rise) },
            Err(up) => Sun { up, until: now + 43_200 },
        }
    }

    /// Seven to seven, where the place isn't known.
    fn by_the_clock(now: i64) -> Sun {
        let at = |days: i64, hour| {
            let day = Local.timestamp_opt(now, 0).single()?.date_naive() + chrono::Days::new(days as u64);
            Some(day.and_time(NaiveTime::from_hms_opt(hour, 0, 0)?).and_local_timezone(Local).earliest()?.timestamp())
        };
        let turns = [(at(0, 7), false), (at(0, 19), true), (at(1, 7), false)];
        let next = turns.into_iter().find_map(|(turn, up)| turn.filter(|t| now < *t).map(|until| Sun { up, until }));
        next.unwrap_or(Sun { up: true, until: now + 3600 })
    }
}

/// Where the time zone's city is, by the zone table glibc's data comes with.
fn zone_city() -> Option<(f64, f64)> {
    let zone = std::env::var("TZ").ok().filter(|z| z.contains('/')).or_else(|| {
        let link = std::fs::read_link("/etc/localtime").ok()?;
        Some(link.to_str()?.split_once("zoneinfo/")?.1.to_string())
    })?;
    let zone = zone.trim_start_matches(':');
    let table = std::fs::read_to_string("/usr/share/zoneinfo/zone.tab").ok()?;
    let fields = table.lines().filter(|l| !l.starts_with('#')).map(|l| l.split('\t').collect::<Vec<_>>());
    fields.into_iter().find(|f| f.get(2) == Some(&zone)).and_then(|f| coordinates(f[1]))
}

/// ISO 6709 degrees and minutes, such as -2332-04637, with seconds or without.
fn coordinates(text: &str) -> Option<(f64, f64)> {
    let split = text.rfind(['+', '-']).filter(|&i| i > 0)?;
    let angle = |part: &str, degrees: usize| {
        let (sign, digits) = (if part.starts_with('-') { -1.0 } else { 1.0 }, part.get(1..)?);
        let number = |range: std::ops::Range<usize>| digits.get(range).map_or(Some(0.0), |d| d.parse::<f64>().ok());
        Some(sign * (number(0..degrees)? + number(degrees..degrees + 2)? / 60.0 + number(degrees + 2..degrees + 4)? / 3600.0))
    };
    Some((angle(&text[..split], 2)?, angle(&text[split..], 3)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::DateTime;

    fn at(time: &str, place: &str) -> (bool, i64) {
        let now = DateTime::parse_from_rfc3339(time).unwrap().timestamp();
        let (latitude, longitude) = coordinates(place).unwrap();
        let sun = Sun::at(now, latitude, longitude);
        (sun.up, sun.until)
    }

    #[test]
    fn the_sun_rises_and_sets_when_the_almanac_says() {
        let near = |time: &str, place, up, turn: &str| {
            let (is_up, until) = at(time, place);
            let turn = DateTime::parse_from_rfc3339(turn).unwrap().timestamp();
            assert!(is_up == up && (until - turn).abs() <= 60, "{time} {place}: up={is_up}, {} s off", until - turn);
        };
        near("2026-12-22T12:00:00-03:00", "-2332-04637", true, "2026-12-22T18:52:48-03:00");
        near("2026-12-22T22:00:00-03:00", "-2332-04637", false, "2026-12-23T05:17:54-03:00");
        near("2026-06-21T03:00:00+01:00", "+513030-0000731", false, "2026-06-21T04:43:04+01:00");
        near("2026-06-21T12:00:00+01:00", "+513030-0000731", true, "2026-06-21T21:21:34+01:00");
        near("2026-03-20T09:00:00+13:00", "-3652+17446", true, "2026-03-20T19:33:00+13:00");
    }

    #[test]
    fn the_far_north_has_no_night_in_june_and_no_day_in_december() {
        assert!(at("2026-06-21T00:00:00Z", "+7800+01600").0);
        assert!(!at("2026-12-21T12:00:00Z", "+7800+01600").0);
    }
}
