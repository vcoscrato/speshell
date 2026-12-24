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
use slint::{ModelRc, VecModel};

use crate::bar::panels;
use crate::components::sync_rows;
use crate::core::{self, Task, ipc, launch, settings, windows};
use crate::themes;
use crate::{WeatherDay, WeatherHour, WeatherState};

const REFRESH_INTERVAL: Duration = Duration::from_secs(30 * 60);
const RETRY_INTERVAL: Duration = Duration::from_secs(2 * 60);
const STALE_AFTER: Duration = Duration::from_secs(15 * 60);
const EXPIRE_AFTER: Duration = Duration::from_secs(24 * 3600);
const FETCH_TIMEOUT: Duration = Duration::from_secs(22);

/// Why the last fetch gave no forecast.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Trouble {
    Offline,
    /// No place has the name in the settings.
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
struct Spot {
    latitude: f64,
    longitude: f64,
    place: String,
}

#[derive(Default)]
struct State {
    enabled: bool,
    location: String,
    imperial: bool,
    fetch: Option<Task>,
    spot: Option<Spot>,
    /// The last forecast and when it came.
    forecast: Option<(SystemTime, ForecastReply)>,
    trouble: Option<Trouble>,
    refresh_timer: slint::Timer,
    retry_timer: slint::Timer,
    panel_timer: slint::Timer,
}

impl State {
    fn phase(&self) -> &'static str {
        match self.trouble {
            _ if self.forecast.is_some() => "ready",
            _ if self.fetch.is_some() => "loading",
            Some(Trouble::Offline) => "offline",
            Some(Trouble::Unknown) => "unknown",
            None => "",
        }
    }

    /// Whether the forecast is this old, or there is none.
    fn older_than(&self, age: Duration) -> bool {
        self.forecast.as_ref().is_none_or(|(at, _)| at.elapsed().unwrap_or(age) >= age)
    }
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

fn parse_geocode(bytes: &[u8]) -> Result<Spot, Trouble> {
    let body: GeocodeReply = serde_json::from_slice(bytes).map_err(|_| Trouble::Offline)?;
    if body.error {
        return Err(Trouble::Offline);
    }
    let Some(f) = body.results.and_then(|r| r.into_iter().next()) else { return Err(Trouble::Unknown) };
    if !f.latitude.is_finite() || !f.longitude.is_finite() {
        return Err(Trouble::Offline);
    }
    Ok(Spot { latitude: f.latitude, longitude: f.longitude, place: join_place(f.name.as_deref(), f.admin1.as_deref()) })
}

fn spot_tz(utc_offset: i64) -> FixedOffset {
    FixedOffset::east_opt(utc_offset as i32).unwrap_or_else(|| FixedOffset::east_opt(0).unwrap())
}

fn spot_hm(ts: i64, tz: FixedOffset) -> String {
    DateTime::from_timestamp(ts, 0).map_or_else(|| "–".into(), |dt| dt.with_timezone(&tz).format("%H:%M").to_string())
}

