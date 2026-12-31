//! Events from iCalendar text (RFC 5545), as Google, Outlook, Nextcloud and Fastmail publish it:
//! what happens between two days, with recurrences worked out in the zone each event names.
use std::collections::{HashMap, HashSet};

use jiff::{
    Timestamp, ToSpan, ZonedDateTime,
    civil::{Date, DateTime, Weekday},
    tz::TimeZone,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// Shared by calendar copies. A moved occurrence keeps its original start.
    pub occurrence: Option<(String, Timestamp)>,
    pub start: ZonedDateTime,
    pub end: ZonedDateTime,
    pub all_day: bool,
    pub title: String,
    pub place: String,
    /// The call to join, when it names one.
    pub link: Option<String>,
    /// Everyone else invited has declined.
    pub alone: bool,
}

impl Event {
    /// Whole days first, then by when it starts.
    pub fn order(&self) -> (Date, bool, Timestamp, &str) {
        (self.start.date(), !self.all_day, self.start.timestamp(), &self.title)
    }

    /// The last day it's on; one that ends as a day starts isn't on that day.
    pub fn last_day(&self) -> Date {
        if self.end > self.start { (&self.end - 1.nanosecond()).date() } else { self.start.date() }
    }
}

/// One `NAME;PARAM=VALUE:TEXT` line.
struct Line<'a> {
    name: String,
    params: Vec<(String, &'a str)>,
    value: &'a str,
}

fn parse_line(line: &str) -> Option<Line<'_>> {
    let mut quoted = false;
    let colon = line.char_indices().find(|&(_, c)| {
        quoted ^= c == '"';
        c == ':' && !quoted
    })?;
    let mut head = line[..colon.0].split(';');
    let name = head.next()?.to_ascii_uppercase();
    let params = head.filter_map(|p| p.split_once('=')).map(|(k, v)| (k.to_ascii_uppercase(), v.trim_matches('"'))).collect();
    Some(Line { name, params, value: &line[colon.0 + 1..] })
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(c) => out.push(c),
                None => {}
            },
            c => out.push(c),
        }
    }
    out
}

/// A day, or a moment in a zone.
#[derive(Clone, Debug)]
struct When {
    at: DateTime,
    zone: TimeZone,
    all_day: bool,
}

impl When {
    fn parse(line: &Line, local: &TimeZone) -> Option<Self> {
        let named = line.params.iter().find(|(k, _)| k == "TZID").map(|(_, v)| TimeZone::get(v).unwrap_or_else(|_| local.clone()));
        Self::read(line.value, named.unwrap_or_else(|| local.clone()))
    }

    fn read(text: &str, zone: TimeZone) -> Option<Self> {
        let text = text.trim();
        let (utc, digits) = text.strip_suffix('Z').map_or((false, text), |t| (true, t));
        let at = if digits.contains('T') { DateTime::strptime("%Y%m%dT%H%M%S", digits).ok()? } else { Date::strptime("%Y%m%d", digits).ok()?.at(0, 0, 0, 0) };
        Some(Self { at, zone: if utc { TimeZone::UTC } else { zone }, all_day: !digits.contains('T') })
    }

    fn on(&self, day: Date) -> Self {
        Self { at: day.to_datetime(self.at.time()), ..self.clone() }
    }

    fn moment(&self) -> Option<Timestamp> {
        self.zone.to_ambiguous_zoned_datetime(self.at).compatible().ok().map(|z| z.timestamp())
    }

