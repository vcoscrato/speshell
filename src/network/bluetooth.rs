//! Bluetooth through BlueZ, on its first adapter: power, a scan that ends by itself, pairing that
//! goes on to trust and connect, and the devices' charge.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use slint::VecModel;

use crate::bar::panels;
use crate::core::{
    bus::{self, Follow, Mirror, Part},
    ipc, windows,
};
use crate::launcher::Ask;
use crate::notifications::osd;
use crate::{BluetoothState, BtDevice, PanelName};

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

impl Busy {
    /// Whether it still isn't so, after it failed.
    fn wanting(self, d: &Device) -> bool {
        match self {
            Busy::Pairing => !d.paired,
            Busy::Connecting => !d.connected,
            Busy::Disconnecting => d.connected,
        }
    }
}

#[derive(Default)]
struct State {
    busy: HashMap<String, Busy>,
    /// The last thing that went wrong, and with which device.
    failed: Option<(String, Busy)>,
    panel: bool,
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
fn devices(adapter: Option<&Adapter>) -> Vec<Device> {
    let (bluez, adapter) = (bluez(), adapter.map(|a| a.path.as_str()));
    let mine = bluez.each(DEVICE).into_iter().filter(|(_, props)| adapter.is_some() && bus::text(props, "Adapter").as_deref() == adapter);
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

fn available() -> bool {
    adapter().is_some()
}

fn heard() {
    let adapter = adapter();
    let devices = devices(adapter.as_ref());
    let paired: Vec<String> = with(|s| {
        s.busy.retain(|path, _| devices.iter().any(|d| d.path == *path));
        s.failed.take_if(|(path, what)| !devices.iter().any(|d| d.path == *path && what.wanting(d)));
        devices.iter().filter(|d| d.paired && s.busy.get(&d.path) == Some(&Busy::Pairing)).map(|d| d.path.clone()).collect()
    });
    for path in paired {
        bluez().put(&path, DEVICE, "Trusted", true);
        run(path, "Connect", Busy::Connecting);
    }
    publish_with(adapter, Some(devices));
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
    let busy = s.busy.get(&d.path);
    let failed = s.failed.as_ref().filter(|(path, _)| busy.is_none() && *path == d.path).map(|(_, what)| what);
    let detail = match (busy, failed) {
        (Some(Busy::Pairing), _) => "Pairing…",
        (Some(Busy::Connecting), _) => "Connecting…",
        (Some(Busy::Disconnecting), _) => "Disconnecting…",
        (None, Some(Busy::Pairing)) => "Could not pair",
        (None, Some(Busy::Connecting)) => "Could not connect",
        (None, Some(Busy::Disconnecting)) => "Could not disconnect",
        (None, None) => "",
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
        failed: failed.is_some(),
    }
}

fn publish() {
    publish_with(adapter(), None);
}

fn publish_with(adapter: Option<Adapter>, cached: Option<Vec<Device>>) {
    if with(|s| s.panel) {
        let mut devices = cached.unwrap_or_else(|| devices(adapter.as_ref()));
        devices.sort_by_key(|d| d.name.to_lowercase());
        let rows = |list: fn(&Device) -> bool| with(|s| devices.iter().filter(|d| list(d)).map(|d| row(s, d)).collect());
        let lists = [rows(|d| d.connected), rows(|d| !d.connected && d.paired), rows(|d| !d.connected && !d.paired)];
        LISTS.with(|models| models.iter().zip(lists).for_each(|(model, rows)| crate::components::sync_rows(model, rows)));
    }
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
    // Also for a scan that BlueZ has yet to tell of; without one, it only refuses.
    if let Some(adapter) = adapter() {
        bluez().tell(&adapter.path, ADAPTER, "StopDiscovery", ());
    }
}

fn toggle_scan() {
    if adapter().is_some_and(|a| a.discovering) { stop_scan() } else { start_scan() }
}

fn connect(path: &str, on: bool) {
    let Some(device) = devices(adapter().as_ref()).into_iter().find(|d| d.path == path) else { return };
    let pairing = with(|s| {
        s.failed.take_if(|(failed, _)| *failed == device.path);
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
        tell(&path, busy, done.is_ok());
        with(|s| {
            if s.busy.get(&path) == Some(&busy) {
                s.busy.remove(&path);
                if done.is_err() {
                    s.failed = Some((path, busy));
                }
            }
        });
        heard();
    });
}

/// Says how it went, unless the panel shows it.
fn tell(path: &str, busy: Busy, done: bool) {
    let Some(device) = devices(adapter().as_ref()).into_iter().find(|d| d.path == path).filter(|_| !with(|s| s.panel)) else { return };
    let how = match (busy, done) {
        (Busy::Pairing, _) => return,
        (Busy::Connecting, true) => "Connected",
        (Busy::Connecting, false) => "Could not connect",
        (Busy::Disconnecting, true) => "Disconnected",
        (Busy::Disconnecting, false) => "Could not disconnect",
    };
    osd::show(device_icon(&device.icon), &device.name, how);
}

/// What the launcher finds: the paired devices.
pub fn asks() -> Vec<Ask> {
    let adapter = adapter().filter(|a| a.powered);
    let ask = |d: Device| {
        let (icon, on) = (device_icon(&d.icon), d.connected);
        let (does, about) = if on { ("Disconnect", "Connected by Bluetooth") } else { ("Connect", "Bluetooth") };
        let switch = move || {
            if !with(|s| s.busy.contains_key(&d.path)) {
                connect(&d.path, !on);
            }
            Ok(())
        };
        Ask::new(icon, d.name, does, switch).about(about).words(format!("bluetooth {}", icon.replace('-', " ")))
    };
    devices(adapter.as_ref()).into_iter().filter(|d| d.paired).map(ask).collect()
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
    if !matches!(verb, "" | "status") && adapter.is_none() {
        return Some("error: no bluetooth adapter here".into());
    }
    match verb {
        "" | "status" => {
            let (devices, on) = (devices(adapter.as_ref()), |f: fn(&Adapter) -> bool| adapter.as_ref().is_some_and(f));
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
            match devices(adapter.as_ref()).into_iter().find(named) {
                Some(device) => connect(&device.path, verb == "connect"),
                None => return Some(format!("error: no bluetooth device matching {rest}")),
            }
        }
        "cancel" => cancel_pairing(),
        _ => return None,
    }
    Some("ok".into())
}

pub const PANEL: panels::Panel = panels::Panel {
    name: PanelName::Bluetooth,
    id: "bluetooth",
    title: "Bluetooth",
    icon: "bluetooth",
    description: "Connect and pair devices",
    words: "pair devices headphones",
    available,
    shown,
};

fn shown(shown: bool) {
    with(|s| s.panel = shown);
    if shown { publish() } else { stop_scan() }
}

pub const COMMAND: ipc::Command =
    ipc::Command::new("bluetooth", "[status | on | off | toggle | scan [on|off|toggle] | connect DEV | disconnect DEV | cancel]", command);

pub fn start() {
    windows::publish("bluetooth.actions", |w| {
        let [connected, paired, nearby] = LISTS.with(Clone::clone);
        crate::slint_set!(w.global::<crate::Bluetooth>(),
            set_connected => connected.into(), set_paired => paired.into(), set_nearby => nearby.into(),
            on_set_enabled => set_enabled, on_toggle_scan => toggle_scan,
            on_connect => |path, on| connect(&path, on), on_cancel_pairing => cancel_pairing,
        );
    });
    let parts = [ADAPTER, DEVICE, BATTERY].map(|iface| Part::Under("/org/bluez", iface)).into();
    let follow = bluez().follow(parts, |_| heard());
    with(|s| s.follow = Some(follow));
}