fn view(s: &State, now_secs: i64) -> (WeatherState, Vec<WeatherHour>, Vec<WeatherDay>) {
    let base = WeatherState {
        enabled: s.enabled,
        phase: s.phase().into(),
        busy: s.fetch.is_some(),
        location: s.location.as_str().into(),
        current_icon: "weather-cloudy".into(),
        sun_icon: "weather-sunset".into(),
        sun_time: "–".into(),
        sun_label: "Sunset".into(),
        ..Default::default()
    };
    let Some((_, r)) = &s.forecast else {
        return (base, Vec::new(), Vec::new());
    };
    let tz = spot_tz(r.utc_offset_seconds);
    let h_len = r.hourly.time.len().min(r.hourly.temperature_2m.len()).min(r.hourly.weather_code.len());
    let ahead = || (0..h_len).filter(|&i| r.hourly.time[i] + 3600 > now_secs).skip(1);
    let sky = |i: usize| wmo(r.hourly.weather_code[i], r.hourly.is_day.get(i).copied().unwrap_or(1) == 1).1;
    let hour = |ts| DateTime::from_timestamp(ts, 0).map_or_else(String::new, |dt| dt.with_timezone(&tz).format("%H").to_string());
    let (condition, icon) = wmo(r.current.weather_code, r.current.is_day == 1);
    let now = WeatherHour { time: "Now".into(), icon: icon.into(), temp: temp(r.current.temperature_2m).into(), ..Default::default() };
    let hours = std::iter::once(now)
        .chain(ahead().take(6).map(|i| {
            let rain = r.hourly.precipitation_probability.get(i).and_then(|v| *v).unwrap_or(0.0);
            WeatherHour {
                time: hour(r.hourly.time[i]).into(),
                icon: sky(i).into(),
                temp: temp(r.hourly.temperature_2m[i]).into(),
                rain: format!("{}%", rain.round() as i64).into(),
                show_rain: rain >= 20.0,
            }
        }))
        .collect();
    let falls = |icon| match icon {
        "weather-rain" => Some("Rain"),
        "weather-storm" => Some("Storms"),
        "weather-snow" => Some("Snow"),
        _ => None,
    };
    // When it next rains, or stops, within half a day; else how it feels.
    let turn = ahead().take(12).find(|&i| falls(sky(i)).is_some() != falls(icon).is_some());
    let outlook = turn.map_or_else(
        || format!("Feels like {}", temp(r.current.apparent_temperature)),
        |i| format!("{} from {}", falls(sky(i)).unwrap_or("Dry"), spot_hm(r.hourly.time[i], tz)),
    );

    let d_len = r.daily.time.len().min(r.daily.temperature_2m_max.len()).min(r.daily.temperature_2m_min.len()).min(r.daily.weather_code.len());
    let active: Vec<(usize, NaiveDate)> = (0..d_len)
        .filter_map(|i| {
            let ts = r.daily.time[i];
            (ts + 86_400 > now_secs).then(|| DateTime::from_timestamp(ts, 0).map(|dt| (i, dt.with_timezone(&tz).date_naive()))).flatten()
        })
        .take(7)
        .collect();
    let w_low = active.iter().map(|&(i, _)| r.daily.temperature_2m_min[i]).fold(f64::INFINITY, f64::min);
    let w_high = active.iter().map(|&(i, _)| r.daily.temperature_2m_max[i]).fold(f64::NEG_INFINITY, f64::max);
    let span = (w_high - w_low).max(1.0);
    let days = active
        .iter()
        .enumerate()
        .map(|(idx, &(i, date))| {
            let (low, high) = (r.daily.temperature_2m_min[i], r.daily.temperature_2m_max[i]);
            let start = ((low - w_low) / span).clamp(0.0, 1.0) as f32;
            let width = ((high - low) / span).clamp(0.0, 1.0 - start as f64) as f32;
            let rain = r.daily.precipitation_probability_max.get(i).and_then(|v| *v).unwrap_or(0.0);
            WeatherDay {
                name: if idx == 0 { "Today".into() } else { date.format("%a").to_string().into() },
                today: idx == 0,
                icon: wmo(r.daily.weather_code[i], true).1.into(),
                rain: format!("{}%", rain.round() as i64).into(),
                show_rain: rain >= 20.0,
                low: temp(low).into(),
                high: temp(high).into(),
                range_start: start,
                range_width: width,
            }
        })
        .collect();

    let next_sun = (0..d_len).find_map(|i| {
        let sr = r.daily.sunrise.get(i).copied().unwrap_or(0);
        let ss = r.daily.sunset.get(i).copied().unwrap_or(0);
        (sr > now_secs).then_some((true, sr)).or_else(|| (ss > now_secs).then_some((false, ss)))
    });
    let (sun_icon, sun_time, sun_label) = match next_sun {
        Some((true, ts)) => ("weather-sunrise", spot_hm(ts, tz), "Sunrise"),
        Some((false, ts)) => ("weather-sunset", spot_hm(ts, tz), "Sunset"),
        None => ("weather-sunset", "–".into(), "Sunset"),
    };
    let state = WeatherState {
        ready: true,
        place: s.spot.as_ref().map_or("", |sp| sp.place.as_str()).into(),
        current_temp: temp(r.current.temperature_2m).into(),
        current_icon: icon.into(),
        condition: condition.into(),
        outlook: outlook.into(),
        humidity: format!("{}%", r.current.relative_humidity_2m.round() as i64).into(),
        wind: format!("{} {}", r.current.wind_speed_10m.round() as i64, if s.imperial { "mph" } else { "km/h" }).into(),
        sun_icon: sun_icon.into(),
        sun_time: sun_time.into(),
        sun_label: sun_label.into(),
        ..base
    };
    (state, hours, days)
}

