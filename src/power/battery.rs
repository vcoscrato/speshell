//! The battery, through UPower: the charge and what it does, from UPower's display device
//! (its sum of the laptop's batteries), taken from that device's own PropertiesChanged; a
//! warning as it runs low; and, while the Battery panel shows, the laptop battery's health and
//! the charge of other devices, as a mouse's or headphones'.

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

// UPower's Device.Type and Device.State.
const LINE_POWER: u32 = 1;
const BATTERY: u32 = 2;
const CHARGING: u32 = 1;
const FULL: u32 = 4;
const PENDING_CHARGE: u32 = 5;

/// The device types other devices are named and drawn by.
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

/// A UPower device, as much of it as Speshell shows.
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
    /// Takes in what GetAll or PropertiesChanged says of it.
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

#[derive(Clone, Copy, PartialEq, Debug)]
enum Warned {
    None,
    Low,
    Critical,
}

struct State {
    /// Whether UPower's word is in yet (or it can't be had); the power mode waits for it.
    known: bool,
    on_battery: bool,
    /// UPower's display device: the laptop's battery, when it is one.
    display: Device,
    /// The warning given this discharge.
    warned: Warned,
    /// The other devices by path, read while the Battery panel shows (and kept after, so it
    /// shows them at once next time).
    devices: Vec<(String, Device)>,
    /// What reads and follows them while it shows.
    panel: Option<Task>,
    peripherals: Rc<VecModel<PeripheralBattery>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        known: false,
        on_battery: false,
        display: Device::default(),
        warned: Warned::None,
        devices: Vec::new(),
        panel: None,
        peripherals: Rc::new(VecModel::default()),
    });
}

/// Whether the machine has a laptop battery.
pub fn available() -> bool {
    STATE.with(|s| s.borrow().display.laptop_battery())
}

pub fn on_battery() -> bool {
    STATE.with(|s| s.borrow().on_battery)
}

pub fn known() -> bool {
    STATE.with(|s| s.borrow().known)
}

/// "2 h 5 min", to the minute, or "" when unknown.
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

/// What the bar and the Battery panel show of the charge.
fn publish() {
    let cfg = settings::get();
    let (low, critical) = (cfg.battery.low_level, cfg.battery.critical_level);
    let (available, on_battery, d) = STATE.with(|s| {
        let s = s.borrow();
        (s.display.laptop_battery(), s.on_battery, s.display.clone())
    });
    let percent = d.percent.clamp(0.0, 100.0);
    let tone = if !on_battery {
        "success"
    } else if percent <= critical as f64 {
        "error"
    } else if percent <= low as f64 {
        "warning"
    } else {
        "accent"
    };
    let alert: SharedString = if available && matches!(tone, "warning" | "error") { tone.into() } else { SharedString::new() };
    // Plugged in and not charging: full, or held at a charge limit.
    let resting = !on_battery && matches!(d.state, FULL | PENDING_CHARGE);
    let bar: SharedString = if available && !resting { format!("{}%", percent.round()).into() } else { SharedString::new() };
    let icon = match percent {
        _ if !available => "battery",
        _ if !on_battery => "battery-charging",
        p if p > 90.0 => "battery-full",
        p if p > 65.0 => "battery-high",
        p if p > 35.0 => "battery-medium",
        p if p > 10.0 => "battery-low",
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
        let g = w.global::<crate::Power>();
        g.set_battery_available(available);
        g.set_on_battery(on_battery);
        g.set_percent(percent.round() as i32);
        g.set_battery_icon(icon.into());
        g.set_tone(tone.into());
        g.set_battery_alert_tone(alert.clone());
        g.set_battery_bar_text(bar.clone());
        g.set_detail(detail.clone());
        g.set_watts(watts.clone());
        g.set_low_level(low as i32);
    });
}

/// Notifies once a discharge as the charge reaches `[Battery] lowLevel`, then
/// `criticalLevel`; plugging in takes the warning back.
fn warn() {
    let cfg = settings::get();
    let (low, critical) = (cfg.battery.low_level, cfg.battery.critical_level);
    let (was, d, on_battery) = STATE.with(|s| {
        let s = s.borrow();
        (s.warned, s.display.clone(), s.on_battery)
    });
    if !d.laptop_battery() {
        return;
    }
    let percent = d.percent.round() as i64;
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
    STATE.with(|s| s.borrow_mut().warned = now);
    let left = minutes(d.to_empty);
    let body = if left.is_empty() { format!("{percent}% left. Plug in soon.") } else { format!("{percent}% left, about {left}. Plug in soon.") };
    match now {
        Warned::None => crate::notifications::dismiss_notice("battery"),
        Warned::Low => crate::notifications::notice("battery", "Battery low", &body, false, false),
        // It shows through Do Not Disturb.
        Warned::Critical => crate::notifications::notice("battery", "Battery critically low", &body, true, true),
    }
}

