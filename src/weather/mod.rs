//! Weather from Open-Meteo (with ipinfo.io IP geolocation when `[Weather] location` is
//! empty, or Open-Meteo geocoding otherwise). Fetches run `curl`, awaited on the loop (no TLS
//! crate, no polling).

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use chrono::{DateTime, FixedOffset, NaiveDate};
use serde::Deserialize;
use slint::{ModelRc, SharedString, VecModel};

use crate::bar::panels;
use crate::core::{self, Task, ipc, launch, settings, windows};
use crate::{WeatherDay, WeatherHour};

const REFRESH_INTERVAL: Duration = Duration::from_secs(30 * 60);
const RETRY_INTERVAL: Duration = Duration::from_secs(2 * 60);
const STALE_AFTER: Duration = Duration::from_secs(15 * 60);
const EXPIRE_AFTER: Duration = Duration::from_secs(24 * 3600);
const FETCH_TIMEOUT: Duration = Duration::from_secs(22);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Phase {
    #[default]
    Idle,
    Loading,
    Ready,
    Offline,
    Unknown,
}

impl Phase {
    fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "",
            Self::Loading => "loading",
            Self::Ready => "ready",
            Self::Offline => "offline",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Spot {
    latitude: f64,
    longitude: f64,
    place: String,
}

struct Current {
    temperature: f64,
    apparent: f64,
    humidity: f64,
    wind: f64,
    condition: &'static str,
    icon: &'static str,
}
struct HourEntry {
    timestamp: i64,
    temperature: f64,
    icon: &'static str,
    rain: f64,
}
struct DayEntry {
    date: NaiveDate,
    ends_at: i64,
    high: f64,
    low: f64,
    icon: &'static str,
    rain: f64,
    sunrise: i64,
    sunset: i64,
}
struct Forecast {
    place: String,
    utc_offset: i32,
    current: Current,
    hours: Vec<HourEntry>,
    days: Vec<DayEntry>,
}

#[derive(Default)]
struct State {
    enabled: bool,
    location: String,
    imperial: bool,
    phase: Phase,
    fetching: bool,
    request_id: u64,
    fetch: Option<Task>,
    spot: Option<Spot>,
    forecast: Option<Forecast>,
    fetched_at: Option<SystemTime>,
    refresh_timer: slint::Timer,
    retry_timer: slint::Timer,
    panel_timer: slint::Timer,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static HOURS_MODEL: Rc<VecModel<WeatherHour>> = Rc::new(VecModel::default());
    static DAYS_MODEL: Rc<VecModel<WeatherDay>> = Rc::new(VecModel::default());
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn is_us_locale(locale: &str) -> bool {
    locale.split(['.', '@']).next().unwrap_or("").split('_').nth(1).is_some_and(|t| t.eq_ignore_ascii_case("US"))
}

fn detect_imperial() -> bool {
    ["LC_ALL", "LC_MEASUREMENT", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).is_some_and(|v| is_us_locale(&v))
}

fn wmo(code: i64, day: bool) -> (&'static str, &'static str) {
    let clear = if day { "weather-clear" } else { "weather-night" };
    let partly = if day { "weather-partly" } else { "weather-partly-night" };
    match code {
        0 => ("Clear", clear),
        1 => ("Mainly clear", partly),
        2 => ("Partly cloudy", partly),
        3 => ("Overcast", "weather-cloudy"),
        45 => ("Fog", "weather-fog"),
        48 => ("Freezing fog", "weather-fog"),
        51 => ("Light drizzle", "weather-rain"),
        53 => ("Drizzle", "weather-rain"),
        55 => ("Heavy drizzle", "weather-rain"),
        56 | 57 => ("Freezing drizzle", "weather-rain"),
        61 => ("Light rain", "weather-rain"),
        63 => ("Rain", "weather-rain"),
        65 => ("Heavy rain", "weather-rain"),
        66 | 67 => ("Freezing rain", "weather-rain"),
        71 => ("Light snow", "weather-snow"),
        73 => ("Snow", "weather-snow"),
        75 => ("Heavy snow", "weather-snow"),
        77 => ("Snow grains", "weather-snow"),
        80 => ("Light showers", "weather-rain"),
        81 => ("Showers", "weather-rain"),
        82 => ("Heavy showers", "weather-rain"),
        85 => ("Snow showers", "weather-snow"),
        86 => ("Heavy snow showers", "weather-snow"),
        95 => ("Thunderstorm", "weather-storm"),
        96 | 99 => ("Thunderstorm with hail", "weather-storm"),
        _ => ("Unknown", "weather-cloudy"),
    }
}

fn temp(v: f64) -> String {
    format!("{}°", v.round() as i64)
}

fn encode_query(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn join_place(a: Option<&str>, b: Option<&str>) -> String {
    [a, b].into_iter().flatten().map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
}

#[derive(Deserialize)]
struct IpInfo {
    loc: String,
    city: Option<String>,
    region: Option<String>,
}

#[derive(Deserialize)]
struct GeocodeReply {
    #[serde(default)]
    error: bool,
    results: Option<Vec<GeocodeHit>>,
}

#[derive(Deserialize)]
struct GeocodeHit {
    latitude: f64,
    longitude: f64,
    name: Option<String>,
    admin1: Option<String>,
}

#[derive(Deserialize)]
struct ForecastReply {
    #[serde(default)]
    utc_offset_seconds: i64,
    current: CurrentReply,
    hourly: HourlyReply,
    daily: DailyReply,
}

#[derive(Deserialize)]
struct CurrentReply {
    temperature_2m: f64,
    apparent_temperature: f64,
    relative_humidity_2m: f64,
    wind_speed_10m: f64,
    weather_code: i64,
    #[serde(default = "one")]
    is_day: i64,
}

#[derive(Deserialize)]
struct HourlyReply {
    time: Vec<i64>,
    temperature_2m: Vec<f64>,
    weather_code: Vec<i64>,
    is_day: Vec<i64>,
    #[serde(default)]
    precipitation_probability: Vec<Option<f64>>,
}

#[derive(Deserialize)]
struct DailyReply {
    time: Vec<i64>,
    temperature_2m_max: Vec<f64>,
    temperature_2m_min: Vec<f64>,
    weather_code: Vec<i64>,
    #[serde(default)]
    precipitation_probability_max: Vec<Option<f64>>,
    sunrise: Vec<i64>,
    sunset: Vec<i64>,
}

fn one() -> i64 {
    1
}

fn parse_ipinfo(bytes: &[u8]) -> Option<Spot> {
    let body: IpInfo = serde_json::from_slice(bytes).ok()?;
    let (lat_s, lon_s) = body.loc.split_once(',')?;
    let latitude = lat_s.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
    let longitude = lon_s.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
    Some(Spot { latitude, longitude, place: join_place(body.city.as_deref(), body.region.as_deref()) })
}

fn parse_geocode(bytes: &[u8]) -> Result<Spot, Phase> {
    let body: GeocodeReply = serde_json::from_slice(bytes).map_err(|_| Phase::Offline)?;
    if body.error {
        return Err(Phase::Offline);
    }
    let Some(f) = body.results.and_then(|r| r.into_iter().next()) else { return Err(Phase::Unknown) };
    if !f.latitude.is_finite() || !f.longitude.is_finite() {
        return Err(Phase::Offline);
    }
    Ok(Spot { latitude: f.latitude, longitude: f.longitude, place: join_place(f.name.as_deref(), f.admin1.as_deref()) })
}

fn parse_forecast(bytes: &[u8], place: String) -> Option<Forecast> {
    let r: ForecastReply = serde_json::from_slice(bytes).ok()?;
    let offset = r.utc_offset_seconds;
    let (condition, icon) = wmo(r.current.weather_code, r.current.is_day == 1);
    let current = Current {
        temperature: r.current.temperature_2m,
        apparent: r.current.apparent_temperature,
        humidity: r.current.relative_humidity_2m,
        wind: r.current.wind_speed_10m,
        condition,
        icon,
    };
    let h_len = r.hourly.time.len().min(r.hourly.temperature_2m.len()).min(r.hourly.weather_code.len());
    let hours = (0..h_len)
        .map(|i| HourEntry {
            timestamp: r.hourly.time[i],
            temperature: r.hourly.temperature_2m[i],
            icon: wmo(r.hourly.weather_code[i], r.hourly.is_day.get(i).copied().unwrap_or(1) == 1).1,
            rain: r.hourly.precipitation_probability.get(i).and_then(|v| *v).unwrap_or(0.0),
        })
        .collect();
    let d_len = r.daily.time.len().min(r.daily.temperature_2m_max.len()).min(r.daily.temperature_2m_min.len()).min(r.daily.weather_code.len());
    let days = (0..d_len)
        .filter_map(|i| {
            let ts = r.daily.time[i];
            Some(DayEntry {
                date: DateTime::from_timestamp(ts + offset, 0)?.date_naive(),
                ends_at: ts + 86_400,
                high: r.daily.temperature_2m_max[i],
                low: r.daily.temperature_2m_min[i],
                icon: wmo(r.daily.weather_code[i], true).1,
                rain: r.daily.precipitation_probability_max.get(i).and_then(|v| *v).unwrap_or(0.0),
                sunrise: r.daily.sunrise.get(i).copied().unwrap_or(0),
                sunset: r.daily.sunset.get(i).copied().unwrap_or(0),
            })
        })
        .collect();
    Some(Forecast { place, utc_offset: offset as i32, current, hours, days })
}

fn spot_hm(ts: i64, utc_offset: i32) -> String {
    let tz = FixedOffset::east_opt(utc_offset).unwrap_or_else(|| FixedOffset::east_opt(0).unwrap());
    DateTime::from_timestamp(ts, 0).map_or_else(|| "–".into(), |dt| dt.with_timezone(&tz).format("%H:%M").to_string())
}

#[derive(Default)]
struct View {
    enabled: bool,
    phase: SharedString,
    ready: bool,
    busy: bool,
    location: SharedString,
    place: SharedString,
    bar_icon: SharedString,
    bar_temp: SharedString,
    cur_temp: SharedString,
    cur_icon: SharedString,
    condition: SharedString,
    feels_like: SharedString,
    today_range: SharedString,
    humidity: SharedString,
    wind: SharedString,
    rain_today: SharedString,
    sun_icon: SharedString,
    sun_time: SharedString,
    sun_label: SharedString,
}

fn project(f: &Forecast, now_secs: i64, imperial: bool) -> (View, Vec<WeatherHour>, Vec<WeatherDay>) {
    let hours: Vec<WeatherHour> = f
        .hours
        .iter()
        .filter(|h| h.timestamp + 3600 > now_secs)
        .skip(1)
        .take(8)
        .map(|h| WeatherHour {
            time: spot_hm(h.timestamp, f.utc_offset).into(),
            icon: h.icon.into(),
            temp: temp(h.temperature).into(),
            rain: format!("{}%", h.rain.round() as i64).into(),
            show_rain: h.rain >= 10.0,
        })
        .collect();

    let active: Vec<&DayEntry> = f.days.iter().filter(|d| d.ends_at > now_secs).take(7).collect();
    let w_low = active.iter().map(|d| d.low).fold(f64::INFINITY, f64::min);
    let w_high = active.iter().map(|d| d.high).fold(f64::NEG_INFINITY, f64::max);
    let span = (w_high - w_low).max(1.0);
    let days: Vec<WeatherDay> = active
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let start = ((d.low - w_low) / span).clamp(0.0, 1.0) as f32;
            let width = ((d.high - d.low) / span).clamp(0.0, 1.0 - start as f64) as f32;
            WeatherDay {
                name: if i == 0 { "Today".into() } else { d.date.format("%a").to_string().into() },
                today: i == 0,
                icon: d.icon.into(),
                rain: format!("{}%", d.rain.round() as i64).into(),
                show_rain: d.rain >= 20.0,
                low: temp(d.low).into(),
                high: temp(d.high).into(),
                range_start: start,
                range_width: width,
            }
        })
        .collect();