    /// The same moment on the wall here. A whole day is that day wherever you are.
    fn here(&self, moment: Timestamp, local: &TimeZone) -> Option<ZonedDateTime> {
        if self.all_day { local.to_ambiguous_zoned_datetime(self.at).compatible().ok() } else { Some(moment.to_zoned_datetime(local.clone())) }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Every {
    Day,
    Week,
    Month,
    Year,
}

struct Rule {
    every: Every,
    interval: i64,
    count: Option<usize>,
    until: Option<When>,
    days: Vec<(i32, Weekday)>,
    month_days: Vec<i32>,
    months: Vec<i8>,
    picks: Vec<i32>,
    week_start: Weekday,
}

fn weekday(text: &str) -> Option<Weekday> {
    let names = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
    Weekday::from_monday_one_offset(names.iter().position(|n| *n == text)? as i8 + 1).ok()
}

impl Rule {
    fn parse(text: &str, zone: &TimeZone) -> Option<Self> {
        let parts: HashMap<String, &str> = text.trim().split(';').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.to_ascii_uppercase(), v)).collect();
        let list = |key: &str| parts.get(key).map_or(Vec::new(), |v| v.split(',').collect());
        let numbers = |key: &str| list(key).iter().filter_map(|n| n.parse().ok()).collect::<Vec<i32>>();
        // What it can't work out shows once, on its first day.
        if ["BYWEEKNO", "BYYEARDAY", "BYHOUR", "BYMINUTE", "BYSECOND"].iter().any(|k| parts.contains_key(*k)) {
            return None;
        }
        Some(Self {
            every: match *parts.get("FREQ")? {
                "DAILY" => Every::Day,
                "WEEKLY" => Every::Week,
                "MONTHLY" => Every::Month,
                "YEARLY" => Every::Year,
                _ => return None,
            },
            interval: parts.get("INTERVAL").and_then(|n| n.parse().ok()).filter(|n| (1..=1000).contains(n)).unwrap_or(1),
            count: parts.get("COUNT").and_then(|n| n.parse().ok()),
            until: parts.get("UNTIL").and_then(|t| When::read(t, zone.clone())),
            days: list("BYDAY")
                .iter()
                .filter_map(|d| {
                    let (nth, name) = d.split_at_checked(d.len().checked_sub(2)?)?;
                    Some((if nth.is_empty() { 0 } else { nth.parse().ok()? }, weekday(name)?))
                })
                .collect(),
            month_days: numbers("BYMONTHDAY"),
            months: numbers("BYMONTH").into_iter().map(|m| m as i8).collect(),
            picks: numbers("BYSETPOS"),
            week_start: parts.get("WKST").and_then(|d| weekday(d)).unwrap_or(Weekday::Monday),
        })
    }

    /// The days of `from..=to` its weekdays name, counting any "second" or "last" within them.
    fn weekdays(&self, from: Date, to: Date) -> Vec<Date> {
        let all: Vec<Date> = from.series(1.day()).take_while(|d| *d <= to).collect();
        self.days
            .iter()
            .flat_map(|&(nth, day)| {
                let of: Vec<Date> = all.iter().copied().filter(|d| d.weekday() == day).collect();
                match nth {
                    0 => of,
                    n if n > 0 => of.get(n as usize - 1).copied().into_iter().collect(),
                    n => of.len().checked_sub(n.unsigned_abs() as usize).map(|i| of[i]).into_iter().collect(),
                }
            })
            .collect()
    }

    fn in_month(&self, first: Date, start: Date) -> Vec<Date> {
        let last = first.last_of_month();
        if self.month_days.is_empty() {
            return if self.days.is_empty() { Date::new(first.year(), first.month(), start.day()).into_iter().collect() } else { self.weekdays(first, last) };
        }
        let day = |n: i32| if n < 0 { last.day() as i32 + 1 + n } else { n };
        let days = self.month_days.iter().filter_map(|&n| Date::new(first.year(), first.month(), i8::try_from(day(n)).ok()?).ok());
        days.filter(|d| self.days.is_empty() || self.days.iter().any(|(_, w)| *w == d.weekday())).collect()
    }

    /// The days of its `n`th period, in order.
    fn period(&self, start: Date, n: i64) -> Option<Vec<Date>> {
        let step = n * self.interval;
        let mut days = match self.every {
            Every::Day => {
                let day = start.checked_add(step.days()).ok()?;
                let fits = (self.days.is_empty() || self.days.iter().any(|(_, w)| *w == day.weekday()))
                    && (self.month_days.is_empty()
                        || self.month_days.iter().any(|&m| m == day.day() as i32 || m == day.day() as i32 - day.days_in_month() as i32 - 1));
                if fits { vec![day] } else { vec![] }
            }
            Every::Week => {
                let first = start.checked_sub((start.weekday().since(self.week_start) as i64).days()).ok()?.checked_add(step.weeks()).ok()?;
                if self.days.is_empty() {
                    vec![first.checked_add((start.weekday().since(self.week_start) as i64).days()).ok()?]
                } else {
                    self.weekdays(first, first.checked_add(6.days()).ok()?)
                }
            }
            Every::Month => self.in_month(start.first_of_month().checked_add(step.months()).ok()?, start),
            Every::Year => {
                let year = i16::try_from(start.year() as i64 + step).ok()?;
                if self.months.is_empty() && self.month_days.is_empty() && !self.days.is_empty() {
                    self.weekdays(Date::new(year, 1, 1).ok()?, Date::new(year, 12, 31).ok()?)
                } else {
                    let own = [start.month()];
                    let months: Vec<i8> = if !self.months.is_empty() {
                        self.months.clone()
                    } else if self.month_days.is_empty() {
                        own.to_vec()
                    } else {
                        (1..=12).collect()
                    };
                    months.iter().filter_map(|&m| Date::new(year, m, 1).ok()).flat_map(|first| self.in_month(first, start)).collect()
                }
            }
        };
        days.retain(|d| self.months.is_empty() || self.months.contains(&d.month()));
        days.sort();
        days.dedup();
        if !self.picks.is_empty() {
            let at = |p: i32| if p > 0 { p as usize - 1 } else { days.len().wrapping_sub(p.unsigned_abs() as usize) };
            let mut picked: Vec<Date> = self.picks.iter().filter_map(|&p| days.get(at(p)).copied()).collect();
            picked.sort();
            picked.dedup();
            days = picked;
        }
        Some(days)
    }

