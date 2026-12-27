//! Battery state through UPower: the display device's charge, low and critical notices, and
//! the charge of other devices while the Battery panel is open.

use std::{cell::RefCell, rc::Rc};

use slint::{ModelRc, VecModel};
use zbus::zvariant::OwnedObjectPath;

use crate::bar::panels;
use crate::core::{
    Task,
    bus::{self, Follow, Mirror, News, Part},
    settings, windows,
};
use crate::{BatteryState, PanelName, PeripheralBattery};

const UPOWER: &str = "org.freedesktop.UPower";
const ROOT: &str = "/org/freedesktop/UPower";
const DISPLAY: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
const DEVICE: &str = "org.freedesktop.UPower.Device";

const LINE_POWER: u32 = 1;
const BATTERY: u32 = 2;
const CHARGING: u32 = 1;
const FULL: u32 = 4;
const PENDING_CHARGE: u32 = 5;

const KINDS: [(u32, &str, &str); 12] = [
    (BATTERY, "Battery", "battery"),
    (5, "Mouse", "device-mouse"),
    (6, "Keyboard", "device-keyboard"),
    (8, "Phone", "device-phone"),
    (10, "Tablet", "device-phone"),
    (12, "Gaming input", "device-gamepad"),
    (14, "Touchpad", "device-mouse"),
    (17, "Headset", "device-headphones"),
    (18, "Speakers", "device-speaker"),
    (19, "Headphones", "device-headphones"),
    (21, "Audio device", "device-speaker"),
    (26, "Wearable", "device-watch"),
];

struct Device {
    kind: u32,
    power_supply: bool,
    present: bool,
    state: u32,
    percent: f64,
    to_empty: i64,
    to_full: i64,
    rate: f64,
    capacity: f64,
    model: String,
}

impl Device {
    fn at(path: &str) -> Device {
        let props = upower().props(path, DEVICE);
        Device {
            kind: bus::get(&props, "Type").unwrap_or_default(),
            power_supply: bus::get(&props, "PowerSupply").unwrap_or_default(),
            present: bus::get(&props, "IsPresent").unwrap_or_default(),
            state: bus::get(&props, "State").unwrap_or_default(),
            percent: bus::get(&props, "Percentage").unwrap_or_default(),
            to_empty: bus::get(&props, "TimeToEmpty").unwrap_or_default(),
            to_full: bus::get(&props, "TimeToFull").unwrap_or_default(),
            rate: bus::get(&props, "EnergyRate").unwrap_or_default(),
            capacity: bus::get(&props, "Capacity").unwrap_or_default(),
            model: bus::get(&props, "Model").unwrap_or_default(),
        }
    }

    fn laptop_battery(&self) -> bool {
        self.kind == BATTERY && self.power_supply && self.present
    }

