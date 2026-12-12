//! The default Bluetooth adapter through BlueZ: on and off, discovery with a timeout,
//! connecting (pairing a new device first, then trusting it so it reconnects on its own),
//! and an icon for each kind of device. At rest it follows the adapter and the paired
//! devices only; the devices nearby are read and followed while the panel shows, and
//! discovery runs only when the user asks there, stopping when the panel closes.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    rc::Rc,
    time::Duration,
};

use slint::{ModelRc, VecModel};
use zbus::{Connection, zvariant::OwnedObjectPath};

use crate::BtDevice;
use crate::bar::panels;
use crate::core::{Task, bus, ipc, windows};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";

#[derive(Default)]
struct Device {
    name: String,
    address: String,
    icon: String,
    paired: bool,
    connected: bool,
    battery: Option<u8>,
}

impl Device {
    fn take(&mut self, iface: &str, props: &bus::Props) {
        if iface == BATTERY {
            self.battery = bus::get(props, "Percentage").or(self.battery);
            return;
        }
        let text = |key| bus::get::<String>(props, key);
        self.name = text("Alias").or_else(|| text("Name")).unwrap_or_else(|| std::mem::take(&mut self.name));
        self.address = text("Address").unwrap_or_else(|| std::mem::take(&mut self.address));
        self.icon = text("Icon").unwrap_or_else(|| std::mem::take(&mut self.icon));
        self.paired = bus::get(props, "Paired").unwrap_or(self.paired);
        self.connected = bus::get(props, "Connected").unwrap_or(self.connected);
    }
}

#[derive(PartialEq)]
enum Busy {
    Connecting,
    Disconnecting,
}

#[derive(Default)]
struct State {
    conn: Option<Connection>,
    adapter: Option<String>,
    powered: bool,
    discovering: bool,
    devices: BTreeMap<String, Device>,
    busy: HashMap<String, Busy>,
    /// The device a connect is pairing first, and the last one that failed to pair.
    pairing: Option<String>,
    pair_failed: Option<String>,
    following: Vec<Task>,
    /// The adapter's and paired devices' changes, by path; "" for every object's, while the
    /// panel shows.
    changes: HashMap<String, Task>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    static LISTS: [Rc<VecModel<BtDevice>>; 3] = Default::default();
    static TIMEOUT: slint::Timer = slint::Timer::default();
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn on_bus<F: Future<Output = ()> + 'static>(f: impl FnOnce(Connection) -> F) {
    if let Some(conn) = with(|s| s.conn.clone()) {
        let _ = slint::spawn_local(f(conn));
    }
}

pub fn available() -> bool {
    with(|s| s.adapter.is_some())
}

/// Takes in what an ObjectManager says of `path`: an adapter, a device, its battery.
fn take(s: &mut State, path: &str, ifaces: &HashMap<String, bus::Props>) {
    if let Some(props) = ifaces.get(ADAPTER).filter(|_| s.adapter.is_none() || s.adapter.as_deref() == Some(path)) {
        s.adapter = Some(path.into());
        s.powered = bus::get(props, "Powered").unwrap_or(false);
        s.discovering = bus::get(props, "Discovering").unwrap_or(false);
    }
    for iface in [DEVICE, BATTERY] {
        if let Some(props) = ifaces.get(iface) {
            s.devices.entry(path.into()).or_default().take(iface, props);
        }
    }
}

/// Reads BlueZ's objects; `load` follows them first, on the first read.
fn read() {
    let _ = slint::spawn_local(async {
        let Ok(conn) = bus::system().await else { return };
        if with(|s| s.following.is_empty()) {
            follow(&conn);
        }
        let objects = bus::objects(&conn, BLUEZ, "/").await.unwrap_or_default();
        with(|s| {
            s.conn = Some(conn);
            s.adapter = None;
            s.devices.clear();
            for (path, ifaces) in &objects {
                take(s, path.as_str(), ifaces);
            }
            // Devices of another adapter stay out.
            let adapter = s.adapter.clone().unwrap_or_default();
            s.devices.retain(|p, _| !adapter.is_empty() && p.starts_with(&adapter));
        });
        update();
    });
}

fn follow(conn: &Connection) {
    let following = vec![
        bus::follow(
            conn,
            |r| r.sender(BLUEZ)?.interface("org.freedesktop.DBus.ObjectManager"),
            |msg| {
                let member = msg.header().member().map(|m| m.to_string()).unwrap_or_default();
                if member == "InterfacesAdded" {
                    let Ok((path, ifaces)) = msg.body().deserialize::<(OwnedObjectPath, HashMap<String, bus::Props>)>() else { return };
                    with(|s| take(s, path.as_str(), &ifaces));
                } else if let Ok((path, ifaces)) = msg.body().deserialize::<(OwnedObjectPath, Vec<String>)>() {
                    with(|s| {
                        if s.adapter.as_deref() == Some(path.as_str()) && ifaces.iter().any(|i| i == ADAPTER) {
                            s.adapter = None;
                            s.devices.clear();
                        } else if ifaces.iter().any(|i| i == DEVICE) {
                            s.devices.remove(path.as_str());
                        }
                    });
                }
                update();
            },
        ),
        bus::follow(conn, |r| bus::owners(r)?.arg(0, BLUEZ), |_| read()),
    ];
    with(|s| s.following = following);
}