    /// The days it falls on up to `last`, from its first.
    fn dates(&self, start: &When, last: Date) -> Vec<Date> {
        let first = start.at.date();
        let until = self.until.as_ref().and_then(|u| {
            if u.all_day { u.at.date().tomorrow().ok()?.to_zoned_datetime(start.zone.clone()).ok().map(|z| z.timestamp() - 1.second()) } else { u.moment() }
        });
        let mut out = Vec::new();
        for n in 0..50_000 {
            let Some(days) = self.period(first, n) else { break };
            for day in days.into_iter().filter(|d| *d >= first) {
                if day > last || self.count.is_some_and(|c| out.len() >= c) || until.is_some_and(|u| start.on(day).moment().is_none_or(|t| t > u)) {
                    return out;
                }
                out.push(day);
            }
            // A period without any days still has to end the search.
            let reached = match self.every {
                Every::Day => first.checked_add((n * self.interval).days()),
                Every::Week => first.checked_add(((n - 1) * self.interval).weeks()),
                Every::Month => first.checked_add(((n - 1) * self.interval).months()),
                Every::Year => first.checked_add(((n - 1) * self.interval).years()),
            };
            if reached.is_err() || reached.is_ok_and(|d| d > last) {
                break;
            }
        }
        out
    }
}

/// An address of a call in `text`, at a service that has them.
fn call(text: &str) -> Option<String> {
    const CALLS: [(&str, &str); 9] = [
        ("meet.google.com", ""),
        ("zoom.us", "j/"),
        ("zoom.us", "my/"),
        ("teams.microsoft.com", "l/meetup-join"),
        ("teams.microsoft.com", "meet/"),
        ("teams.live.com", "meet"),
        ("meet.jit.si", ""),
        ("whereby.com", ""),
        ("webex.com", ""),
    ];
    let joins = |address: &str| {
        let Some((host, path)) = address.strip_prefix("https://").and_then(|a| a.split_once('/')) else { return false };
        let of = |service: &str| host.strip_suffix(service).is_some_and(|sub| sub.is_empty() || sub.ends_with('.'));
        CALLS.iter().any(|(service, start)| of(service) && !path.is_empty() && path.starts_with(start))
    };
    let mut words = text.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '(' | ')'));
    words.find(|w| joins(w)).map(|w| w.trim_end_matches(['.', ',']).to_owned())
}

#[derive(Default)]
struct Raw {
    uid: String,
    start: Option<When>,
    end: Option<When>,
    duration: Option<jiff::Span>,
    rule: Option<String>,
    extra: Vec<When>,
    except: Vec<When>,
    /// The occurrence it stands in for.
    instead: Option<When>,
    cancelled: bool,
    title: String,
    place: String,
    link: Option<String>,
    /// Whether I declined, and how many others were asked and declined.
    declined: bool,
    others: (usize, usize),
}