    fn rounded(&self) -> i64 {
        self.percent.clamp(0.0, 100.0).round() as i64
    }
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum Warned {
    #[default]
    None,
    Low,
    Critical,
}

/// The open panel's: it follows each device, over again when one comes or goes.
struct Panel {
    _listed: Follow,
    devices: Option<Follow>,
    reading: Option<Task>,
}

#[derive(Default)]
struct State {
    follow: Option<Follow>,
    /// Whether the system was on battery, and had one, when last heard; None before UPower answered.
    was: Option<(bool, bool)>,
    warned: Warned,
    /// As the panel last showed them, to open with.
    devices: Vec<Device>,
    panel: Option<Panel>,
}

thread_local! {
    static MIRROR: Mirror = Mirror::new(UPOWER, "");
    static STATE: RefCell<State> = RefCell::default();
    static PERIPHERALS: Rc<VecModel<PeripheralBattery>> = Rc::new(VecModel::default());
}
fn upower() -> Mirror {
    MIRROR.with(Clone::clone)
}
fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

pub fn available() -> bool {
    Device::at(DISPLAY).laptop_battery()
}
/// Without UPower the system counts as plugged in.
pub fn on_battery() -> bool {
    upower().get(ROOT, UPOWER, "OnBattery").unwrap_or(false)
}
pub fn known() -> bool {
    with(|s| s.was.is_some())
}

fn minutes(seconds: i64) -> String {
    if seconds <= 0 {
        return String::new();
    }
    let minutes = ((seconds as f64 / 60.0).round() as i64).max(1);
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

fn publish() {
    let cfg = settings::get();
    let (low, critical) = (cfg.battery.low_level, cfg.battery.critical_level);
    let (d, on_battery) = (Device::at(DISPLAY), on_battery());
    let (available, percent) = (d.laptop_battery(), d.rounded());
    let tone = match (on_battery, percent) {
        (false, _) => "success",
        (_, p) if p <= critical => "error",
        (_, p) if p <= low => "warning",
        _ => "accent",
    };
    let resting = !on_battery && matches!(d.state, FULL | PENDING_CHARGE);
    let icon = match percent {
        _ if !available => "battery",
        _ if !on_battery => "battery-charging",
        91.. => "battery-full",
        66.. => "battery-high",
        36.. => "battery-medium",
        11.. => "battery-low",
        _ => "battery-empty",
    };
    let detail = match d.state {
        FULL => "Fully charged".into(),
        CHARGING if d.to_full > 0 => format!("Charging · full in {}", minutes(d.to_full)),
        CHARGING => "Charging".into(),
        _ if !on_battery => "Plugged in, not charging".into(),
        _ if d.to_empty > 0 => format!("{} left", minutes(d.to_empty)),
        _ => "On battery".into(),
    };
    let watts = match d.rate.abs() {
        w if w < 0.1 => String::new(),
        w if d.state == CHARGING => format!("Charging at {w:.1} W"),
        w => format!("Using {w:.1} W"),
    };
    let health = with(|s| s.devices.iter().find(|d| d.laptop_battery() && d.capacity > 0.0).map_or(-1, |d| d.capacity.round() as i32));
    let state = BatteryState {
        available,
        on_battery,
        percent: percent as i32,
        icon: icon.into(),
        tone: tone.into(),
        alert_tone: if available && matches!(tone, "warning" | "error") { tone.into() } else { "".into() },
        bar_text: if available && !resting { format!("{percent}%").into() } else { "".into() },
        detail: detail.into(),
        watts: watts.into(),
        health,
    };
    windows::publish("power.battery", move |w| w.global::<crate::Power>().set_battery(state.clone()));
}

fn warn() {
    let cfg = settings::get();
    let (low, critical) = (cfg.battery.low_level, cfg.battery.critical_level);
    let (was, d) = (with(|s| s.warned), Device::at(DISPLAY));
    if !d.laptop_battery() {
        return;
    }
    let percent = d.rounded();
    let now = match was {
        _ if !on_battery() => Warned::None,
        Warned::Critical => Warned::Critical,
        _ if percent <= critical => Warned::Critical,
        Warned::None if percent <= low => Warned::Low,
        was => was,
    };
    if now == was {
        return;
    }
    with(|s| s.warned = now);
    let left = minutes(d.to_empty);
    let body = if left.is_empty() { format!("{percent}% left. Plug in soon.") } else { format!("{percent}% left, about {left}. Plug in soon.") };
    match now {
        Warned::None => crate::notifications::dismiss_notice("battery"),
        Warned::Low => crate::notifications::notice("battery", "Battery low", &body, false, false),
        Warned::Critical => {
            crate::notifications::notice("battery", "Battery critically low", &body, true, true);
            crate::audio::cues::critical_battery();
        }
    }
}

/// Whether the power source changed, and whether a battery came or left, since last asked.
fn changed() -> (bool, bool) {
    let now = (on_battery(), available());
    let was = with(|s| s.was.replace(now));
    (was.map(|w| w.0) != Some(now.0), was.is_some_and(|w| w.1) != now.1)
}

fn heard() {
    let (source, battery) = changed();
    warn();
    publish();
    if source {
        super::on_battery_changed();
    }
    if battery {
        super::lid::follow();
    }
}

pub const PANEL: panels::Panel = panels::Panel {
    name: PanelName::Battery,
    id: "battery",
    title: "Battery",
    icon: "battery",
    description: "Battery level and health",
    words: "charge health energy",
    available,
    shown,
};

fn shown(shown: bool) {
    let panel = shown.then(|| {
        let listed = |signal| Part::Signal(ROOT, UPOWER, signal);
        let follow = upower().follow(vec![listed("DeviceAdded"), listed("DeviceRemoved")], |_| {
            let reading = crate::core::spawn(follow_devices());
            with(|s| s.panel.as_mut().map(|panel| panel.reading.replace(reading)));
        });
        Panel { _listed: follow, devices: None, reading: None }
    });
    drop(with(|s| std::mem::replace(&mut s.panel, panel)));
}

async fn follow_devices() {
    // Asking would start a UPower that was stopped.
    let running = !upower().props(ROOT, UPOWER).is_empty();
    let listed = if running { upower().call::<Vec<OwnedObjectPath>>(ROOT, UPOWER, "EnumerateDevices", &()).await } else { Ok(Vec::new()) };
    let paths: Vec<String> = listed.unwrap_or_default().iter().map(|p| p.to_string()).collect();
    let parts = paths.iter().map(|path| Part::Object(path.clone(), DEVICE)).collect();
    let follow = upower().follow(parts, move |_: News| {
        with(|s| s.devices = paths.iter().map(|path| Device::at(path)).collect());
        publish_devices();
    });
    with(|s| s.panel.as_mut().map(|panel| panel.devices.replace(follow)));
}

fn publish_devices() {
    let others = |d: &&Device| !d.power_supply && d.kind != LINE_POWER && d.percent > 0.0;
    let items = with(|s| {
        let row = |d: &Device| {
            let (_, kind, icon) = KINDS.iter().find(|(k, ..)| *k == d.kind).copied().unwrap_or((0, "Device", "battery"));
            let name = if d.model.trim().is_empty() { kind } else { d.model.trim() };
            PeripheralBattery { name: name.into(), icon: icon.into(), percent: d.percent.round() as i32 }
        };
        s.devices.iter().filter(others).map(row).collect()
    });
    PERIPHERALS.with(|m| crate::components::sync_rows(m, items));
    publish();
}

pub fn describe() -> String {
    let d = Device::at(DISPLAY);
    with(|s| {
        let devices: Vec<String> = s.devices.iter().map(|d| format!("{}:{}", d.model, d.percent.round())).collect();
        format!(
            "available={}, on_battery={}, percent={}, state={}, to_empty={}, to_full={}, rate={:.1}, warned={:?}, following_devices={}, devices=[{}]",
            d.laptop_battery(),
            on_battery(),
            d.percent.round(),
            d.state,
            d.to_empty,
            d.to_full,
            d.rate,
            s.warned,
            s.panel.is_some(),
            devices.join(", ")
        )
    })
}

fn follow(heard: fn()) {
    let follow = upower().follow(vec![Part::Object(ROOT.into(), UPOWER), Part::Object(DISPLAY.into(), DEVICE)], move |_: News| heard());
    with(|s| s.follow = Some(follow));
}

/// For the login: no notices, panel or lid, only the power source.
pub fn start_login() {
    follow(|| {
        if changed().0 {
            super::apply();
            super::idle::sync();
        }
    });
}

pub fn start() {
    let model = PERIPHERALS.with(Rc::clone);
    windows::publish("power.devices", move |w| w.global::<crate::Power>().set_peripherals(ModelRc::from(model.clone())));
    settings::on_change(|_| {
        warn();
        publish();
    });
    publish();
    follow(heard);
}