fn changed(msg: zbus::Message) {
    let (Some(path), Some((iface, props))) = (msg.header().path().map(|p| p.to_string()), bus::changed(&msg)) else { return };
    with(|s| {
        if iface == ADAPTER && s.adapter.as_deref() == Some(path.as_str()) {
            s.powered = bus::get(&props, "Powered").unwrap_or(s.powered);
            s.discovering = bus::get(&props, "Discovering").unwrap_or(s.discovering);
        } else if let Some(device) = s.devices.get_mut(&path) {
            device.take(&iface, &props);
        }
    });
    update();
}

/// Follows the adapter and the paired devices, or every object while the panel shows.
fn follow_changes() {
    let Some(conn) = with(|s| s.conn.clone()) else { return };
    let open = panels::showing() == "bluetooth";
    let wanted: Vec<String> = with(|s| {
        if open {
            return vec![String::new()];
        }
        s.adapter.iter().cloned().chain(s.devices.iter().filter(|(_, d)| d.paired).map(|(p, _)| p.clone())).collect()
    });
    with(|s| {
        s.changes.retain(|p, _| wanted.contains(p));
        for path in wanted {
            s.changes.entry(path).or_insert_with_key(|path| {
                let at = path.clone();
                bus::follow(
                    &conn,
                    |r| bus::changes(if at.is_empty() { r.sender(BLUEZ)?.path_namespace("/org/bluez")? } else { r.sender(BLUEZ)?.path(at)? }),
                    changed,
                )
            });
        }
    });
}