fn read(text: &str, me: &str, local: &TimeZone) -> Vec<Raw> {
    // A line goes on where the next one starts with a space.
    let text = text.replace("\r\n", "\n").replace("\n ", "").replace("\n\t", "");
    let (mut out, mut open, mut nested) = (Vec::new(), None::<Raw>, 0);
    for line in text.lines().filter_map(parse_line) {
        match (line.name.as_str(), line.value.trim()) {
            ("BEGIN", "VEVENT") => (open, nested) = (Some(Raw::default()), 0),
            ("END", "VEVENT") => out.extend(open.take()),
            ("BEGIN", _) => nested += 1,
            ("END", _) => nested -= 1,
            // An alarm inside an event has a description and times of its own.
            _ if nested > 0 => {}
            (name, value) => {
                let Some(e) = &mut open else { continue };
                let times = || value.split(',').filter_map(|v| When::parse(&Line { name: String::new(), params: line.params.clone(), value: v }, local));
                match name {
                    "UID" => e.uid = value.into(),
                    "DTSTART" => e.start = When::parse(&line, local),
                    "DTEND" => e.end = When::parse(&line, local),
                    "DURATION" => e.duration = value.parse::<jiff::Span>().ok().filter(|s| s.is_positive()),
                    "RRULE" => e.rule = Some(value.into()),
                    "RDATE" => e.extra.extend(times()),
                    "EXDATE" => e.except.extend(times()),
                    "RECURRENCE-ID" => e.instead = When::parse(&line, local),
                    "ATTENDEE" => {
                        let param = |name| line.params.iter().find(|(k, _)| k == name).map_or("", |(_, v)| *v);
                        let declined = param("PARTSTAT").eq_ignore_ascii_case("DECLINED");
                        if !me.is_empty() && value.to_ascii_lowercase().trim_start_matches("mailto:") == me {
                            e.declined = declined;
                        } else if !matches!(param("CUTYPE"), "RESOURCE" | "ROOM") {
                            e.others.0 += 1;
                            e.others.1 += usize::from(declined);
                        }
                    }
                    "STATUS" => e.cancelled = value.eq_ignore_ascii_case("CANCELLED"),
                    "SUMMARY" => e.title = unescape(value),
                    "LOCATION" => e.place = unescape(value),
                    "X-GOOGLE-CONFERENCE" | "X-MICROSOFT-SKYPETEAMSMEETINGURL" if value.starts_with("https://") => e.link = Some(value.into()),
                    "DESCRIPTION" | "URL" if e.link.is_none() => e.link = call(&unescape(value)),
                    _ => {}
                }
            }
        }
    }
    out
}

