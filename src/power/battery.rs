//! Battery state through UPower: DisplayDevice properties, low/critical notices, and
//! peripheral device charge while the Battery panel is open.

use std::{cell::RefCell, rc::Rc};

use futures_lite::StreamExt;
use slint::{ModelRc, SharedString, VecModel};
use zbus::{Connection, Message, zvariant::OwnedObjectPath};

use crate::PeripheralBattery;
use crate::core::{Task, bus, settings, windows};

const UPOWER: &str = "org.freedesktop.UPower";
const UPOWER_PATH: &str = "/org/freedesktop/UPower";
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

#[derive(Clone, Default)]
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
    fn update(&mut self, props: &bus::Props) {
        self.kind = bus::get(props, "Type").unwrap_or(self.kind);
        self.power_supply = bus::get(props, "PowerSupply").unwrap_or(self.power_supply);
        self.present = bus::get(props, "IsPresent").unwrap_or(self.present);
        self.state = bus::get(props, "State").unwrap_or(self.state);
        self.percent = bus::get(props, "Percentage").unwrap_or(self.percent);
        self.to_empty = bus::get(props, "TimeToEmpty").unwrap_or(self.to_empty);
        self.to_full = bus::get(props, "TimeToFull").unwrap_or(self.to_full);
        self.rate = bus::get(props, "EnergyRate").unwrap_or(self.rate);
        self.capacity = bus::get(props, "Capacity").unwrap_or(self.capacity);
        self.model = bus::get(props, "Model").unwrap_or_else(|| std::mem::take(&mut self.model));
    }

    fn laptop_battery(&self) -> bool {
        self.kind == BATTERY && self.power_supply && self.present
    }
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum Warned {
    #[default]
    None,
    Low,
    Critical,
}

#[derive(Default)]
struct State {
    known: bool,
    on_battery: bool,
    display: Device,
    warned: Warned,
    devices: Vec<(String, Device)>,
    panel: Option<Task>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static PERIPHERALS: Rc<VecModel<PeripheralBattery>> = Rc::new(VecModel::default());
}
fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

pub fn available() -> bool {
    with(|s| s.display.laptop_battery())
}
pub fn on_battery() -> bool {
    with(|s| s.on_battery)
}
pub fn known() -> bool {
    with(|s| s.known)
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
    let (available, on_battery, d) = with(|s| (s.display.laptop_battery(), s.on_battery, s.display.clone()));
    let percent = d.percent.clamp(0.0, 100.0).round() as i64;
    let tone = match (on_battery, percent) {
        (false, _) => "success",
        (_, p) if p <= critical => "error",
        (_, p) if p <= low => "warning",
        _ => "accent",
    };
    let alert: SharedString = if available && matches!(tone, "warning" | "error") { tone.into() } else { SharedString::new() };
    let resting = !on_battery && matches!(d.state, FULL | PENDING_CHARGE);
    let bar: SharedString = if available && !resting { format!("{percent}%").into() } else { SharedString::new() };
    let icon = match percent {
        _ if !available => "battery",
        _ if !on_battery => "battery-charging",
        91.. => "battery-full",
        66.. => "battery-high",
        36.. => "battery-medium",
        11.. => "battery-low",
        _ => "battery-empty",
    };
    let detail: SharedString = match d.state {
        FULL => "Fully charged".into(),
        CHARGING if d.to_full > 0 => format!("Charging · full in {}", minutes(d.to_full)).into(),
        CHARGING => "Charging".into(),
        _ if !on_battery => "Plugged in, not charging".into(),
        _ if d.to_empty > 0 => format!("{} left", minutes(d.to_empty)).into(),
        _ => "On battery".into(),
    };
    let watts: SharedString = match d.rate.abs() {
        w if w < 0.1 => SharedString::new(),
        w if d.state == CHARGING => format!("Charging at {w:.1} W").into(),
        w => format!("Using {w:.1} W").into(),
    };
    windows::publish("power.battery", move |w| {
        crate::slint_set!(w.global::<crate::Power>(),
            set_battery_available => available, set_on_battery => on_battery, set_percent => percent as i32,
            set_battery_icon => icon.into(), set_tone => tone.into(), set_battery_alert_tone => alert.clone(),
            set_battery_bar_text => bar.clone(), set_detail => detail.clone(), set_watts => watts.clone(), set_low_level => low as i32,
        );
    });
}