    let (today_range, rain_today) = active
        .first()
        .map_or((String::new(), "0%".into()), |t| (format!("High {} · Low {}", temp(t.high), temp(t.low)), format!("{}%", t.rain.round() as i64)));
    let next_sun =
        f.days.iter().find_map(|d| (d.sunrise > now_secs).then_some((true, d.sunrise)).or_else(|| (d.sunset > now_secs).then_some((false, d.sunset))));
    let (sun_icon, sun_time, sun_label) = match next_sun {
        Some((true, ts)) => ("weather-sunrise", spot_hm(ts, f.utc_offset), "Sunrise"),
        Some((false, ts)) => ("weather-sunset", spot_hm(ts, f.utc_offset), "Sunset"),
        None => ("weather-sunset", "–".into(), "Sunset"),
    };
    let t: SharedString = temp(f.current.temperature).into();
    let view = View {
        ready: true,
        place: f.place.as_str().into(),
        bar_icon: f.current.icon.into(),
        bar_temp: t.clone(),
        cur_temp: t,
        cur_icon: f.current.icon.into(),
        condition: f.current.condition.into(),
        feels_like: format!("Feels like {}", temp(f.current.apparent)).into(),
        today_range: today_range.into(),
        humidity: format!("{}%", f.current.humidity.round() as i64).into(),
        wind: format!("{} {}", f.current.wind.round() as i64, if imperial { "mph" } else { "km/h" }).into(),
        rain_today: rain_today.into(),
        sun_icon: sun_icon.into(),
        sun_time: sun_time.into(),
        sun_label: sun_label.into(),
        ..Default::default()
    };
    (view, hours, days)
}

fn publish() {
    let now_secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let (mut view, hours, days) = with(|s| {
        let (mut view, hours, days) = match s.forecast.as_ref().filter(|_| s.phase == Phase::Ready) {
            Some(f) => project(f, now_secs, s.imperial),
            None => (
                View {
                    bar_icon: "weather-cloudy".into(),
                    cur_icon: "weather-cloudy".into(),
                    sun_icon: "weather-sunset".into(),
                    sun_time: "–".into(),
                    sun_label: "Sunset".into(),
                    ..Default::default()
                },
                Vec::new(),
                Vec::new(),
            ),
        };
        (view.enabled, view.phase, view.busy, view.location) = (s.enabled, s.phase.as_str().into(), s.fetching, s.location.as_str().into());
        (view, hours, days)
    });
    HOURS_MODEL.with(|m| m.set_vec(hours));
    DAYS_MODEL.with(|m| m.set_vec(days));
    view.ready = view.ready && !view.cur_temp.is_empty();
    let view = Rc::new(view);
    windows::publish("weather.state", move |w| {
        crate::slint_set!(w.global::<crate::Weather>(),
            set_enabled => view.enabled, set_phase => view.phase.clone(), set_ready => view.ready, set_busy => view.busy,
            set_location => view.location.clone(), set_place => view.place.clone(), set_bar_icon => view.bar_icon.clone(),
            set_bar_temp => view.bar_temp.clone(), set_current_temp => view.cur_temp.clone(), set_current_icon => view.cur_icon.clone(),
            set_condition => view.condition.clone(), set_feels_like => view.feels_like.clone(), set_today_range => view.today_range.clone(),
            set_humidity => view.humidity.clone(), set_wind => view.wind.clone(), set_rain_today => view.rain_today.clone(),
            set_sun_icon => view.sun_icon.clone(), set_sun_time => view.sun_time.clone(), set_sun_label => view.sun_label.clone(),
        );
    });
}

async fn fetch_bytes(url: &str) -> Option<Vec<u8>> {
    if !launch::has_command("curl") {
        return None;
    }
    let curl = core::command("curl")
        .args(["--silent", "--fail", "--location", "--max-time", "20", url])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    core::within(FETCH_TIMEOUT, curl).await?.ok().filter(|o| o.status.success()).map(|o| o.stdout)
}

fn fail(req_id: u64, reason: Phase) {
    if with(|s| {
        if s.request_id != req_id {
            return false;
        }
        (s.fetching, s.fetch) = (false, None);
        let expired = s.fetched_at.is_some_and(|t| t.elapsed().unwrap_or(EXPIRE_AFTER) >= EXPIRE_AFTER);
        if s.phase != Phase::Ready || expired {
            if expired {
                s.forecast = None;
            }
            s.phase = reason;
        }
        if reason == Phase::Offline && s.enabled {
            s.retry_timer.start(slint::TimerMode::SingleShot, RETRY_INTERVAL, refresh);
        }
        true
    }) {
        publish();
    }
}

pub fn refresh() {
    let Some((req_id, location, cached_spot, imperial)) = with(|s| {
        if !s.enabled {
            return None;
        }
        (s.fetch, s.request_id, s.fetching) = (None, s.request_id + 1, true);
        if s.phase != Phase::Ready {
            s.phase = Phase::Loading;
        }
        let name = s.location.trim().to_string();
        Some((s.request_id, name.clone(), (!name.is_empty()).then(|| s.spot.clone()).flatten(), s.imperial))
    }) else {
        return;
    };
    publish();

    let fetch = core::spawn(async move {
        let spot = if let Some(spot) = cached_spot {
            spot
        } else if location.is_empty() {
            let Some(body) = fetch_bytes("https://ipinfo.io/json").await else { return fail(req_id, Phase::Offline) };
            let Some(spot) = parse_ipinfo(&body) else { return fail(req_id, Phase::Offline) };
            spot
        } else {
            let url = format!("https://geocoding-api.open-meteo.com/v1/search?count=1&format=json&language=en&name={}", encode_query(&location));
            let Some(body) = fetch_bytes(&url).await else { return fail(req_id, Phase::Offline) };
            match parse_geocode(&body) {
                Ok(spot) => spot,
                Err(r) => return fail(req_id, r),
            }
        };
        let unit = if imperial { "&temperature_unit=fahrenheit&wind_speed_unit=mph" } else { "" };
        let url = format!(
            "https://api.open-meteo.com/v1/forecast?timezone=auto&timeformat=unixtime&forecast_days=7&forecast_hours=24&latitude={}&longitude={}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day&hourly=temperature_2m,weather_code,precipitation_probability,is_day&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,sunrise,sunset{unit}",
            spot.latitude, spot.longitude
        );
        let Some(body) = fetch_bytes(&url).await else { return fail(req_id, Phase::Offline) };
        let Some(forecast) = parse_forecast(&body, spot.place.clone()) else { return fail(req_id, Phase::Offline) };
        if with(|s| {
            if s.request_id != req_id {
                return false;
            }
            (s.spot, s.forecast, s.fetched_at, s.phase, s.fetching, s.fetch) = (Some(spot), Some(forecast), Some(SystemTime::now()), Phase::Ready, false, None);
            s.retry_timer.stop();
            true
        }) {
            publish();
        }
    });
    with(|s| {
        if s.request_id == req_id && s.fetching {
            s.fetch = Some(fetch);
        }
    });
}

fn restart() {
    let enabled = with(|s| {
        s.request_id += 1;
        (s.fetch, s.fetching, s.spot, s.forecast, s.fetched_at, s.phase) = (None, false, None, None, None, Phase::Idle);
        s.retry_timer.stop();
        if s.enabled {
            s.refresh_timer.start(slint::TimerMode::Repeated, REFRESH_INTERVAL, refresh);
        } else {
            s.refresh_timer.stop();
            s.panel_timer.stop();
        }
        s.enabled
    });
    publish();
    if enabled {
        refresh();
    }
}

fn set_location(next: &str) {
    let trimmed = next.trim();
    if with(|s| s.location != trimmed)
        && let Err(e) = settings::set_property("Weather", "location", trimmed)
    {
        eprintln!("speshell: could not save [Weather] location: {e}");
    }
}

fn is_stale(s: &mut State) -> bool {
    s.enabled && s.fetched_at.is_none_or(|t| t.elapsed().unwrap_or(STALE_AFTER) >= STALE_AFTER)
}

fn handle_ipc(args: &str) -> String {
    let (cmd, rest) = args.split_once(' ').map_or((args, ""), |(c, r)| (c, r.trim()));
    match cmd {
        "" | "panel" if with(|s| s.enabled) => {
            panels::toggle_on_focused("weather");
            "ok".into()
        }
        "" | "panel" => "error: no weather panel here".into(),
        "status" => with(|s| {
            if !s.enabled {
                "disabled".into()
            } else if let (Phase::Ready, Some(f)) = (s.phase, &s.forecast) {
                [f.current.condition.to_string(), temp(f.current.temperature), f.place.clone()]
                    .into_iter()
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ")
            } else if s.phase == Phase::Unknown {
                format!("unknown: {}", s.location)
            } else {
                s.phase.as_str().into()
            }
        }),
        "refresh" => {
            refresh();
            "ok".into()
        }
        "location" if rest.is_empty() => with(|s| s.location.clone()),
        "location" => {
            set_location(if matches!(rest, "clear" | "auto") { "" } else { rest });
            "ok".into()
        }
        other => format!("error: unknown weather command: {other}"),
    }
}

pub fn start() {
    let cfg = settings::get();
    with(|s| (s.enabled, s.location, s.imperial) = (cfg.weather.enabled, cfg.weather.location.clone(), detect_imperial()));
    let (hours, days) = (HOURS_MODEL.with(Rc::clone), DAYS_MODEL.with(Rc::clone));
    windows::publish("weather.actions", move |w| {
        crate::slint_set!(w.global::<crate::Weather>(),
            set_hours => ModelRc::from(hours.clone()), set_days => ModelRc::from(days.clone()),
            on_refresh => refresh, on_set_location => |loc| set_location(&loc),
        );
    });
    panels::register("weather", |shown| {
        if shown {
            if with(is_stale) {
                refresh()
            } else {
                publish()
            }
            with(|s| {
                if s.enabled {
                    s.panel_timer.start(slint::TimerMode::Repeated, Duration::from_secs(60), publish)
                }
            });
        } else {
            with(|s| s.panel_timer.stop());
            windows::publish("weather.edit", |w| w.global::<crate::Weather>().set_editing_location(false));
        }
    });
    crate::power::session::on_resume(|| {
        if with(is_stale) {
            refresh()
        } else if with(|s| s.enabled) {
            publish()
        }
    });
    ipc::register("weather", "[panel|status|refresh|location [NAME]]", handle_ipc);
    settings::on_change(|s| {
        if with(|st| {
            let diff = st.enabled != s.weather.enabled || st.location != s.weather.location;
            (st.enabled, st.location) = (s.weather.enabled, s.weather.location.clone());
            diff
        }) {
            restart();
        }
    });
    restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ipinfo_geocode_and_forecast() {
        assert_eq!(parse_ipinfo(br#"{"city":"Curitiba","region":"Parana","loc":"-25.4284,-49.2733"}"#).unwrap().place, "Curitiba, Parana");
        assert_eq!(
            parse_geocode(r#"{"results":[{"name":"São Paulo","admin1":"São Paulo","latitude":-23.55,"longitude":-46.63}]}"#.as_bytes()).unwrap().place,
            "São Paulo, São Paulo"
        );
        assert_eq!(parse_geocode(br#"{"generationtime_ms":0.2}"#), Err(Phase::Unknown));
        assert_eq!(parse_geocode(br#"{"error":true,"reason":"overloaded"}"#), Err(Phase::Offline));
        assert_eq!(encode_query("São Paulo"), "S%C3%A3o%20Paulo");
        assert!(is_us_locale("en_US.UTF-8") && !is_us_locale("en_GB.UTF-8"));

        let raw = br#"{
            "utc_offset_seconds":-10800,
            "current":{"temperature_2m":22.4,"apparent_temperature":23.1,"relative_humidity_2m":64,"wind_speed_10m":12.6,"weather_code":2,"is_day":1},
            "hourly":{"time":[1700000000,1700003600,1700007200,1700010800],"temperature_2m":[22.0,23.0,24.0,21.0],"weather_code":[2,61,0,0],"precipitation_probability":[5,45,0,10],"is_day":[1,1,1,0]},
            "daily":{"time":[1699930800,1700017200],"weather_code":[2,63],"temperature_2m_max":[26.0,20.0],"temperature_2m_min":[16.0,14.0],"precipitation_probability_max":[15,80],"sunrise":[1699951000,1700037400],"sunset":[1700005000,1700091400]}
        }"#;
        let f = parse_forecast(raw, "Curitiba, Parana".into()).unwrap();
        assert_eq!(f.days[0].date, NaiveDate::from_ymd_opt(2023, 11, 14).unwrap());
        let (view, hours, days) = project(&f, 1700001000, false);
        assert_eq!(hours.len(), 3);
        assert_eq!(hours[0].time, "20:13"); // 1700003600 UTC is 23:13:20 -> UTC-3 is 20:13
        assert_eq!(hours[0].temp, "23°");
        assert!(hours[0].show_rain && !hours[1].show_rain);
        assert_eq!(hours[2].icon, "weather-night");
        assert_eq!(days.len(), 2);
        assert!((days[0].range_start - (2.0 / 12.0)).abs() < 1e-4);
        assert!((days[0].range_width - (10.0 / 12.0)).abs() < 1e-4);
        assert_eq!(view.sun_label, "Sunset");
        assert_eq!(view.sun_time, "20:36"); // 1700005000 UTC is 23:36:40 -> UTC-3 is 20:36
    }
}
