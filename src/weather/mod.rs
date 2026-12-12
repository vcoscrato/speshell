//! Weather from Open-Meteo (with ipinfo.io IP geolocation when `[Weather] location` is
//! empty, or Open-Meteo geocoding otherwise). Fetches run `curl`, awaited on the loop (no TLS
//! crate, no polling).

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use chrono::{DateTime, Local, NaiveDate};
use serde_json::Value;
use slint::{ModelRc, SharedString, VecModel};

use crate::bar::panels;
use crate::core::{self, Task, ipc, launch, settings, windows};
use crate::{WeatherDay, WeatherHour};

const REFRESH_INTERVAL: Duration = Duration::from_secs(30 * 60);
const RETRY_INTERVAL: Duration = Duration::from_secs(2 * 60);
const STALE_AFTER: Duration = Duration::from_secs(15 * 60);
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
    current: Current,
    hours: Vec<HourEntry>,
    days: Vec<DayEntry>,
}

struct State {
    enabled: bool,
    location: String,
    imperial: bool,
    phase: Phase,
    fetching: bool,
    request_id: u64,
    /// The fetch in flight, stopped (with its curl) as it drops.
    fetch: Option<Task>,
    spot: Option<Spot>,
    forecast: Option<Forecast>,
    fetched_at: Option<SystemTime>,
    refresh_timer: slint::Timer,
    retry_timer: slint::Timer,
    panel_timer: slint::Timer,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static HOURS_MODEL: Rc<VecModel<WeatherHour>> = Rc::new(VecModel::default());
    static DAYS_MODEL: Rc<VecModel<WeatherDay>> = Rc::new(VecModel::default());
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE.with(|s| s.borrow_mut().as_mut().map(f))
}

fn is_us_locale(locale: &str) -> bool {
    locale.split(['.', '@']).next().unwrap_or("").split('_').nth(1).is_some_and(|t| t.eq_ignore_ascii_case("US"))
}

fn detect_imperial() -> bool {
    ["LC_ALL", "LC_MEASUREMENT", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).is_some_and(|v| is_us_locale(&v))
}