fn warn() {
    let cfg = settings::get();
    let (low, critical) = (cfg.battery.low_level, cfg.battery.critical_level);
    let (was, d, on_battery) = with(|s| (s.warned, s.display.clone(), s.on_battery));
    if !d.laptop_battery() {
        return;
    }
    let percent = d.percent.clamp(0.0, 100.0).round() as i64;
    let now = match was {
        _ if !on_battery => Warned::None,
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
        Warned::Critical => crate::notifications::notice("battery", "Battery critically low", &body, true, true),
    }
}

/// What a reading changed: the power source, and whether there is a battery.
struct Changed {
    source: bool,
    available: bool,
}

fn update(change: impl FnOnce(&mut State)) -> Changed {
    with(|s| {
        let (on_battery, available, known) = (s.on_battery, s.display.laptop_battery(), s.known);
        change(s);
        s.known = true;
        Changed { source: !known || s.on_battery != on_battery, available: s.display.laptop_battery() != available }
    })
}

fn react(changed: Changed) {
    warn();
    publish();
    if changed.source {
        super::on_battery_changed();
    }
    if changed.available {
        super::lid::follow();
    }
}

async fn read(conn: &Connection) -> Changed {
    let on_battery = bus::property::<bool>(conn, UPOWER, UPOWER_PATH, UPOWER, "OnBattery").await.unwrap_or(false);
    let props = bus::properties(conn, UPOWER, DISPLAY, DEVICE).await.unwrap_or_default();
    update(|s| {
        s.on_battery = on_battery;
        s.display = Device::default();
        s.display.update(&props);
    })
}

fn properties(msg: &Message) -> Option<(String, bus::Props)> {
    let (_, props) = bus::changed(msg)?;
    Some((msg.header().path()?.to_string(), props))
}

async fn follow(react: fn(Changed)) -> zbus::Result<()> {
    let conn = bus::system().await?;
    let upower = bus::signals(&conn, |r| bus::changes(r.sender(UPOWER)?.path(UPOWER_PATH)?)).await?;
    let display = bus::signals(&conn, |r| bus::changes(r.sender(UPOWER)?.path(DISPLAY)?)).await?;
    let (mut owner, mut owner_changes) = bus::Owner::follow(&conn, UPOWER).await?;
    react(read(&conn).await);
    let mut streams = [upower, display];
    while let Some(msg) = bus::next_owned(&mut owner_changes, &mut streams).await {
        if !owner.heard(&msg) {
            continue;
        }
        if bus::owner_changed(&msg) {
            react(read(&conn).await);
        } else if let Some((path, props)) = properties(&msg) {
            react(update(|s| match path.as_str() {
                DISPLAY => s.display.update(&props),
                _ => s.on_battery = bus::get(&props, "OnBattery").unwrap_or(s.on_battery),
            }));
        }
    }
    Ok(())
}

fn publish_devices() {
    let (health, items) = with(|s| {
        let health = s.devices.iter().map(|(_, d)| d).find(|d| d.laptop_battery() && d.capacity > 0.0).map_or(-1, |d| d.capacity.round() as i32);
        let items: Vec<PeripheralBattery> = s
            .devices
            .iter()
            .map(|(_, d)| d)
            .filter(|d| !d.power_supply && d.kind != LINE_POWER && d.percent > 0.0)
            .map(|d| {
                let (_, kind, icon) = KINDS.iter().find(|(k, ..)| *k == d.kind).copied().unwrap_or((0, "Device", "battery"));
                let name = if d.model.trim().is_empty() { kind } else { d.model.trim() };
                PeripheralBattery { name: name.into(), icon: icon.into(), percent: d.percent.round() as i32 }
            })
            .collect();
        (health, items)
    });
    PERIPHERALS.with(|m| crate::components::sync_rows(m, items));
    windows::publish("power.devices", move |w| w.global::<crate::Power>().set_health(health));
}