/// What happens from `from` through `to` as the clocks of `local` have it, in order, without
/// what `me`, an email address, declined.
pub fn events(text: &str, me: &str, from: Date, to: Date, local: &TimeZone) -> Vec<Event> {
    let raws = read(text, me, local);
    let replaced: HashSet<(&str, Timestamp)> = raws.iter().filter_map(|r| Some((r.uid.as_str(), r.instead.as_ref()?.moment()?))).collect();
    let latest = to.saturating_add(2.days());
    let mut out = Vec::new();
    for raw in raws.iter().filter(|r| !r.cancelled && !r.declined) {
        let Some(start) = &raw.start else { continue };
        // All-day events follow calendar days, even over a clock change.
        let length = raw
            .end
            .as_ref()
            .and_then(|end| {
                if start.all_day {
                    start.at.date().until(end.at.date()).ok().map(|s| s.get_days().max(1).days())
                } else {
                    Some(end.moment()?.duration_since(start.moment()?).as_secs().seconds())
                }
            })
            .or(raw.duration)
            .unwrap_or_else(|| if start.all_day { 1.day() } else { jiff::Span::new() });
        let mut starts = vec![start.clone()];
        if let Some(rule) = raw.rule.as_ref().filter(|_| raw.instead.is_none()).and_then(|r| Rule::parse(r, &start.zone)) {
            // A zone ahead of this one may be a day on.
            starts = rule.dates(start, to.saturating_add(1.day())).into_iter().map(|d| start.on(d)).collect();
        }
        starts.extend(raw.extra.iter().cloned());
        let span = length.total((jiff::Unit::Day, jiff::SpanRelativeTo::days_are_24_hours())).ok();
        let earliest = span.and_then(|d| from.checked_sub(jiff::Span::new().try_days(d.max(0.0).ceil() as i64 + 3).ok()?).ok());
        starts.retain(|at| earliest.is_none_or(|e| at.at.date() >= e) && at.at.date() <= latest);
        if starts.is_empty() {
            continue;
        }
        let except: HashSet<Timestamp> = raw.except.iter().filter_map(When::moment).collect();
        let instead_moment = raw.instead.as_ref().and_then(When::moment);
        let title = if raw.title.trim().is_empty() { "Untitled".into() } else { raw.title.trim().to_owned() };
        let link = raw.link.clone().or_else(|| call(&raw.place));
        let alone = raw.others.0 > 0 && raw.others.0 == raw.others.1;
        let place = raw.place.lines().next().unwrap_or("").trim();
        // The call's address says nothing its button doesn't.
        let place = if link.is_some() && place.starts_with("https://") { "" } else { place }.to_owned();
        for at in starts {
            let Some(moment) = at.moment() else { continue };
            if except.contains(&moment) || raw.instead.is_none() && replaced.contains(&(raw.uid.as_str(), moment)) {
                continue;
            }
            let Some(begin) = at.here(moment, local) else { continue };
            let end = begin.checked_add(length).unwrap_or_else(|_| begin.clone());
            let occurrence = (!raw.uid.is_empty()).then(|| (raw.uid.clone(), instead_moment.unwrap_or(moment)));
            let event = Event { occurrence, start: begin, end, all_day: at.all_day, title: title.clone(), place: place.clone(), link: link.clone(), alone };
            if event.start.date() <= to && from <= event.last_day() {
                out.push(event);
            }
        }
    }
    out.sort_by(|a, b| a.order().cmp(&b.order()));
    out
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn week_of(body: &str) -> Vec<String> {
        let text = format!("BEGIN:VCALENDAR\r\n{}\r\nEND:VCALENDAR\r\n", body.trim().replace('\n', "\r\n"));
        let events = events(&text, "me@example.org", date(2026, 3, 2), date(2026, 3, 15), &TimeZone::get("America/Sao_Paulo").unwrap());
        events.iter().map(|e| format!("{} {}{}", e.start.strftime("%-d %H:%M"), e.title, if e.link.is_some() { " (call)" } else { "" })).collect()
    }

    #[test]
    fn durations_keep_seconds_and_whole_days_across_dst() {
        let body = "BEGIN:VEVENT\nDTSTART;VALUE=DATE:20260307\nDURATION:P3D\nEND:VEVENT\n\
                    BEGIN:VEVENT\nDTSTART:20260307T130000\nDURATION:PT90S\nEND:VEVENT\n\
                    BEGIN:VEVENT\nDTSTART:20260307T140000\nDURATION:P7304484D\nEND:VEVENT";
        let list = events(body, "", date(2026, 3, 7), date(2026, 3, 10), &TimeZone::get("America/New_York").unwrap());
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].last_day(), date(2026, 3, 9));
        assert_eq!(list[0].end.hour(), 0);
        assert_eq!(list[1].end.strftime("%H:%M:%S").to_string(), "13:01:30");
    }

    /// Weekly in New York, whose clocks change on 8 March: a day is called off, another moved.
    #[test]
    fn a_series_keeps_its_own_clock_and_changes() {
        let series = "BEGIN:VEVENT\nUID:a\nSUMMARY:Reading\\, group\nDTSTART;TZID=America/New_York:20260105T100000\nDTEND;TZID=America/New_York:20260105T110000\n\
            RRULE:FREQ=WEEKLY;BYDAY=MO,WE,FR\nEXDATE;TZID=America/New_York:20260304T100000\nEND:VEVENT\n\
            BEGIN:VEVENT\nUID:a\nSUMMARY:Reading group, later\nRECURRENCE-ID;TZID=America/New_York:20260309T100000\n\
            DTSTART;TZID=America/New_York:20260309T150000\nDTEND;TZID=America/New_York:20260309T160000\nX-GOOGLE-CONFERENCE:https://meet.goo\n gle.com/abc\nEND:VEVENT";
        assert_eq!(
            week_of(series),
            ["2 12:00 Reading, group", "6 12:00 Reading, group", "9 16:00 Reading group, later (call)", "11 11:00 Reading, group", "13 11:00 Reading, group"]
        );
    }

    /// Anyone can send an invitation, so only a web address of a call is offered.
    #[test]
    fn only_a_call_can_be_joined() {
        let with = |line: &str| week_of(&format!("BEGIN:VEVENT\nUID:a\nSUMMARY:Talk\nDTSTART:20260303T130000Z\nDURATION:PT30M\n{line}\nEND:VEVENT"));
        for call in
            ["X-GOOGLE-CONFERENCE:https://meet.google.com/abc", "DESCRIPTION:Join\\nhttps://us02web.zoom.us/j/123?pwd=x.", "LOCATION:https://meet.jit.si/talk"]
        {
            assert_eq!(with(call), ["3 10:00 Talk (call)"], "{call}");
        }
        for other in [
            "X-GOOGLE-CONFERENCE:file:///etc/passwd",
            "DESCRIPTION:https://example.org/meet.google.com/abc",
            "DESCRIPTION:https://notzoom.us/j/1",
            "URL:https://example.org",
        ] {
            assert_eq!(with(other), ["3 10:00 Talk"], "{other}");
        }
    }

    #[test]
    fn what_i_declined_stays_away() {
        let invited = |answer: &str| {
            format!(
                "BEGIN:VEVENT\nUID:{answer}\nSUMMARY:{answer}\nDTSTART:20260303T130000Z\nDURATION:PT30M\n\
                ATTENDEE;PARTSTAT={answer}:mailto:Me@example.org\nATTENDEE;PARTSTAT=ACCEPTED:mailto:them@example.org\nEND:VEVENT\n"
            )
        };
        assert_eq!(week_of(&(invited("ACCEPTED") + &invited("DECLINED"))), ["3 10:00 ACCEPTED"]);
    }
}