fn publish() {
    let now_secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let (state, hours, days) = with(|s| view(s, now_secs));
    HOURS_MODEL.with(|m| sync_rows(m, hours));
    DAYS_MODEL.with(|m| sync_rows(m, days));
    windows::publish("weather", move |w| w.global::<crate::Weather>().set_state(state.clone()));
}

async fn fetch_bytes(url: &str) -> Result<Vec<u8>, Trouble> {
    if !launch::has_command("curl") {
        return Err(Trouble::Offline);
    }
    let curl = core::command("curl")
        .args(["--silent", "--fail", "--location", "--max-time", "20", url])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    match core::within(FETCH_TIMEOUT, curl).await {
        Some(Ok(done)) if done.status.success() => Ok(done.stdout),
        _ => Err(Trouble::Offline),
    }
}

/// The place with this name, or where the IP address is for none.
async fn locate(location: &str) -> Result<Spot, Trouble> {
    if location.is_empty() {
        return parse_ipinfo(&fetch_bytes("https://ipinfo.io/json").await?).ok_or(Trouble::Offline);
    }
    let url = format!("https://geocoding-api.open-meteo.com/v1/search?count=1&format=json&language=en&name={}", encode_query(location));
    parse_geocode(&fetch_bytes(&url).await?)
}

async fn forecast(spot: &Spot, imperial: bool) -> Result<ForecastReply, Trouble> {
    let unit = if imperial { "&temperature_unit=fahrenheit&wind_speed_unit=mph" } else { "" };
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?timezone=auto&timeformat=unixtime&forecast_days=7&forecast_hours=24&latitude={}&longitude={}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day&hourly=temperature_2m,weather_code,precipitation_probability,is_day&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,sunrise,sunset{unit}",
        spot.latitude, spot.longitude
    );
    serde_json::from_slice(&fetch_bytes(&url).await?).map_err(|_| Trouble::Offline)
}

fn fetched(found: Result<(Spot, ForecastReply), Trouble>) {
    let mut located = false;
    with(|s| {
        s.fetch = None;
        s.trouble = found.as_ref().err().copied();
        match found {
            Ok((spot, forecast)) => {
                located = s.spot.is_none();
                (s.spot, s.forecast) = (Some(spot), Some((SystemTime::now(), forecast)));
                s.retry_timer.stop();
            }
            Err(trouble) => {
                // An older forecast still shows, for a day.
                if s.older_than(EXPIRE_AFTER) {
                    s.forecast = None;
                }
                if trouble == Trouble::Offline && s.enabled {
                    s.retry_timer.start(slint::TimerMode::SingleShot, RETRY_INTERVAL, refresh);
                }
            }
        }
    });
    publish();
    if located {
        themes::follow_day();
    }
}

/// The latitude and longitude the forecast is for, once known.
pub fn place() -> Option<(f64, f64)> {
    with(|s| s.spot.as_ref().map(|spot| (spot.latitude, spot.longitude)))
}

pub fn refresh() {
    let started = with(|s| {
        if !s.enabled {
            return false;
        }
        let location = s.location.trim().to_string();
        let cached_spot = (!location.is_empty()).then(|| s.spot.clone()).flatten();
        let imperial = s.imperial;
        s.fetch = Some(core::spawn(async move {
            let found = async {
                let spot = match cached_spot {
                    Some(spot) => spot,
                    None => locate(&location).await?,
                };
                let forecast = forecast(&spot, imperial).await?;
                Ok((spot, forecast))
            };
            fetched(found.await);
        }));
        true
    });
    if started {
        publish();
    }
}

