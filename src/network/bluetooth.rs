//! Default Bluetooth adapter through BlueZ: power, discovery with timeout, pairing/trust,
//! and battery reporting.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    rc::Rc,
    time::Duration,
};

use slint::VecModel;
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
    pairing: Option<String>,
    pair_failed: Option<String>,
    following: Vec<Task>,
}

impl State {
    fn clear_adapter(&mut self) {
        (self.adapter, self.powered, self.discovering, self.pairing, self.pair_failed) = (None, false, false, None, None);
        self.devices.clear();
        self.busy.clear();
    }

    fn owns_path(&self, path: &str) -> bool {
        self.adapter.as_deref().is_some_and(|a| path.strip_prefix(a).is_some_and(|r| r.starts_with('/')))
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static LISTS: [Rc<VecModel<BtDevice>>; 3] = Default::default();
    static TIMEOUT: slint::Timer = slint::Timer::default();
}

pub fn models() -> [Rc<VecModel<BtDevice>>; 3] {
    LISTS.with(Clone::clone)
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

fn take(s: &mut State, path: &str, ifaces: &HashMap<String, bus::Props>, filter_adapter: bool) {
    if let Some(props) = ifaces.get(ADAPTER).filter(|_| s.adapter.is_none() || s.adapter.as_deref() == Some(path)) {
        s.adapter = Some(path.into());
        s.powered = bus::get(props, "Powered").unwrap_or(false);
        s.discovering = bus::get(props, "Discovering").unwrap_or(false);
    }
    if filter_adapter && !s.owns_path(path) {
        return;
    }
    for iface in [DEVICE, BATTERY] {
        if let Some(props) = ifaces.get(iface) {
            s.devices.entry(path.into()).or_default().take(iface, props);
        }
    }
}

fn read() {
    let _ = slint::spawn_local(async {
        let Ok(conn) = bus::system().await else { return };
        if with(|s| s.following.is_empty()) {
            follow(&conn);
        }
        let objects = bus::objects(&conn, BLUEZ, "/").await.unwrap_or_default();
        with(|s| {
            s.conn = Some(conn);
            s.clear_adapter();
            for (path, ifaces) in &objects {
                take(s, path.as_str(), ifaces, false);
            }
            let adapter = s.adapter.clone();
            s.devices.retain(|p, _| adapter.as_deref().is_some_and(|a| p.strip_prefix(a).is_some_and(|r| r.starts_with('/'))));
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
                let header = msg.header();
                let member = header.member().map(|m| m.as_str()).unwrap_or("");
                if member == "InterfacesAdded" {
                    let Ok((path, ifaces)) = msg.body().deserialize::<(OwnedObjectPath, HashMap<String, bus::Props>)>() else { return };
                    with(|s| take(s, path.as_str(), &ifaces, true));
                } else if member == "InterfacesRemoved"
                    && let Ok((path, ifaces)) = msg.body().deserialize::<(OwnedObjectPath, Vec<String>)>()
                {
                    with(|s| {
                        if s.adapter.as_deref() == Some(path.as_str()) && ifaces.iter().any(|i| i == ADAPTER) {
                            s.clear_adapter();
                        } else if ifaces.iter().any(|i| i == DEVICE) {
                            s.devices.remove(path.as_str());
                            s.busy.remove(path.as_str());
                            if s.pairing.as_deref() == Some(path.as_str()) {
                                s.pairing = None;
                            }
                        } else if ifaces.iter().any(|i| i == BATTERY)
                            && let Some(d) = s.devices.get_mut(path.as_str())
                        {
                            d.battery = None;
                        }
                    });
                }
                update();
            },
        ),
        bus::follow(conn, |r| bus::changes(r.sender(BLUEZ)?.path_namespace("/org/bluez")?), changed),
        bus::follow(conn, |r| bus::owners(r)?.arg(0, BLUEZ), |_| read()),
    ];
    with(|s| s.following = following);
}

fn changed(msg: zbus::Message) {
    let (Some(path), Some((iface, props))) = (msg.header().path().map(|p| p.to_string()), bus::changed(&msg)) else { return };
    let relevant = with(|s| {
        if iface == ADAPTER && s.adapter.as_deref() == Some(path.as_str()) {
            s.powered = bus::get(&props, "Powered").unwrap_or(s.powered);
            s.discovering = bus::get(&props, "Discovering").unwrap_or(s.discovering);
            true
        } else if let Some(device) = s.devices.get_mut(&path) {
            device.take(&iface, &props);
            true
        } else {
            false
        }
    });
    if relevant {
        update();
    }
}

fn update() {
    let paired = with(|s| {
        if !s.discovering || !s.powered {
            TIMEOUT.with(slint::Timer::stop);
        }
        let path = s.pairing.clone().filter(|p| s.devices.get(p).is_some_and(|d| d.paired))?;
        s.pairing = None;
        Some(path)
    });
    if let Some(path) = paired {
        trust_and_connect(path);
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

fn publish() {
    let (rows, available, powered, discovering, busy) = with(|s| {
        let mut rows: [Vec<BtDevice>; 3] = Default::default();
        for (path, d) in &s.devices {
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
            let row = BtDevice {
                path: path.as_str().into(),
                name: if d.name.is_empty() { d.address.as_str() } else { d.name.as_str() }.into(),
                detail: detail.into(),
                icon: device_icon(&d.icon).into(),
                battery: d.battery.map_or(-1, i32::from),
                connected: d.connected,
                paired: d.paired,
                pairing,
                busy: pairing || busy.is_some(),
                failed,
            };
            rows[if row.connected {
                0
            } else if row.paired {
                1
            } else {
                2
            }]
            .push(row);
        }
        for list in &mut rows {
            list.sort_by_key(|d| d.name.to_lowercase());
        }
        (rows, s.adapter.is_some(), s.powered, s.discovering, s.pairing.is_some() || !s.busy.is_empty())
    });
    LISTS.with(|lists| {
        for (list, rows) in lists.iter().zip(rows) {
            crate::components::sync_rows(list, rows);
        }
    });
    windows::publish("network.bt", move |w| {
        crate::slint_set!(w.global::<crate::Network>(),
            set_bt_available => available, set_bt_enabled => powered, set_bt_scanning => discovering, set_bt_any_busy => busy,
        );
    });
}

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

pub fn connect(path: &str, on: bool) {
    let (paired, pairing_active) = with(|s| {
        s.pair_failed = None;
        (s.devices.get(path).map(|d| d.paired), s.pairing.is_some())
    });
    match (on, paired) {
        (_, None) => {}
        (false, _) => call(path, "Disconnect", Some(Busy::Disconnecting)),
        (true, Some(true)) => call(path, "Connect", Some(Busy::Connecting)),
        (true, Some(false)) if pairing_active => {}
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
        publish();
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
        }
    });
    read();
}