async fn read_device(conn: &Connection, path: &str) -> Option<Device> {
    let props = bus::properties(conn, UPOWER, path, DEVICE).await.ok()?;
    let mut device = Device::default();
    device.update(&props);
    Some(device)
}

async fn follow_devices() -> zbus::Result<()> {
    let conn = bus::system().await?;
    let changes = bus::signals(&conn, |r| bus::changes(r.sender(UPOWER)?.path_namespace("/org/freedesktop/UPower/devices")?)).await?;
    let added = bus::signals(&conn, |r| r.sender(UPOWER)?.path(UPOWER_PATH)?.interface(UPOWER)?.member("DeviceAdded")).await?;
    let removed = bus::signals(&conn, |r| r.sender(UPOWER)?.path(UPOWER_PATH)?.interface(UPOWER)?.member("DeviceRemoved")).await?;
    let mut devices = Vec::new();
    for path in bus::call::<Vec<OwnedObjectPath>>(&conn, UPOWER, UPOWER_PATH, UPOWER, "EnumerateDevices", &()).await? {
        if let Some(device) = read_device(&conn, &path).await {
            devices.push((path.to_string(), device));
        }
    }
    with(|s| s.devices = devices);
    publish_devices();
    let mut signals = changes.or(added).or(removed);
    while let Some(Ok(msg)) = signals.next().await {
        match msg.header().member().map_or("", |m| m.as_str()) {
            "PropertiesChanged" => {
                let Some((path, props)) = properties(&msg) else { continue };
                with(|s| s.devices.iter_mut().filter(|(p, _)| *p == path).for_each(|(_, d)| d.update(&props)));
            }
            member => {
                let Ok(path) = msg.body().deserialize::<OwnedObjectPath>() else { continue };
                let device = if member == "DeviceAdded" { read_device(&conn, &path).await } else { None };
                with(|s| {
                    s.devices.retain(|(p, _)| p != path.as_str());
                    s.devices.extend(device.map(|d| (path.to_string(), d)));
                });
            }
        }
        publish_devices();
    }
    Ok(())
}

fn panel_shown(shown: bool) {
    let task = shown.then(|| {
        crate::core::spawn(async {
            if let Err(e) = follow_devices().await {
                eprintln!("speshell: UPower devices: {e}");
            }
        })
    });
    drop(with(|s| std::mem::replace(&mut s.panel, task)));
}

pub fn describe() -> String {
    with(|s| {
        let d = &s.display;
        let devices: Vec<String> = s.devices.iter().map(|(_, d)| format!("{}:{}", d.model, d.percent.round())).collect();
        format!(
            "available={}, on_battery={}, percent={}, state={}, to_empty={}, to_full={}, rate={:.1}, warned={:?}, following_devices={}, devices=[{}]",
            d.laptop_battery(),
            s.on_battery,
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

/// Follows UPower, or takes the system as plugged in without it.
fn run(react: fn(Changed)) {
    if !bus::system_enabled() {
        return react(update(|_| {}));
    }
    let _ = slint::spawn_local(async move {
        if let Err(e) = follow(react).await {
            eprintln!("speshell: UPower: {e}");
            react(update(|_| {}));
        }
    });
}

/// For the login: no notices, panel or lid, only the power source.
pub fn start_login() {
    run(|changed| {
        if changed.source {
            super::apply();
            super::idle::sync();
        }
    });
}

pub fn start() {
    let model = PERIPHERALS.with(Rc::clone);
    windows::publish("power.devices.model", move |w| w.global::<crate::Power>().set_peripherals(ModelRc::from(model.clone())));
    settings::on_change(|_| {
        warn();
        publish();
    });
    crate::bar::panels::register("battery", panel_shown);
    run(react);
}