fn wmo(code: i64, day: bool) -> (&'static str, &'static str) {
    let (cond, sky) = match code {
        0 => ("Clear", "clear"),
        1 => ("Mainly clear", "partly"),
        2 => ("Partly cloudy", "partly"),
        3 => ("Overcast", "cloudy"),
        45 => ("Fog", "fog"),
        48 => ("Freezing fog", "fog"),
        51 => ("Light drizzle", "rain"),
        53 => ("Drizzle", "rain"),
        55 => ("Heavy drizzle", "rain"),
        56 | 57 => ("Freezing drizzle", "rain"),
        61 => ("Light rain", "rain"),
        63 => ("Rain", "rain"),
        65 => ("Heavy rain", "rain"),
        66 | 67 => ("Freezing rain", "rain"),
        71 => ("Light snow", "snow"),
        73 => ("Snow", "snow"),
        75 => ("Heavy snow", "snow"),
        77 => ("Snow grains", "snow"),
        80 => ("Light showers", "rain"),
        81 => ("Showers", "rain"),
        82 => ("Heavy showers", "rain"),
        85 => ("Snow showers", "snow"),
        86 => ("Heavy snow showers", "snow"),
        95 => ("Thunderstorm", "storm"),
        96 | 99 => ("Thunderstorm with hail", "storm"),
        _ => ("Unknown", "cloudy"),
    };
    let icon = match (sky, day) {
        ("clear", true) => "weather-clear",
        ("clear", false) => "weather-night",
        ("partly", true) => "weather-partly",
        ("partly", false) => "weather-partly-night",
        ("fog", _) => "weather-fog",
        ("rain", _) => "weather-rain",
        ("snow", _) => "weather-snow",
        ("storm", _) => "weather-storm",
        _ => "weather-cloudy",
    };
    (cond, icon)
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

fn parse_ipinfo(body: &Value) -> Option<Spot> {
    let (lat_s, lon_s) = body["loc"].as_str()?.split_once(',')?;
    let latitude = lat_s.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
    let longitude = lon_s.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
    Some(Spot { latitude, longitude, place: join_place(body["city"].as_str(), body["region"].as_str()) })
}

fn parse_geocode(body: &Value) -> Result<Spot, Phase> {
    let Some(results) = body["results"].as_array() else {
        return Err(if body.is_object() { Phase::Unknown } else { Phase::Offline });
    };
    let Some(f) = results.first() else { return Err(Phase::Unknown) };
    let (Some(latitude), Some(longitude)) = (f["latitude"].as_f64(), f["longitude"].as_f64()) else { return Err(Phase::Offline) };
    Ok(Spot { latitude, longitude, place: join_place(f["name"].as_str(), f["admin1"].as_str()) })
}

fn parse_forecast(body: &Value, place: String) -> Option<Forecast> {
    let (now, hourly, daily) = (body.get("current")?.as_object()?, body.get("hourly")?.as_object()?, body.get("daily")?.as_object()?);
    let offset = body["utc_offset_seconds"].as_i64().unwrap_or(0);
    let (condition, icon) = wmo(now.get("weather_code")?.as_i64()?, now.get("is_day").and_then(Value::as_i64).unwrap_or(1) == 1);
    let current = Current {
        temperature: now.get("temperature_2m")?.as_f64()?,
        apparent: now.get("apparent_temperature")?.as_f64()?,
        humidity: now.get("relative_humidity_2m")?.as_f64()?,
        wind: now.get("wind_speed_10m")?.as_f64()?,
        condition,
        icon,
    };

    let (ht, htemp, hc, hd, hr) = (
        hourly.get("time")?.as_array()?,
        hourly.get("temperature_2m")?.as_array()?,
        hourly.get("weather_code")?.as_array()?,
        hourly.get("is_day")?.as_array()?,
        hourly.get("precipitation_probability").and_then(Value::as_array),
    );
    let hours = (0..ht.len())
        .filter_map(|i| {
            Some(HourEntry {
                timestamp: ht[i].as_i64()?,
                temperature: htemp.get(i)?.as_f64()?,
                icon: wmo(hc.get(i)?.as_i64()?, hd.get(i).and_then(Value::as_i64).unwrap_or(1) == 1).1,
                rain: hr.and_then(|a| a.get(i)).and_then(Value::as_f64).unwrap_or(0.0),
            })
        })
        .collect();

    let (dt, dhi, dlo, dc, dr, drise, dset) = (
        daily.get("time")?.as_array()?,
        daily.get("temperature_2m_max")?.as_array()?,
        daily.get("temperature_2m_min")?.as_array()?,
        daily.get("weather_code")?.as_array()?,
        daily.get("precipitation_probability_max").and_then(Value::as_array),
        daily.get("sunrise")?.as_array()?,
        daily.get("sunset")?.as_array()?,
    );
    let days = (0..dt.len())
        .filter_map(|i| {
            let ts = dt[i].as_i64()?;
            Some(DayEntry {
                date: DateTime::from_timestamp(ts + offset, 0)?.date_naive(),
                ends_at: ts + 86_400,
                high: dhi.get(i)?.as_f64()?,
                low: dlo.get(i)?.as_f64()?,
                icon: wmo(dc.get(i)?.as_i64()?, true).1,
                rain: dr.and_then(|a| a.get(i)).and_then(Value::as_f64).unwrap_or(0.0),
                sunrise: drise.get(i).and_then(Value::as_i64).unwrap_or(0),
                sunset: dset.get(i).and_then(Value::as_i64).unwrap_or(0),
            })
        })
        .collect();

    Some(Forecast { place, current, hours, days })
}

fn local_hm(ts: i64) -> String {
    DateTime::from_timestamp(ts, 0).map_or_else(|| "–".into(), |dt| dt.with_timezone(&Local).format("%H:%M").to_string())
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
            time: local_hm(h.timestamp).into(),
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
    let next_sun = f.days.iter().find_map(|d| {
        if d.sunrise > now_secs {
            Some((true, d.sunrise))
        } else if d.sunset > now_secs {
            Some((false, d.sunset))
        } else {
            None
        }
    });
    let (sun_icon, sun_time, sun_label) = match next_sun {
        Some((true, ts)) => ("weather-sunrise", local_hm(ts), "Sunrise"),
        Some((false, ts)) => ("weather-sunset", local_hm(ts), "Sunset"),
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
    let Some((mut view, hours, days)) = with(|s| {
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
        view.enabled = s.enabled;
        view.phase = s.phase.as_str().into();
        view.busy = s.fetching;
        view.location = s.location.as_str().into();
        (view, hours, days)
    }) else {
        return;
    };
    HOURS_MODEL.with(|m| m.set_vec(hours));
    DAYS_MODEL.with(|m| m.set_vec(days));
    view.ready = view.ready && !view.cur_temp.is_empty();
    let view = Rc::new(view);
    windows::publish("weather.state", move |w| {
        let g = w.global::<crate::Weather>();
        g.set_enabled(view.enabled);
        g.set_phase(view.phase.clone());
        g.set_ready(view.ready);
        g.set_busy(view.busy);
        g.set_location(view.location.clone());
        g.set_place(view.place.clone());
        g.set_bar_icon(view.bar_icon.clone());
        g.set_bar_temp(view.bar_temp.clone());
        g.set_current_temp(view.cur_temp.clone());
        g.set_current_icon(view.cur_icon.clone());
        g.set_condition(view.condition.clone());
        g.set_feels_like(view.feels_like.clone());
        g.set_today_range(view.today_range.clone());
        g.set_humidity(view.humidity.clone());
        g.set_wind(view.wind.clone());
        g.set_rain_today(view.rain_today.clone());
        g.set_sun_icon(view.sun_icon.clone());
        g.set_sun_time(view.sun_time.clone());
        g.set_sun_label(view.sun_label.clone());
    });
}

async fn fetch_json(url: &str) -> Option<Value> {
    if !launch::has_command("curl") {
        return None;
    }
    let curl = core::command("curl")
        .args(["--silent", "--fail", "--location", "--max-time", "20", url])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = core::within(FETCH_TIMEOUT, curl).await?.ok().filter(|o| o.status.success())?;
    serde_json::from_slice(&out.stdout).ok()
}

fn fail(req_id: u64, reason: Phase) {
    if with(|s| {
        if s.request_id != req_id {
            return false;
        }
        s.fetching = false;
        s.fetch = None;
        if s.phase != Phase::Ready {
            s.phase = reason;
        }
        if reason == Phase::Offline && s.enabled {
            s.retry_timer.start(slint::TimerMode::SingleShot, RETRY_INTERVAL, refresh);
        }
        true
    }) == Some(true)
    {
        publish();
    }
}

pub fn refresh() {
    let Some((req_id, location, cached_spot, imperial)) = with(|s| {
        if !s.enabled {
            return None;
        }
        // The last fetch stops as it drops.
        s.fetch = None;
        s.request_id += 1;
        s.fetching = true;
        if s.phase != Phase::Ready {
            s.phase = Phase::Loading;
        }
        let name = s.location.trim().to_string();
        Some((s.request_id, name.clone(), (!name.is_empty()).then(|| s.spot.clone()).flatten(), s.imperial))
    })
    .flatten() else {
        return;
    };
    publish();

    let fetch = core::spawn(async move {
        let spot = if let Some(spot) = cached_spot {
            spot
        } else if location.is_empty() {
            let Some(body) = fetch_json("https://ipinfo.io/json").await else {
                return fail(req_id, Phase::Offline);
            };
            let Some(spot) = parse_ipinfo(&body) else {
                return fail(req_id, Phase::Offline);
            };
            spot
        } else {
            let url = format!("https://geocoding-api.open-meteo.com/v1/search?count=1&format=json&language=en&name={}", encode_query(&location));
            let Some(body) = fetch_json(&url).await else {
                return fail(req_id, Phase::Offline);
            };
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
        let Some(body) = fetch_json(&url).await else {
            return fail(req_id, Phase::Offline);
        };
        let Some(forecast) = parse_forecast(&body, spot.place.clone()) else {
            return fail(req_id, Phase::Offline);
        };
        if with(|s| {
            if s.request_id != req_id {
                return false;
            }
            s.spot = Some(spot);
            s.forecast = Some(forecast);
            s.fetched_at = Some(SystemTime::now());
            s.phase = Phase::Ready;
            s.fetching = false;
            s.fetch = None;
            s.retry_timer.stop();
            true
        }) == Some(true)
        {
            publish();
        }
    });
    // Unless it is over already, or a newer one took its place.
    with(|s| {
        if s.request_id == req_id && s.fetching {
            s.fetch = Some(fetch);
        }
    });
}

fn restart() {
    let enabled = with(|s| {
        s.fetch = None;
        s.request_id += 1;
        s.fetching = false;
        s.spot = None;
        s.forecast = None;
        s.fetched_at = None;
        s.phase = Phase::Idle;
        s.retry_timer.stop();
        if s.enabled {
            s.refresh_timer.start(slint::TimerMode::Repeated, REFRESH_INTERVAL, refresh);
        } else {
            s.refresh_timer.stop();
            s.panel_timer.stop();
        }
        s.enabled
    })
    .unwrap_or(false);
    publish();
    if enabled {
        refresh();
    }
}

fn set_location(next: &str) {
    let trimmed = next.trim();
    if with(|s| s.location != trimmed) == Some(true)
        && let Err(e) = settings::set_property("Weather", "location", trimmed)
    {
        eprintln!("speshell: could not save [Weather] location: {e}");
    }
}

fn handle_ipc(args: &str) -> String {
    let (cmd, rest) = args.split_once(' ').map_or((args, ""), |(c, r)| (c, r.trim()));
    match cmd {
        "" | "panel" => {
            if with(|s| s.enabled) == Some(true) {
                panels::toggle_on_focused("weather");
                "ok".into()
            } else {
                "error: no weather panel here".into()
            }
        }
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
        })
        .unwrap_or_default(),
        "refresh" => {
            refresh();
            "ok".into()
        }
        "location" => match rest {
            "" => with(|s| s.location.clone()).unwrap_or_default(),
            "clear" | "auto" => {
                set_location("");
                "ok".into()
            }
            loc => {
                set_location(loc);
                "ok".into()
            }
        },
        other => format!("error: unknown weather command: {other}"),
    }
}

pub fn start() {
    let cfg = settings::get();
    STATE.set(Some(State {
        enabled: cfg.weather.enabled,
        location: cfg.weather.location.clone(),
        imperial: detect_imperial(),
        phase: Phase::Idle,
        fetching: false,
        request_id: 0,
        fetch: None,
        spot: None,
        forecast: None,
        fetched_at: None,
        refresh_timer: slint::Timer::default(),
        retry_timer: slint::Timer::default(),
        panel_timer: slint::Timer::default(),
    }));
    let (hours, days) = (HOURS_MODEL.with(Rc::clone), DAYS_MODEL.with(Rc::clone));
    windows::publish("weather.actions", move |w| {
        let (hours, days) = (hours.clone(), days.clone());
        let g = w.global::<crate::Weather>();
        g.set_hours(ModelRc::from(hours));
        g.set_days(ModelRc::from(days));
        g.on_refresh(refresh);
        g.on_set_location(|loc| set_location(&loc));
    });
    panels::register("weather", |shown| {
        if shown {
            if with(|s| s.enabled && s.fetched_at.is_none_or(|t| t.elapsed().unwrap_or(STALE_AFTER) > STALE_AFTER)) == Some(true) {
                refresh();
            }
            publish();
            with(|s| s.panel_timer.start(slint::TimerMode::Repeated, Duration::from_secs(60), publish));
        } else {
            with(|s| s.panel_timer.stop());
            windows::publish("weather.edit", |w| w.global::<crate::Weather>().set_editing_location(false));
        }
    });
    ipc::register("weather", "[panel|status|refresh|location [NAME]]", handle_ipc);
    settings::on_change(|s| {
        if with(|st| {
            let diff = st.enabled != s.weather.enabled || st.location != s.weather.location;
            st.enabled = s.weather.enabled;
            st.location = s.weather.location.clone();
            diff
        }) == Some(true)
        {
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
        let ip: Value = serde_json::from_str(r#"{"city":"Curitiba","region":"Parana","loc":"-25.4284,-49.2733"}"#).unwrap();
        assert_eq!(parse_ipinfo(&ip).unwrap().place, "Curitiba, Parana");
        let geo: Value = serde_json::from_str(r#"{"results":[{"name":"São Paulo","admin1":"São Paulo","latitude":-23.55,"longitude":-46.63}]}"#).unwrap();
        assert_eq!(parse_geocode(&geo).unwrap().place, "São Paulo, São Paulo");
        assert_eq!(parse_geocode(&serde_json::json!({"generationtime_ms":0.2})), Err(Phase::Unknown));
        assert_eq!(encode_query("São Paulo"), "S%C3%A3o%20Paulo");
        assert!(is_us_locale("en_US.UTF-8") && !is_us_locale("en_GB.UTF-8"));

        let raw: Value = serde_json::from_str(r#"{
            "utc_offset_seconds":-10800,
            "current":{"temperature_2m":22.4,"apparent_temperature":23.1,"relative_humidity_2m":64,"wind_speed_10m":12.6,"weather_code":2,"is_day":1},
            "hourly":{"time":[1700000000,1700003600,1700007200,1700010800],"temperature_2m":[22.0,23.0,24.0,21.0],"weather_code":[2,61,0,0],"precipitation_probability":[5,45,0,10],"is_day":[1,1,1,0]},
            "daily":{"time":[1699930800,1700017200],"weather_code":[2,63],"temperature_2m_max":[26.0,20.0],"temperature_2m_min":[16.0,14.0],"precipitation_probability_max":[15,80],"sunrise":[1699951000,1700037400],"sunset":[1700005000,1700091400]}
        }"#).unwrap();
        let f = parse_forecast(&raw, "Curitiba, Parana".into()).unwrap();
        assert_eq!(f.days[0].date, NaiveDate::from_ymd_opt(2023, 11, 14).unwrap());
        let (view, hours, days) = project(&f, 1700001000, false);
        assert_eq!(hours.len(), 3);
        assert_eq!(hours[0].temp, "23°");
        assert!(hours[0].show_rain && !hours[1].show_rain);
        assert_eq!(hours[2].icon, "weather-night");
        assert_eq!(days.len(), 2);
        assert!((days[0].range_start - (2.0 / 12.0)).abs() < 1e-4);
        assert!((days[0].range_width - (10.0 / 12.0)).abs() < 1e-4);
        assert_eq!(view.sun_label, "Sunset");
    }
}