/// Takes in a change to UPower's word, and passes on what follows from it.
fn changed(change: impl FnOnce(&mut State)) {
    let (was, on_battery, available) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let was = (s.on_battery, s.display.laptop_battery(), s.known);
        change(&mut s);
        s.known = true;
        (was, s.on_battery, s.display.laptop_battery())
    });
    warn();
    publish();
    if was.0 != on_battery || !was.2 {
        super::on_battery_changed();
    }
    if was.1 != available {
        super::lid::follow();
    }
}

async fn read(conn: &Connection) {
    let on_battery = bus::property::<bool>(conn, UPOWER, UPOWER_PATH, UPOWER, "OnBattery").await.unwrap_or(false);
    let props = bus::properties(conn, UPOWER, DISPLAY, DEVICE).await.unwrap_or_default();
    changed(|s| {
        s.on_battery = on_battery;
        s.display = Device::default();
        s.display.update(&props);
    });
}

/// A PropertiesChanged's path and what changed.
fn properties(msg: &Message) -> Option<(String, bus::Props)> {
    let (_, props) = bus::changed(msg)?;
    Some((msg.header().path()?.to_string(), props))
}

async fn follow() -> zbus::Result<()> {
    let conn = bus::system().await?;
    let upower = bus::signals(&conn, |r| bus::changes(r.sender(UPOWER)?.path(UPOWER_PATH)?)).await?;
    let display = bus::signals(&conn, |r| bus::changes(r.sender(UPOWER)?.path(DISPLAY)?)).await?;
    // What it says sets idling going, and sleep with it: only UPower's word counts.
    let (mut owner, owner_changes) = bus::Owner::follow(&conn, UPOWER).await?;
    read(&conn).await;
    let mut signals = upower.or(display).or(owner_changes);
    while let Some(msg) = signals.next().await {
        let Ok(msg) = msg else { continue };
        if !owner.heard(&msg) {
            continue;
        }
        if bus::owner_changed(&msg) {
            read(&conn).await;
        } else if let Some((path, props)) = properties(&msg) {
            changed(|s| match path.as_str() {
                DISPLAY => s.display.update(&props),
                _ => s.on_battery = bus::get(&props, "OnBattery").unwrap_or(s.on_battery),
            });
        }
    }
    Ok(())
}

// ── The Battery panel's devices ──

/// The laptop battery's health and the other devices' charge, to the panel.
fn publish_devices() {
    let (health, items) = STATE.with(|s| {
        let s = s.borrow();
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
        s.peripherals.set_vec(items);
        (health, s.peripherals.clone())
    });
    windows::publish("power.devices", move |w| {
        let g = w.global::<crate::Power>();
        g.set_health(health);
        g.set_peripherals(ModelRc::from(items.clone()));
    });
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
    STATE.with(|s| s.borrow_mut().devices = devices);
    publish_devices();
    let mut signals = changes.or(added).or(removed);
    while let Some(msg) = signals.next().await {
        let Ok(msg) = msg else { continue };
        match msg.header().member().map_or("", |m| m.as_str()) {
            "PropertiesChanged" => {
                let Some((path, props)) = properties(&msg) else { continue };
                STATE.with(|s| s.borrow_mut().devices.iter_mut().filter(|(p, _)| *p == path).for_each(|(_, d)| d.update(&props)));
            }
            member => {
                let Ok(path) = msg.body().deserialize::<OwnedObjectPath>() else { continue };
                let device = if member == "DeviceAdded" { read_device(&conn, &path).await } else { None };
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    s.devices.retain(|(p, _)| p != path.as_str());
                    s.devices.extend(device.map(|d| (path.to_string(), d)));
                });
            }
        }
        publish_devices();
    }
    Ok(())
}

/// The Battery panel showed or went: its devices are read and followed only while it shows.
fn panel_shown(shown: bool) {
    let task = shown.then(|| {
        crate::core::spawn(async {
            if let Err(e) = follow_devices().await {
                eprintln!("speshell: UPower devices: {e}");
            }
        })
    });
    // The old task, and its matches, end as it drops.
    let old = STATE.with(|s| std::mem::replace(&mut s.borrow_mut().panel, task));
    drop(old);
}

pub fn describe() -> String {
    STATE.with(|s| {
        let s = s.borrow();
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

pub fn start() {
    settings::on_change(|_| {
        warn();
        publish();
    });
    crate::bar::panels::register("battery", panel_shown);
    if !bus::system_enabled() {
        changed(|_| {});
        return;
    }
    let _ = slint::spawn_local(async {
        if let Err(e) = follow().await {
            eprintln!("speshell: UPower: {e}");
            changed(|_| {});
        }
    });
}