fn update() {
    let paired = with(|s| {
        if !s.discovering || !s.powered {
            TIMEOUT.with(slint::Timer::stop);
        }
        // The device being paired is, as its Pair call may not have answered yet.
        let path = s.pairing.clone().filter(|p| s.devices.get(p).is_some_and(|d| d.paired))?;
        s.pairing = None;
        Some(path)
    });
    if let Some(path) = paired {
        trust_and_connect(path);
    }
    follow_changes();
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

fn publish() {
    let (rows, available, powered, discovering, busy, count) = with(|s| {
        let row = |(path, d): (&String, &Device)| {
            let pairing = s.pairing.as_deref() == Some(path.as_str());
            let busy = s.busy.get(path);
            let failed = s.pair_failed.as_deref() == Some(path.as_str());
            let detail = match busy {
                _ if pairing => "Pairing…".into(),
                _ if failed => "Could not pair".into(),
                Some(Busy::Connecting) => "Connecting…".into(),
                Some(Busy::Disconnecting) => "Disconnecting…".into(),
                None => {
                    let state = if d.connected {
                        "Connected"
                    } else if d.paired {
                        "Paired"
                    } else {
                        "Available"
                    };
                    d.battery.map_or(state.into(), |b| format!("{state} · Battery {b}%"))
                }
            };
            BtDevice {
                path: path.as_str().into(),
                name: if d.name.is_empty() { d.address.as_str() } else { d.name.as_str() }.into(),
                detail: detail.into(),
                icon: device_icon(&d.icon).into(),
                connected: d.connected,
                paired: d.paired,
                pairing,
                busy: pairing || busy.is_some(),
                failed,
            }
        };
        let mut rows: [Vec<BtDevice>; 3] = Default::default();
        for entry in &s.devices {
            let r = row(entry);
            rows[if r.connected {
                0
            } else if r.paired {
                1
            } else {
                2
            }]
            .push(r);
        }
        for list in &mut rows {
            list.sort_by_key(|d| d.name.to_lowercase());
        }
        (rows, s.adapter.is_some(), s.powered, s.discovering, s.pairing.is_some() || !s.busy.is_empty(), s.devices.len() as i32)
    });
    let lists = LISTS.with(|l| l.clone());
    for (list, rows) in lists.iter().zip(rows) {
        crate::components::sync_rows(list, rows);
    }
    windows::publish("network.bt", move |w| {
        let g = w.global::<crate::Network>();
        g.set_bt_available(available);
        g.set_bt_bar_icon(if powered { "bluetooth" } else { "bluetooth-off" }.into());
        g.set_bt_enabled(powered);
        g.set_bt_scanning(discovering);
        g.set_bt_any_busy(busy);
        g.set_bt_device_count(count);
        g.set_bt_connected(ModelRc::from(lists[0].clone()));
        g.set_bt_paired(ModelRc::from(lists[1].clone()));
        g.set_bt_nearby(ModelRc::from(lists[2].clone()));
    });
}

// ── What the user does ──

fn adapter_call(method: &'static str) {
    let Some(adapter) = with(|s| s.adapter.clone()) else { return };
    on_bus(|conn| async move {
        let _ = bus::call::<()>(&conn, BLUEZ, &adapter, ADAPTER, method, &()).await;
    });
}

pub fn set_enabled(on: bool) {
    if !on {
        stop_discovery();
    }
    let Some(adapter) = with(|s| s.adapter.clone()) else { return };
    on_bus(|conn| async move {
        let _ = bus::set(&conn, BLUEZ, &adapter, ADAPTER, "Powered", on).await;
    });
}

pub fn start_discovery() {
    if with(|s| s.powered && !s.discovering) {
        adapter_call("StartDiscovery");
        TIMEOUT.with(|t| t.start(slint::TimerMode::SingleShot, Duration::from_secs(20), stop_discovery));
    }
}

pub fn stop_discovery() {
    TIMEOUT.with(slint::Timer::stop);
    if with(|s| s.discovering) {
        adapter_call("StopDiscovery");
    }
}

pub fn toggle_discovery() {
    if with(|s| s.discovering) { stop_discovery() } else { start_discovery() }
}

/// Connects a device, pairing it first when it isn't; or disconnects it.
pub fn connect(path: &str, on: bool) {
    let paired = with(|s| {
        s.pair_failed = None;
        s.devices.get(path).map(|d| d.paired)
    });
    match (on, paired) {
        (_, None) => {}
        (false, _) => call(path, "Disconnect", Some(Busy::Disconnecting)),
        (true, Some(true)) => call(path, "Connect", Some(Busy::Connecting)),
        (true, Some(false)) => {
            with(|s| s.pairing = Some(path.into()));
            let path = path.to_string();
            on_bus(|conn| async move {
                let paired = bus::call::<()>(&conn, BLUEZ, &path, DEVICE, "Pair", &()).await.is_ok();
                let settle = with(|s| {
                    if s.pairing.as_deref() != Some(path.as_str()) {
                        return false;
                    }
                    s.pairing = None;
                    if !paired {
                        s.pair_failed = Some(path.clone());
                    }
                    paired
                });
                if settle {
                    trust_and_connect(path);
                }
                update();
            });
        }
    }
    publish();
}

fn trust_and_connect(path: String) {
    on_bus(|conn| async move {
        let _ = bus::set(&conn, BLUEZ, &path, DEVICE, "Trusted", true).await;
        call(&path, "Connect", Some(Busy::Connecting));
    });
}

fn call(path: &str, method: &'static str, busy: Option<Busy>) {
    if let Some(busy) = busy {
        with(|s| s.busy.insert(path.into(), busy));
    }
    let path = path.to_string();
    on_bus(|conn| async move {
        let _ = bus::call::<()>(&conn, BLUEZ, &path, DEVICE, method, &()).await;
        with(|s| s.busy.remove(&path));
        update();
    });
}

pub fn cancel_pairing() {
    if let Some(path) = with(|s| s.pairing.clone()) {
        call(&path, "CancelPairing", None);
    }
}

/// The device a command names, by address, name, or path.
fn find(query: &str) -> Option<String> {
    let q = query.to_lowercase();
    with(|s| s.devices.iter().find(|(p, d)| d.address.to_lowercase() == q || d.name.to_lowercase() == q || p.to_lowercase() == q).map(|(p, _)| p.clone()))
}

fn command(args: &str) -> String {
    let (verb, rest) = args.trim().split_once(' ').unwrap_or((args.trim(), ""));
    let rest = rest.trim();
    if !matches!(verb, "" | "panel" | "status") && !available() {
        return "error: no bluetooth adapter here".into();
    }
    match verb {
        "" | "panel" if available() => panels::toggle_on_focused("bluetooth"),
        "" | "panel" => return "error: no bluetooth panel here".into(),
        "status" => {
            return with(|s| {
                let connected = s.devices.values().filter(|d| d.connected).count();
                format!(
                    "adapter={}, powered={}, discovering={}, devices={}, connected={connected}",
                    s.adapter.is_some(),
                    s.powered,
                    s.discovering,
                    s.devices.len()
                )
            });
        }
        "on" => set_enabled(true),
        "off" => set_enabled(false),
        "toggle" => set_enabled(!with(|s| s.powered)),
        "scan" => match rest {
            "on" | "start" => start_discovery(),
            "off" | "stop" => stop_discovery(),
            "" | "toggle" => toggle_discovery(),
            other => return format!("error: bluetooth scan takes on, off, or toggle, not {other}"),
        },
        "connect" | "disconnect" => match find(rest) {
            Some(path) => connect(&path, verb == "connect"),
            None => return format!("error: no bluetooth device matching {rest}"),
        },
        "cancel" => cancel_pairing(),
        other => return format!("error: unknown bluetooth command: {other}"),
    }
    "ok".into()
}

pub fn start() {
    ipc::register("bluetooth", "[panel|status|on|off|toggle|scan [on|off|toggle]|connect DEV|disconnect DEV|cancel]", command);
    panels::register("bluetooth", |shown| {
        if shown {
            read();
        } else {
            stop_discovery();
            follow_changes();
        }
    });
    read();
}
