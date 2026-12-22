//! Bluetooth through BlueZ, on its first adapter: power, a scan that ends by itself, pairing that
//! goes on to trust and connect, and the devices' charge.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use slint::VecModel;

use crate::bar::panels;
use crate::core::{
    bus::{self, Follow, Mirror, Part},
    ipc, windows,
};
use crate::{BluetoothState, BtDevice};

const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";

/// What a device was asked to do and hasn't answered.
#[derive(Clone, Copy, PartialEq)]
enum Busy {
    Pairing,
    Connecting,
    Disconnecting,
}

#[derive(Default)]
struct State {
    busy: HashMap<String, Busy>,
    pair_failed: Option<String>,
    follow: Option<Follow>,
}

thread_local! {
    static BLUEZ: Mirror = Mirror::new("org.bluez", "/");
    static STATE: RefCell<State> = RefCell::default();
    static LISTS: [Rc<VecModel<BtDevice>>; 3] = Default::default();
    static SCAN_END: slint::Timer = slint::Timer::default();
}

fn bluez() -> Mirror {
    BLUEZ.with(Clone::clone)
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

struct Adapter {
    path: String,
    powered: bool,
    discovering: bool,
}

fn adapter() -> Option<Adapter> {
    let (path, props) = bluez().each(ADAPTER).into_iter().next()?;
    let on = |name| bus::get(&props, name).unwrap_or(false);
    Some(Adapter { path, powered: on("Powered"), discovering: on("Discovering") })
}

struct Device {
    path: String,
    name: String,
    address: String,
    icon: String,
    paired: bool,
    connected: bool,
    battery: Option<u8>,
}

/// The adapter's devices.
fn devices() -> Vec<Device> {
    let (bluez, adapter) = (bluez(), adapter().map(|a| a.path));
    let mine = bluez.each(DEVICE).into_iter().filter(|(_, props)| adapter.is_some() && bus::text(props, "Adapter") == adapter);
    mine.map(|(path, props)| {
        let text = |name| bus::text(&props, name).filter(|t| !t.is_empty());
        let address = text("Address").unwrap_or_default();
        Device {
            name: text("Alias").or_else(|| text("Name")).unwrap_or_else(|| address.clone()),
            address,
            icon: text("Icon").unwrap_or_default(),
            paired: bus::get(&props, "Paired").unwrap_or(false),
            connected: bus::get(&props, "Connected").unwrap_or(false),
            battery: bluez.get(&path, BATTERY, "Percentage"),
            path,
        }
    })
    .collect()
}

pub fn available() -> bool {
    adapter().is_some()
}

fn heard() {
    let devices = devices();
    let paired: Vec<String> = with(|s| {
        s.busy.retain(|path, _| devices.iter().any(|d| d.path == *path));
        s.pair_failed.take_if(|path| !devices.iter().any(|d| d.path == *path));
        devices.into_iter().filter(|d| d.paired && s.busy.get(&d.path) == Some(&Busy::Pairing)).map(|d| d.path).collect()
    });
    for path in paired {
        bluez().put(&path, DEVICE, "Trusted", true);
        run(path, "Connect", Busy::Connecting);
    }
    publish();
}

fn device_icon(icon: &str) -> &'static str {
    match icon {
        i if i.starts_with("audio-head") => "device-headphones",
        i if i.starts_with("audio") => "device-speaker",
        "input-gaming" => "device-gamepad",
        "input-keyboard" => "device-keyboard",
        "input-mouse" | "input-tablet" => "device-mouse",
        "phone" => "device-phone",
        "computer" => "device-laptop",
        i if i.contains("watch") => "device-watch",
        _ => "bluetooth",
    }
}

fn row(s: &State, d: &Device) -> BtDevice {
    let (busy, failed) = (s.busy.get(&d.path), s.pair_failed.as_ref() == Some(&d.path));
    let detail = match busy {
        Some(Busy::Pairing) => "Pairing…".into(),
        _ if failed => "Could not pair".into(),
        Some(Busy::Connecting) => "Connecting…".into(),
        Some(Busy::Disconnecting) => "Disconnecting…".into(),
        None => {
            let state = match (d.connected, d.paired) {
                (true, _) => "Connected",
                (_, true) => "Paired",
                _ => "Available",
            };
            d.battery.map_or(state.into(), |b| format!("{state} · Battery {b}%"))
        }
    };
    BtDevice {
        path: d.path.as_str().into(),
        name: d.name.as_str().into(),
        detail: detail.into(),
        icon: device_icon(&d.icon).into(),
        battery: d.battery.map_or(-1, i32::from),
        connected: d.connected,
        paired: d.paired,
        pairing: busy == Some(&Busy::Pairing),
        busy: busy.is_some(),
        failed,
    }
}

fn publish() {
    let mut devices = devices();
    devices.sort_by_key(|d| d.name.to_lowercase());
    let rows = |list: fn(&Device) -> bool| with(|s| devices.iter().filter(|d| list(d)).map(|d| row(s, d)).collect());
    let lists = [rows(|d| d.connected), rows(|d| !d.connected && d.paired), rows(|d| !d.connected && !d.paired)];
    LISTS.with(|models| models.iter().zip(lists).for_each(|(model, rows)| crate::components::sync_rows(model, rows)));
    let adapter = adapter();
    let state = BluetoothState {
        available: adapter.is_some(),
        enabled: adapter.as_ref().is_some_and(|a| a.powered),
        scanning: adapter.as_ref().is_some_and(|a| a.discovering),
        any_busy: with(|s| !s.busy.is_empty()),
    };
    windows::publish("bluetooth", move |w| w.global::<crate::Bluetooth>().set_state(state.clone()));
}

