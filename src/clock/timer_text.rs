//! What someone types for a timer: a length or a time of day, and a name before or after it.

use jiff::{ZonedDateTime, civil::Date};

use super::timers::LONGEST_SECS;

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

/// When a time of day next comes.
fn next_at(now: &ZonedDateTime, hours: i8, minutes: i8) -> Option<ZonedDateTime> {
    let on = |day: Date| {
        let at = now.time_zone().to_ambiguous_zoned_datetime(day.at(hours, minutes, 0, 0));
        // One that comes twice, as clocks go back, may have its second still ahead. One they skip is moved on.
        [at.clone().compatible(), at.later()].into_iter().flatten().find(|at| at > now)
    };
    on(now.date()).or_else(|| on(now.date().tomorrow().ok()?))
}

fn parse_at_clause(words: &[&str], now: &ZonedDateTime) -> Option<(u64, String)> {
    for i in 0..words.len().saturating_sub(1) {
        if !words[i].eq_ignore_ascii_case("at") && !words[i].eq_ignore_ascii_case("until") {
            continue;
        }
        let spec = words[i + 1];
        let (hs, ms) = spec.find([':', 'h', 'H', '.']).map_or((spec, None), |p| (&spec[..p], Some(&spec[p + 1..])));
        if !(1..=2).contains(&hs.len()) || !hs.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let hours: i8 = hs.parse().ok()?;
        let minutes: i8 = match ms {
            Some(m) if m.len() == 2 && m.bytes().all(|b| b.is_ascii_digit()) => m.parse().ok()?,
            Some(_) => continue,
            None => 0,
        };
        if hours >= 24 || minutes >= 60 {
            continue;
        }
        let target = next_at(now, hours, minutes)?;
        let name = words.iter().enumerate().filter(|&(idx, _)| idx != i && idx != i + 1).map(|(_, w)| *w).collect::<Vec<_>>().join(" ");
        return Some(((target.duration_since(now).as_secs().max(1) as u64).min(LONGEST_SECS), name));
    }
    None
}

/// Parses `"10 pasta"`, `"tea 4m"`, `"bread at 21:30"`, or `"at 7"` -> `(seconds, name)`.
pub(super) fn parse_timer(text: &str, now: &ZonedDateTime) -> (u64, String) {
    let words: Vec<_> = text.split_whitespace().collect();
    if let Some(at) = parse_at_clause(&words, now) {
        return at;
    }
    const MAX_WORDS: usize = 6;
    let mut bare = None;
    for count in (1..=words.len().min(MAX_WORDS)).rev() {
        let (lead, after) = words.split_at(count);
        let (before, trail) = words.split_at(words.len() - count);
        for (duration, name) in [(lead, after), (trail, before)] {
            let text = duration.join(" ");
            let seconds = parse_duration(&text);
            if seconds > 0 {
                // A name can start with a number, as in "2 eggs 10m".
                if text.bytes().any(|b| b.is_ascii_alphabetic()) {
                    return (seconds, name.join(" "));
                }
                bare.get_or_insert((seconds, name));
            }
        }
    }
    let (seconds, name) = bare.unwrap_or((0, &words));
    (seconds, name.join(" "))
}

/// The seconds and the name of the timer a search asks for: one that begins with a length and its unit, or says "timer".
pub(super) fn asked(query: &str) -> Option<(u64, String)> {
    let mut words: Vec<&str> = query.split_whitespace().collect();
    let all = words.len();
    words.retain(|w| !w.eq_ignore_ascii_case("timer"));
    let has_unit = |at: usize| words.get(at).is_some_and(|w| parse_duration(w) > 0 && w.contains(|c: char| c.is_ascii_alphabetic()));
    let has_length = || has_unit(0) || words.len() > 1 && parse_duration(&words[..2].join(" ")) > 0 && !words[1].starts_with(|c: char| c.is_ascii_digit());
    if words.len() == all && !has_length() {
        return None;
    }
    Some(parse_timer(&words.join(" "), &super::now())).filter(|(seconds, _)| *seconds > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(time: &str) -> ZonedDateTime {
        time.parse().unwrap()
    }

    #[test]
    fn a_time_of_day_is_the_next_one_across_a_change_of_the_clocks() {
        let next = |now: &str, hours| next_at(&at(now), hours, 30).unwrap();
        // Lisbon goes from 1:00 to 2:00 on 29 March, and from 2:00 back to 1:00 on 25 October.
        assert_eq!(next("2026-03-29T00:10[Europe/Lisbon]", 1), at("2026-03-29T02:30[Europe/Lisbon]"));
        assert_eq!(next("2026-10-25T00:10[Europe/Lisbon]", 1), at("2026-10-25T01:30+01:00[Europe/Lisbon]"));
        assert_eq!(next("2026-10-25T01:40+01:00[Europe/Lisbon]", 1), at("2026-10-25T01:30+00:00[Europe/Lisbon]"));
        assert_eq!(next("2026-10-25T01:40+00:00[Europe/Lisbon]", 1), at("2026-10-26T01:30[Europe/Lisbon]"));
    }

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
        let now = &at("2026-12-09T20:00[America/Sao_Paulo]");
        assert_eq!(parse_timer("10 pasta", now), (600, "pasta".into()));
        assert_eq!(parse_timer("2 eggs 10m", now), (600, "2 eggs".into()));
        assert_eq!(parse_timer("10m eggs 2", now), (600, "eggs 2".into()));
        assert_eq!(parse_timer("tea 4m", now), (240, "tea".into()));
        assert_eq!(parse_timer("1h30", now), (5400, "".into()));
        assert_eq!(parse_timer("bread at 21:30", now), (5400, "bread".into()));
        assert_eq!(parse_timer("until 19:30", now), (23 * 3600 + 1800, "".into()));
        assert_eq!(parse_timer("meeting until 20h15", now), (900, "meeting".into()));
        assert_eq!(parse_timer("no length here", now), (0, "no length here".into()));
    }

    #[test]
    fn finds_full_duration_at_either_end_of_a_long_name() {
        let now = &ZonedDateTime::now();
        let name = "morning walk ".repeat(5_000);
        for input in [format!("1 h 2 min 3 s {name}"), format!("{name} 1 h 2 min 3 s")] {
            let (seconds, label) = parse_timer(&input, now);
            assert_eq!(seconds, 3723);
            assert_eq!(label, name.trim_end());
        }
        assert_eq!(parse_timer("   ", now), (0, String::new()));
    }

    #[test]
    fn a_search_asks_for_a_timer_only_by_a_length_or_its_name() {
        assert_eq!(asked("25 min tea"), Some((1500, "tea".into())));
        assert_eq!(asked("1h30"), Some((5400, String::new())));
        assert_eq!(asked("timer 20"), Some((1200, String::new())));
        assert_eq!(asked("5 minute timer"), Some((300, String::new())));
        for other in ["7zip", "3 days", "2048", "tea", "timer", "timers 5", "10 downing street"] {
            assert_eq!(asked(other), None, "{other}");
        }
    }
}