fn restart() {
    let enabled = with(|s| {
        (s.fetch, s.spot, s.forecast, s.trouble) = (None, None, None, None);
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
    s.enabled && s.older_than(STALE_AFTER)
}

fn handle_ipc(args: &str) -> Option<String> {
    let (cmd, rest) = args.split_once(' ').map_or((args, ""), |(c, r)| (c, r.trim()));
    Some(match cmd {
        "" | "panel" if with(|s| s.enabled) => {
            panels::toggle_on_focused("weather");
            "ok".into()
        }
        "" | "panel" => "error: no weather panel here".into(),
        "status" => with(|s| {
            if !s.enabled {
                "disabled".into()
            } else if let Some((_, r)) = &s.forecast {
                let condition = wmo(r.current.weather_code, r.current.is_day == 1).0;
                let place = s.spot.as_ref().map_or("", |sp| sp.place.as_str());
                [condition, &temp(r.current.temperature_2m), place].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ")
            } else {
                match s.phase() {
                    "unknown" => format!("unknown: {}", s.location),
                    phase => phase.into(),
                }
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
        _ => return None,
    })
}

pub const COMMAND: ipc::Command = ipc::Command::new("weather", "[panel | status | refresh | location [NAME]]", handle_ipc);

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
        assert_eq!(parse_geocode(br#"{"generationtime_ms":0.2}"#), Err(Trouble::Unknown));
        assert_eq!(parse_geocode(br#"{"error":true,"reason":"overloaded"}"#), Err(Trouble::Offline));
        assert_eq!(encode_query("São Paulo"), "S%C3%A3o%20Paulo");
        assert!(is_us_locale("en_US.UTF-8") && !is_us_locale("en_GB.UTF-8"));

        let raw = br#"{
            "utc_offset_seconds":-10800,
            "current":{"temperature_2m":22.4,"apparent_temperature":23.1,"relative_humidity_2m":64,"wind_speed_10m":12.6,"weather_code":2,"is_day":1},
            "hourly":{"time":[1700000000,1700003600,1700007200,1700010800],"temperature_2m":[22.0,23.0,24.0,21.0],"weather_code":[2,61,0,0],"precipitation_probability":[5,45,0,10],"is_day":[1,1,1,0]},
            "daily":{"time":[1699930800,1700017200],"weather_code":[2,63],"temperature_2m_max":[26.0,20.0],"temperature_2m_min":[16.0,14.0],"precipitation_probability_max":[15,80],"sunrise":[1699951000,1700037400],"sunset":[1700005000,1700091400]}
        }"#;
        let reply: ForecastReply = serde_json::from_slice(raw).unwrap();
        let state = State {
            enabled: true,
            spot: Some(Spot { latitude: -25.4, longitude: -49.2, place: "Curitiba, Parana".into() }),
            forecast: Some((SystemTime::now(), reply)),
            ..Default::default()
        };
        let (view, hours, days) = view(&state, 1700001000);
        assert_eq!(hours.len(), 4);
        assert_eq!((hours[0].time.as_str(), hours[0].temp.as_str()), ("Now", "22°"));
        assert_eq!(hours[1].time, "20"); // 1700003600 UTC is 23:13:20 -> UTC-3 is 20:13
        assert_eq!(hours[1].temp, "23°");
        assert!(hours[1].show_rain && !hours[2].show_rain);
        assert_eq!(hours[3].icon, "weather-night");
        assert_eq!(days.len(), 2);
        assert_eq!(days[0].name, "Today");
        assert_eq!(days[1].name, "Wed"); // 2023-11-15 in UTC-3
        assert!((days[0].range_start - (2.0 / 12.0)).abs() < 1e-4);
        assert!((days[0].range_width - (10.0 / 12.0)).abs() < 1e-4);
        assert_eq!(view.sun_label, "Sunset");
        assert_eq!(view.sun_time, "20:36"); // 1700005000 UTC is 23:36:40 -> UTC-3 is 20:36
    }
}