fn set_enabled(on: bool) {
    if !on {
        stop_scan();
    }
    if let Some(adapter) = adapter() {
        bluez().put(&adapter.path, ADAPTER, "Powered", on);
    }
}

fn start_scan() {
    if let Some(adapter) = adapter().filter(|a| a.powered && !a.discovering) {
        bluez().tell(&adapter.path, ADAPTER, "StartDiscovery", ());
        SCAN_END.with(|t| t.start(slint::TimerMode::SingleShot, Duration::from_secs(20), stop_scan));
    }
}

fn stop_scan() {
    SCAN_END.with(slint::Timer::stop);
    if let Some(adapter) = adapter().filter(|a| a.discovering) {
        bluez().tell(&adapter.path, ADAPTER, "StopDiscovery", ());
    }
}

fn toggle_scan() {
    if adapter().is_some_and(|a| a.discovering) { stop_scan() } else { start_scan() }
}

fn connect(path: &str, on: bool) {
    let Some(device) = devices().into_iter().find(|d| d.path == path) else { return };
    let pairing = with(|s| {
        s.pair_failed = None;
        s.busy.values().any(|b| *b == Busy::Pairing)
    });
    match (on, device.paired) {
        (false, _) => run(device.path, "Disconnect", Busy::Disconnecting),
        (true, true) => run(device.path, "Connect", Busy::Connecting),
        (true, false) if pairing => publish(),
        (true, false) => run(device.path, "Pair", Busy::Pairing),
    }
}

/// Calls a device's method, showing it busy until the answer. A device that says it is paired
/// goes on to connect before that.
fn run(path: String, method: &'static str, busy: Busy) {
    with(|s| s.busy.insert(path.clone(), busy));
    publish();
    let _ = slint::spawn_local(async move {
        let done = bluez().call::<()>(&path, DEVICE, method, &()).await;
        with(|s| {
            if s.busy.get(&path) == Some(&busy) {
                s.busy.remove(&path);
                s.pair_failed = (busy == Busy::Pairing && done.is_err()).then_some(path);
            }
        });
        publish();
    });
}

fn cancel_pairing() {
    if let Some(path) = with(|s| s.busy.iter().find(|(_, b)| **b == Busy::Pairing).map(|(path, _)| path.clone())) {
        bluez().tell(&path, DEVICE, "CancelPairing", ());
    }
}

fn command(args: &str) -> Option<String> {
    let (verb, rest) = args.trim().split_once(' ').unwrap_or((args.trim(), ""));
    let rest = rest.trim();
    let adapter = adapter();
    if !matches!(verb, "" | "panel" | "status") && adapter.is_none() {
        return Some("error: no bluetooth adapter here".into());
    }
    match verb {
        "" | "panel" if adapter.is_some() => panels::toggle_on_focused("bluetooth"),
        "" | "panel" => return Some("error: no bluetooth panel here".into()),
        "status" => {
            let (devices, on) = (devices(), |f: fn(&Adapter) -> bool| adapter.as_ref().is_some_and(f));
            return Some(format!(
                "adapter={}, powered={}, discovering={}, devices={}, connected={}",
                adapter.is_some(),
                on(|a| a.powered),
                on(|a| a.discovering),
                devices.len(),
                devices.iter().filter(|d| d.connected).count()
            ));
        }
        "on" => set_enabled(true),
        "off" => set_enabled(false),
        "toggle" => set_enabled(!adapter.is_some_and(|a| a.powered)),
        "scan" => match rest {
            "on" | "start" => start_scan(),
            "off" | "stop" => stop_scan(),
            "" | "toggle" => toggle_scan(),
            _ => return None,
        },
        "connect" | "disconnect" => {
            let named = |d: &Device| [&d.address, &d.name, &d.path].iter().any(|t| t.to_lowercase() == rest.to_lowercase());
            match devices().into_iter().find(named) {
                Some(device) => connect(&device.path, verb == "connect"),
                None => return Some(format!("error: no bluetooth device matching {rest}")),
            }
        }
        "cancel" => cancel_pairing(),
        _ => return None,
    }
    Some("ok".into())
}

pub const COMMAND: ipc::Command =
    ipc::Command::new("bluetooth", "[panel | status | on | off | toggle | scan [on|off|toggle] | connect DEV | disconnect DEV | cancel]", command);

pub fn start() {
    windows::publish("bluetooth.actions", |w| {
        let [connected, paired, nearby] = LISTS.with(Clone::clone);
        crate::slint_set!(w.global::<crate::Bluetooth>(),
            set_connected => connected.into(), set_paired => paired.into(), set_nearby => nearby.into(),
            on_set_enabled => set_enabled, on_toggle_scan => toggle_scan,
            on_connect => |path, on| connect(&path, on), on_cancel_pairing => cancel_pairing,
        );
    });
    panels::register("bluetooth", |shown| {
        if !shown {
            stop_scan();
        }
    });
    let parts = [ADAPTER, DEVICE, BATTERY].map(|iface| Part::Under("/org/bluez", iface)).into();
    let follow = bluez().follow(parts, |_| heard());
    with(|s| s.follow = Some(follow));
}
