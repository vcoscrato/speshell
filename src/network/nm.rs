//! Wi-Fi and wired networking through NetworkManager on the system bus, and the profiles and
//! active connections the VPNs read. Nearby networks stay cached for ten minutes (`KEEP`),
//! and activating always passes `/` as `specific_object` so NetworkManager matches or probes
//! the SSID instead of rejecting aged-out AP paths.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use futures_lite::StreamExt;
use slint::VecModel;
use zbus::{
    Connection, Message,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

use super::{publish_bar, tailscale, vpn};
use crate::WifiNetwork;
use crate::bar::panels;
use crate::core::{Task, bus, windows};

const NM: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";
const PROFILE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const SETTINGS: &str = "/org/freedesktop/NetworkManager/Settings";
const WIFI: &str = "802-11-wireless";
const KEEP: Duration = Duration::from_secs(600);

const DEVICE_WIRED: u32 = 1;
const DEVICE_WIFI: u32 = 2;
const DEVICE_UNMANAGED: u32 = 10;
const DEVICE_UNAVAILABLE: u32 = 20;
const DEVICE_DISCONNECTED: u32 = 30;
const DEVICE_PREPARE: u32 = 40;
const DEVICE_ACTIVATED: u32 = 100;
const DEVICE_DEACTIVATING: u32 = 110;
const DEVICE_FAILED: u32 = 120;
const ACTIVATING: u32 = 1;
const ACTIVATED: u32 = 2;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Join {
    Open,
    Owe,
    WpaPsk,
    Sae,
    Other,
}

impl Join {
    fn of(flags: u32, wpa: u32, rsn: u32) -> Join {
        const PRIVACY: u32 = 0x1;
        const PSK: u32 = 0x100;
        const EAP: u32 = 0x200 | 0x2000;
        const SAE: u32 = 0x400;
        const OWE: u32 = 0x800 | 0x1000;
        let keys = wpa | rsn;
        if keys & EAP != 0 || (flags & PRIVACY != 0 && keys == 0) {
            Join::Other
        } else if rsn & SAE != 0 {
            Join::Sae
        } else if keys & PSK != 0 {
            Join::WpaPsk
        } else if rsn & OWE != 0 {
            Join::Owe
        } else if keys == 0 {
            Join::Open
        } else {
            Join::Other
        }
    }

    fn open(self) -> bool {
        matches!(self, Join::Open | Join::Owe)
    }

    fn key_mgmt(self) -> &'static str {
        match self {
            Join::Sae => "sae",
            Join::Owe => "owe",
            _ => "wpa-psk",
        }
    }
}

struct Device {
    iface: String,
    available: Option<Vec<OwnedObjectPath>>,
    kind: u32,
    state: u32,
}

#[derive(Clone)]
pub struct Active {
    pub kind: String,
    pub id: String,
    pub uuid: String,
    pub state: u32,
    ap: String,
    profile: String,
}

#[derive(Clone)]
pub struct Profile {
    pub path: String,
    pub uuid: String,
    pub id: String,
    pub kind: String,
    ssid: String,
    iface: String,
    key_mgmt: String,
}

impl Profile {
    fn matches_iface(&self, device: &Device) -> bool {
        self.iface.is_empty() || self.iface == device.iface
    }

    fn usable_on(&self, device: &Device) -> bool {
        self.matches_iface(device) && device.available.as_ref().is_none_or(|paths| paths.iter().any(|p| p.as_str() == self.path))
    }

    fn takes_password(&self) -> bool {
        matches!(self.key_mgmt.as_str(), "wpa-psk" | "sae")
    }
}

#[derive(Clone)]
struct Point {
    device: String,
    path: String,
    name: String,
    strength: u8,
    join: Join,
    seen: Instant,
    /// False once NetworkManager ages out the AP object and we keep it in our 10-min cache.
    live: bool,
}

fn point(device: &str, path: &str, props: &bus::Props) -> Point {
    let num = |key| bus::get::<u32>(props, key).unwrap_or(0);
    Point {
        device: device.into(),
        path: path.into(),
        name: bus::get::<Vec<u8>>(props, "Ssid").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default(),
        strength: bus::get(props, "Strength").unwrap_or(0),
        join: Join::of(num("Flags"), num("WpaFlags"), num("RsnFlags")),
        seen: Instant::now(),
        live: true,
    }
}

enum Op {
    Password { name: String, error: String },
    Connect { device: String, name: String, password: bool },
    Join { device: String, name: String, secured: bool, profile: String },
    Failed { name: String, error: String },
}

impl Op {
    fn name(&self) -> &str {
        match self {
            Op::Password { name, .. } | Op::Connect { name, .. } | Op::Join { name, .. } | Op::Failed { name, .. } => name,
        }
    }

    fn error(&self) -> &str {
        match self {
            Op::Password { error, .. } | Op::Failed { error, .. } => error,
            _ => "",
        }
    }
}

#[derive(Default)]
struct State {
    conn: Option<Connection>,
    wifi_sw: bool,
    wifi_hw_blocked: bool,
    devices: BTreeMap<String, Device>,
    active: HashMap<String, Active>,
    profiles: Vec<Profile>,
    ap: Option<Point>,
    ap_following: Option<(String, Task)>,
    nearby: Vec<Point>,
    scanning: bool,
    scan_error: String,
    scanned: Option<SystemTime>,
    op: Option<Op>,
    link: (String, bool),
    following: Vec<Task>,
    watching: Vec<Task>,
    reread: slint::Timer,
    ago: Option<slint::Timer>,
}

impl State {
    fn wifi_on(&self) -> bool {
        self.wifi_sw && !self.wifi_hw_blocked
    }
    fn wifi_device(&self) -> Option<(&String, &Device)> {
        self.devices.iter().find(|(_, d)| d.kind == DEVICE_WIFI)
    }
    fn wifi_ready(&self) -> bool {
        self.wifi_on() && self.wifi_device().is_some()
    }
    fn wired(&self) -> Option<&Device> {
        self.devices.values().find(|d| d.kind == DEVICE_WIRED && d.state == DEVICE_ACTIVATED)
    }
    fn wifi_active(&self, state: u32) -> Option<(&String, &Active)> {
        self.active.iter().find(|(_, a)| a.kind == WIFI && a.state == state)
    }
    fn profile_name<'a>(&'a self, a: &'a Active) -> &'a str {
        self.profiles.iter().find(|p| p.path == a.profile && !p.ssid.is_empty()).map_or(&a.id, |p| &p.ssid)
    }

    fn connected(&self) -> &str {
        match (&self.ap, self.wifi_active(ACTIVATED)) {
            (Some(ap), Some(_)) if !ap.name.is_empty() => &ap.name,
            (_, Some((_, a))) => self.profile_name(a),
            _ => "",
        }
    }

    /// For live APs, honor NM's `AvailableConnections`. For cached APs whose NM object aged
    /// out (causing NM to also drop the profile from `AvailableConnections`), fall back to
    /// matching by SSID and adapter interface so saved networks stay recognized.
    fn saved(&self, ap: &Point) -> Option<&Profile> {
        let device = self.devices.get(&ap.device)?;
        self.profiles.iter().find(|p| p.kind == WIFI && p.ssid == ap.name && if ap.live { p.usable_on(device) } else { p.matches_iface(device) })
    }

    fn target(&self, name: &str) -> Option<(Point, Option<Profile>)> {
        let ap = self.nearby.iter().find(|p| p.name == name && self.devices.contains_key(&p.device))?;
        Some((ap.clone(), self.saved(ap).cloned()))
    }

    fn busy(&self, name: &str) -> bool {
        matches!(&self.op, Some(Op::Join { name: n, .. } | Op::Connect { name: n, .. }) if n == name)
            || self.wifi_active(ACTIVATING).is_some_and(|(_, a)| self.profile_name(a) == name)
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static NETWORKS: Rc<VecModel<WifiNetwork>> = Rc::new(VecModel::default());
}

pub fn model() -> Rc<VecModel<WifiNetwork>> {
    NETWORKS.with(Rc::clone)
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn conn() -> Option<Connection> {
    with(|s| s.conn.clone())
}

fn on_bus<F: Future<Output = ()> + 'static>(f: impl FnOnce(Connection) -> F) {
    if let Some(conn) = conn() {
        let _ = slint::spawn_local(f(conn));
    }
}

fn path(p: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(p).unwrap_or_else(|_| OwnedObjectPath::try_from("/").unwrap())
}

pub fn vpns() -> Vec<(Profile, u32)> {
    with(|s| {
        let mut list: Vec<(Profile, u32)> = s
            .profiles
            .iter()
            .filter(|p| p.kind == "vpn" || p.kind == "wireguard")
            .map(|p| (p.clone(), s.active.values().find(|a| a.uuid == p.uuid).map_or(0, |a| a.state)))
            .collect();
        list.sort_by(|a, b| a.0.id.cmp(&b.0.id));
        list
    })
}

pub fn active_path(uuid: &str) -> Option<String> {
    with(|s| s.active.iter().find(|(_, a)| a.uuid == uuid).map(|(p, _)| p.clone()))
}

pub fn bar_icon() -> &'static str {
    with(|s| {
        let up = |kind: &str| s.active.values().any(|a| a.kind == kind && a.state == ACTIVATED);
        if up("vpn") || up("wireguard") {
            "vpn"
        } else if s.wired().is_some() {
            "network-wired"
        } else if s.wifi_active(ACTIVATED).is_some() {
            s.ap.as_ref().map_or("wifi", |ap| signal_icon(ap.strength))
        } else {
            "wifi-off"
        }
    })
}

fn signal_icon(strength: u8) -> &'static str {
    match strength {
        76.. => "wifi",
        51.. => "wifi-medium",
        26.. => "wifi-low",
        _ => "wifi-empty",
    }
}

// ── Following NetworkManager ──

fn load() {
    let _ = slint::spawn_local(async {
        let Ok(conn) = bus::system().await else { return };
        if with(|s| s.following.is_empty()) {
            follow(&conn);
        }
        let Ok(objects) = bus::objects(&conn, NM, "/org/freedesktop").await else {
            return update();
        };
        with(|s| {
            s.conn = Some(conn.clone());
            s.devices.clear();
            s.active.clear();
            for (path, ifaces) in &objects {
                if let Some(root) = ifaces.get(NM) {
                    s.wifi_sw = bus::get(root, "WirelessEnabled").unwrap_or(false);
                    s.wifi_hw_blocked = !bus::get(root, "WirelessHardwareEnabled").unwrap_or(true);
                }
                if let Some(props) = ifaces.get(DEVICE) {
                    s.devices.insert(path.to_string(), device(props));
                }
                if let Some(props) = ifaces.get(ACTIVE) {
                    s.active.insert(path.to_string(), active(props));
                }
            }
        });
        update();
        load_profiles(&conn).await;
    });
}

fn device(props: &bus::Props) -> Device {
    Device {
        available: bus::get(props, "AvailableConnections"),
        iface: bus::get(props, "Interface").unwrap_or_default(),
        kind: bus::get(props, "DeviceType").unwrap_or(0),
        state: bus::get(props, "State").unwrap_or(0),
    }
}

fn active(props: &bus::Props) -> Active {
    let text = |key| bus::get::<String>(props, key).unwrap_or_default();
    let object = |key| bus::get::<OwnedObjectPath>(props, key).map(|p| p.to_string()).unwrap_or_default();
    Active {
        kind: text("Type"),
        id: text("Id"),
        uuid: text("Uuid"),
        state: bus::get(props, "State").unwrap_or(0),
        ap: object("SpecificObject"),
        profile: object("Connection"),
    }
}

async fn load_profiles(conn: &Connection) {
    let Ok(paths) = bus::call::<Vec<OwnedObjectPath>>(conn, NM, SETTINGS, "org.freedesktop.NetworkManager.Settings", "ListConnections", &()).await else {
        return;
    };
    let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
    with(|s| s.profiles.retain(|p| paths.contains(&p.path)));
    for path in paths {
        if !with(|s| s.profiles.iter().any(|p| p.path == path)) {
            read_profile(conn, &path).await;
        }
    }
    update();
}

async fn read_profile(conn: &Connection, path: &str) {
    let Ok(settings) = bus::call::<HashMap<String, bus::Props>>(conn, NM, path, PROFILE, "GetSettings", &()).await else { return };
    let text = |name: &str, key: &str| settings.get(name).and_then(|s| bus::get::<String>(s, key)).unwrap_or_default();
    let ssid = settings.get(WIFI).and_then(|w| bus::get::<Vec<u8>>(w, "ssid")).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let profile = Profile {
        path: path.into(),
        uuid: text("connection", "uuid"),
        id: text("connection", "id"),
        kind: text("connection", "type"),
        ssid,
        iface: text("connection", "interface-name"),
        key_mgmt: text("802-11-wireless-security", "key-mgmt"),
    };
    with(|s| {
        s.profiles.retain(|p| p.path != path);
        s.profiles.push(profile);
    });
}

fn follow(conn: &Connection) {
    let following = vec![
        bus::follow(
            conn,
            |r| bus::changes(r.sender(NM)?.path(ROOT)?),
            |msg| {
                let Some((_, props)) = bus::changed(&msg) else { return };
                with(|s| {
                    s.wifi_sw = bus::get(&props, "WirelessEnabled").unwrap_or(s.wifi_sw);
                    if let Some(hw) = bus::get::<bool>(&props, "WirelessHardwareEnabled") {
                        s.wifi_hw_blocked = !hw;
                    }
                });
                let paths = |key| bus::get::<Vec<OwnedObjectPath>>(&props, key).map(|v| v.iter().map(|p| p.to_string()).collect::<Vec<_>>());
                if let Some(devices) = paths("Devices") {
                    with(|s| s.devices.retain(|p, _| devices.contains(p)));
                    read_new(devices, DEVICE);
                }
                if let Some(active) = paths("ActiveConnections") {
                    with(|s| s.active.retain(|p, _| active.contains(p)));
                    read_new(active, ACTIVE);
                }
                update();
            },
        ),
        bus::follow(
            conn,
            |r| bus::changes(r.sender(NM)?.path_namespace(format!("{ROOT}/ActiveConnection"))?),
            |msg| {
                let (Some(path), Some((_, props))) = (msg.header().path().map(|p| p.to_string()), bus::changed(&msg)) else { return };
                with(|s| {
                    let Some(a) = s.active.get_mut(&path) else { return };
                    a.state = bus::get(&props, "State").unwrap_or(a.state);
                    if let Some(ap) = bus::get::<OwnedObjectPath>(&props, "SpecificObject") {
                        a.ap = ap.to_string();
                    }
                });
                update();
            },
        ),
        bus::follow(
            conn,
            |r| r.sender(NM)?.path_namespace(format!("{ROOT}/Devices"))?.interface(DEVICE)?.member("StateChanged"),
            |msg| {
                let (Some(path), Ok((state, old, reason))) = (msg.header().path().map(|p| p.to_string()), msg.body().deserialize::<(u32, u32, u32)>()) else {
                    return;
                };
                let joining = with(|s| {
                    let Some(d) = s.devices.get_mut(&path) else { return false };
                    d.state = state;
                    matches!(&s.op, Some(Op::Connect { device, .. } | Op::Join { device, .. }) if device == &path)
                });
                if joining {
                    if state == DEVICE_FAILED {
                        failed(reason);
                    } else if matches!(state, DEVICE_UNMANAGED | DEVICE_UNAVAILABLE | DEVICE_DISCONNECTED | DEVICE_DEACTIVATING) && old >= DEVICE_PREPARE {
                        if !matches!(reason, 0 | 2) {
                            failed(reason);
                        } else {
                            clear_op();
                        }
                    }
                }
                update();
            },
        ),
        bus::follow(
            conn,
            |r| r.sender(NM)?.path_namespace(SETTINGS),
            |msg: Message| {
                let header = msg.header();
                let member = header.member().map(|m| m.as_str()).unwrap_or("");
                match member {
                    "NewConnection" | "Updated" => {
                        let path = if member == "Updated" {
                            header.path().map(|p| p.to_string())
                        } else {
                            msg.body().deserialize::<OwnedObjectPath>().ok().map(|p| p.to_string())
                        };
                        if let Some(path) = path {
                            on_bus(|conn| async move {
                                read_profile(&conn, &path).await;
                                update();
                            });
                        }
                    }
                    "ConnectionRemoved" => {
                        if let Ok(p) = msg.body().deserialize::<OwnedObjectPath>() {
                            with(|s| s.profiles.retain(|pr| pr.path != p.as_str()));
                            update();
                        }
                    }
                    _ => {}
                }
            },
        ),
        bus::follow(
            conn,
            |r| bus::owners(r)?.arg(0, NM),
            |msg| {
                let Some((_, owner)) = bus::new_owner(&msg) else { return };
                if owner.is_empty() {
                    with(|s| {
                        s.devices.clear();
                        s.profiles.clear();
                        s.active.clear();
                        s.op = None;
                    });
                    update();
                } else {
                    load();
                }
            },
        ),
    ];
    with(|s| s.following = following);
}

fn read_new(paths: Vec<String>, iface: &'static str) {
    on_bus(|conn| async move {
        for path in paths {
            if with(|s| if iface == DEVICE { s.devices.contains_key(&path) } else { s.active.contains_key(&path) }) {
                continue;
            }
            let Ok(props) = bus::properties(&conn, NM, &path, iface).await else { continue };
            with(|s| {
                if iface == DEVICE {
                    s.devices.insert(path, device(&props));
                } else {
                    s.active.insert(path, active(&props));
                }
            });
        }
        update();
    });
}

fn follow_ap() {
    let wanted = with(|s| s.wifi_active(ACTIVATED).map(|(_, a)| a.ap.clone()).filter(|p| p != "/"));
    if with(|s| s.ap_following.as_ref().map(|(p, _)| p) == wanted.as_ref()) {
        return;
    }
    with(|s| (s.ap, s.ap_following) = (None, None));
    let (Some(path), Some(conn)) = (wanted, conn()) else { return };
    let at = path.clone();
    let following = bus::follow(
        &conn,
        |r| bus::changes(r.sender(NM)?.path(at)?),
        |msg| {
            let Some(strength) = bus::changed(&msg).and_then(|(_, props)| bus::get::<u8>(&props, "Strength")) else { return };
            let before = with(|s| s.ap.as_mut().map(|ap| std::mem::replace(&mut ap.strength, strength)));
            if before.is_some_and(|b| signal_icon(b) != signal_icon(strength)) || panels::showing() == "network" {
                update();
            }
        },
    );
    with(|s| s.ap_following = Some((path.clone(), following)));
    let _ = slint::spawn_local(async move {
        let Ok(props) = bus::properties(&conn, NM, &path, AP).await else { return };
        with(|s| {
            if s.ap_following.as_ref().is_some_and(|(p, _)| *p == path) {
                s.ap = Some(point("/", &path, &props));
            }
        });
        update();
    });
}

// ── Publishing ──

fn update() {
    follow_ap();
    let (link_changed, start_watching) = with(|s| {
        let connected = s.connected().to_string();
        let done = s.op.as_ref().is_some_and(|op| matches!(op, Op::Connect { .. } | Op::Join { .. }) && op.name() == connected);
        let ready = s.wifi_ready();
        let link = (connected, s.wired().is_some());
        let changed = s.link != link;
        s.link = link;
        if done || !ready {
            s.op = None;
        }
        if !ready {
            s.nearby.clear();
            s.scan_error.clear();
            s.watching.clear();
            s.reread.stop();
            s.scanned = None;
        }
        (changed, ready && s.ago.is_some() && s.watching.is_empty())
    });
    if start_watching {
        watch_nearby();
    }
    if link_changed {
        tailscale::refresh();
    }
    publish();
    vpn::publish();
    publish_bar();
}

fn publish() {
    let rows = with(|s| {
        let connected = s.connected().to_string();
        let mut rows: Vec<&Point> = s.nearby.iter().filter(|p| p.name != connected && p.seen.elapsed() <= KEEP).collect();
        rows.sort_by(|a, b| s.saved(b).is_some().cmp(&s.saved(a).is_some()).then(b.strength.cmp(&a.strength)).then(a.name.cmp(&b.name)));
        rows.iter()
            .map(|p| {
                let (busy, saved) = (s.busy(&p.name), s.saved(p).is_some());
                let detail = if busy {
                    "Connecting…".into()
                } else {
                    format!("{}{} · {}%", if saved { "Saved · " } else { "" }, if p.join.open() { "Open" } else { "Secured" }, p.strength)
                };
                WifiNetwork { secured: !p.join.open(), name: p.name.as_str().into(), detail: detail.into(), icon: signal_icon(p.strength).into(), saved, busy }
            })
            .collect::<Vec<_>>()
    });
    NETWORKS.with(|n| crate::components::sync_rows(n, rows));
    let apply = with(|s| {
        let connected = s.connected().to_string();
        let ap = s.ap.as_ref().filter(|_| !connected.is_empty());
        let detail = ap.map(|ap| format!("Connected · {} · {}%", if ap.join.open() { "Open" } else { "Secured" }, ap.strength)).unwrap_or_default();
        let icon = ap.map_or("wifi", |ap| signal_icon(ap.strength));
        let connecting = match (s.wifi_active(ACTIVATING), &s.op) {
            (Some((_, a)), _) => s.profile_name(a).to_string(),
            (None, Some(Op::Join { name, .. } | Op::Connect { name, .. })) => name.clone(),
            _ => String::new(),
        };
        let password = if let Some(Op::Password { name, .. }) = &s.op { name.clone() } else { String::new() };
        let error = s.op.as_ref().map(|op| op.error().to_string()).unwrap_or_default();
        let error_name = s.op.as_ref().filter(|_| !error.is_empty()).map(|op| op.name().to_string()).unwrap_or_default();
        let in_list = s.nearby.iter().any(|p| p.name == error_name && p.name != connected && p.seen.elapsed() <= KEEP);
        let status = match (s.scanning, s.scan_error.is_empty()) {
            (true, _) => "Scanning…".into(),
            (false, false) => "Scan failed".into(),
            (false, true) => s.scanned.map(|t| format!("Scanned {}", crate::notifications::ago(t))).unwrap_or_default(),
        };
        let wired = s.wired().map(|d| d.iface.clone());
        let (has_wifi, wifi_on, scanning, scanned) = (s.wifi_device().is_some(), s.wifi_on(), s.scanning, s.scanned.is_some());
        let scan_error = s.scan_error.clone();
        move |w: &windows::Win| {
            crate::slint_set!(w.global::<crate::Network>(),
                set_wired_connected => wired.is_some(), set_wired_name => wired.as_deref().unwrap_or("Ethernet").into(),
                set_has_wifi_device => has_wifi, set_wifi_enabled => wifi_on, set_wifi_scanning => scanning,
                set_scan_error => scan_error.as_str().into(), set_has_scanned => scanned, set_nearby_status => status.as_str().into(),
                set_connected_wifi_name => connected.as_str().into(), set_connected_wifi_detail => detail.as_str().into(),
                set_connected_wifi_icon => icon.into(), set_connecting_wifi_name => connecting.as_str().into(),
                set_password_row_name => password.as_str().into(), set_connect_error_name => error_name.as_str().into(),
                set_connect_error => error.as_str().into(), set_connect_error_in_list => in_list,
            );
        }
    });
    windows::publish("network.wifi", apply);
}

pub fn describe() -> String {
    with(|s| {
        let connected = s.connected();
        format!(
            "wifi={}, connected={}, wired={}, nearby={}",
            if s.wifi_on() { "on" } else { "off" },
            if connected.is_empty() { "none" } else { connected },
            if s.wired().is_some() { "on" } else { "off" },
            s.nearby.len()
        )
    })
}

// ── Nearby list ──

async fn read_nearby(conn: &Connection, scanned: bool) {
    let Ok(objects) = bus::objects(conn, NM, "/org/freedesktop").await else { return };
    with(|s| {
        let mut found: Vec<Point> = Vec::new();
        for (device_path, ifaces) in &objects {
            let Some(wireless) = ifaces.get(WIRELESS) else { continue };
            let Some(adapter) = s.devices.get_mut(device_path.as_str()) else { continue };
            if let Some(props) = ifaces.get(DEVICE) {
                *adapter = device(props);
            }
            let Some(aps) = bus::get::<Vec<OwnedObjectPath>>(wireless, "AccessPoints") else { continue };
            for path in aps {
                let Some(props) = objects.get(&path).and_then(|o| o.get(AP)) else { continue };
                let ap = point(device_path.as_str(), path.as_str(), props);
                if ap.name.is_empty() {
                    continue;
                }
                let rank = |p: &Point| (s.saved(p).is_some(), p.strength);
                match found.iter_mut().find(|p| p.name == ap.name) {
                    Some(current) if rank(&ap) > rank(current) => *current = ap,
                    Some(_) => {}
                    None => found.push(ap),
                }
            }
        }
        if !scanned {
            let kept: Vec<Point> = s
                .nearby
                .drain(..)
                .filter(|k| s.devices.contains_key(&k.device) && k.seen.elapsed() <= KEEP && !found.iter().any(|f| f.name == k.name))
                .map(|mut k| {
                    k.live = false;
                    k
                })
                .collect();
            found.extend(kept);
        } else {
            s.scanned = Some(SystemTime::now());
        }
        s.nearby = found;
    });
}

fn reread() {
    with(|s| {
        if !s.reread.running() {
            s.reread.start(slint::TimerMode::SingleShot, Duration::from_millis(250), || {
                on_bus(|conn| async move {
                    read_nearby(&conn, false).await;
                    update();
                })
            });
        }
    });
}

fn heard_nearby(msg: Message) {
    let Some(strength) = bus::changed(&msg).and_then(|(_, props)| bus::get::<u8>(&props, "Strength")) else { return };
    let path = msg.header().path().map(|p| p.to_string()).unwrap_or_default();
    if with(|s| s.nearby.iter_mut().find(|p| p.path == path).map(|p| (p.strength, p.seen, p.live) = (strength, Instant::now(), true))).is_some() {
        publish();
    }
}

pub fn scan() {
    let Some((device, conn)) = with(|s| (s.wifi_ready() && !s.scanning).then(|| s.wifi_device().map(|(p, _)| p.clone())).flatten()).zip(conn()) else { return };
    with(|s| {
        s.scanning = true;
        s.scan_error.clear();
    });
    publish();
    let _ = slint::spawn_local(async move {
        let done = bus::signals(&conn, |r| bus::changes(r.sender(NM)?.path(device.clone())?)).await;
        let asked = bus::call::<()>(&conn, NM, &device, WIRELESS, "RequestScan", &(HashMap::<&str, Value>::new(),)).await;
        match asked {
            Err(e) => with(|s| s.scan_error = error_text(&e)),
            Ok(()) => {
                if let Ok(mut changes) = done {
                    let last_scan = async {
                        while let Some(Ok(msg)) = changes.next().await {
                            if bus::changed(&msg).is_some_and(|(_, p)| p.contains_key("LastScan")) {
                                break;
                            }
                        }
                    };
                    crate::core::within(Duration::from_secs(15), last_scan).await;
                }
                read_nearby(&conn, true).await;
            }
        }
        with(|s| s.scanning = false);
        update();
    });
}

fn error_text(e: &zbus::Error) -> String {
    bus::reason(e).map_or_else(|| e.to_string(), str::to_string)
}

// ── Joining and leaving ──

pub fn activate(name: &str) {
    let target = with(|s| {
        if s.busy(name) || matches!(s.op, Some(Op::Join { .. } | Op::Connect { .. })) || s.connected() == name {
            return None;
        }
        s.target(name)
    });
    let Some((ap, saved)) = target else { return };
    match saved {
        Some(profile) => connect(ap, profile, None),
        None if ap.join.open() => add(ap, ""),
        None if ap.join == Join::Other => with(|s| {
            let error = "This network needs settings that Speshell cannot request. Configure it in NetworkManager first.".into();
            s.op = Some(Op::Failed { name: name.into(), error });
        }),
        None => with(|s| {
            let asking = matches!(&s.op, Some(Op::Password { name: n, .. }) if n == name);
            s.op = (!asking).then(|| Op::Password { name: name.into(), error: String::new() });
        }),
    }
    update();
}

pub fn connect_with_password(name: &str, password: &str) {
    let Some((ap, saved)) = with(|s| s.target(name)) else { return };
    let sae = saved.as_ref().map_or(ap.join == Join::Sae, |p| p.key_mgmt == "sae");
    let error = if saved.as_ref().is_some_and(|p| !p.takes_password()) {
        "Password entry is not supported for this network type."
    } else if password.chars().count() < if sae { 1 } else { 8 } {
        if sae { "Enter the network password." } else { "Enter a password with at least 8 characters." }
    } else {
        ""
    };
    if !error.is_empty() {
        with(|s| s.op = Some(Op::Password { name: name.into(), error: error.into() }));
        return update();
    }
    match saved {
        Some(profile) => connect(ap, profile, Some(password.to_string())),
        None => add(ap, password),
    }
    update();
}

fn delete_profile(profile: String) {
    on_bus(|conn| async move {
        let _ = bus::call::<()>(&conn, NM, &profile, PROFILE, "Delete", &()).await;
    });
}

/// Brings a saved profile up using `/` as `specific_object` so aged-out AP paths never fail.
fn connect(ap: Point, profile: Profile, password: Option<String>) {
    with(|s| s.op = Some(Op::Connect { device: ap.device.clone(), name: profile.ssid.clone(), password: profile.takes_password() }));
    on_bus(|conn| async move {
        let mut done: zbus::Result<()> = Ok(());
        if let Some(password) = password {
            done = async {
                let mut settings: HashMap<String, HashMap<String, OwnedValue>> = bus::call(&conn, NM, &profile.path, PROFILE, "GetSettings", &()).await?;
                settings.entry("802-11-wireless-security".into()).or_default().insert("psk".into(), Value::from(password).try_into()?);
                bus::call::<()>(&conn, NM, &profile.path, PROFILE, "Update", &(settings,)).await
            }
            .await;
        }
        if done.is_ok() {
            done = bus::call::<OwnedObjectPath>(&conn, NM, ROOT, NM, "ActivateConnection", &(path(&profile.path), path(&ap.device), path("/"))).await.map(drop);
        }
        if let Err(e) = done {
            give_up(error_text(&e), false);
        }
    });
}

/// Joins a new network using `/` as `specific_object` so NM matches or probes the SSID cleanly.
fn add(ap: Point, password: &str) {
    let name = ap.name.clone();
    let join = ap.join;
    with(|s| s.op = Some(Op::Join { device: ap.device.clone(), name: name.clone(), secured: !password.is_empty(), profile: String::new() }));
    let mut settings: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
    settings.insert("connection", HashMap::from([("id", Value::from(name.clone())), ("type", Value::from(WIFI))]));
    settings.insert(WIFI, HashMap::from([("ssid", Value::from(name.as_bytes().to_vec()))]));
    if join != Join::Open {
        let mut security = HashMap::from([("key-mgmt", Value::from(join.key_mgmt()))]);
        if !password.is_empty() {
            security.insert("psk", Value::from(password.to_string()));
        }
        settings.insert("802-11-wireless-security", security);
    }
    on_bus(|conn| async move {
        let added =
            bus::call::<(OwnedObjectPath, OwnedObjectPath)>(&conn, NM, ROOT, NM, "AddAndActivateConnection", &(settings, path(&ap.device), path("/"))).await;
        match added {
            Ok((profile, _)) => {
                let orphan = with(|s| match &mut s.op {
                    Some(Op::Join { name: n, profile: p, .. }) if *n == name => {
                        *p = profile.to_string();
                        None
                    }
                    _ => Some(profile.to_string()),
                });
                if let Some(orphan) = orphan {
                    delete_profile(orphan);
                }
            }
            Err(e) => give_up(error_text(&e), false),
        }
    });
}

fn failed(reason: u32) {
    let error = match reason {
        7 => "A password is required or the saved password was rejected.",
        8..=11 => "Authentication failed. Check the password and try again.",
        53 => "The network is no longer in range. Scan again and retry.",
        _ => "Could not connect to the network.",
    };
    give_up(error.into(), matches!(reason, 7..=11));
}

fn clear_op() {
    let added = with(|s| match s.op.take() {
        Some(Op::Join { profile, .. }) if !profile.is_empty() => Some(profile),
        _ => None,
    });
    if let Some(profile) = added {
        delete_profile(profile);
    }
}

fn give_up(error: String, authentication: bool) {
    let added = with(|s| {
        let (name, password, added) = match s.op.take()? {
            Op::Connect { name, password, .. } => (name, password, None),
            Op::Join { name, secured, profile, .. } => (name, secured, Some(profile).filter(|p| !p.is_empty())),
            other => {
                s.op = Some(other);
                return None;
            }
        };
        s.op = Some(if authentication && password { Op::Password { name, error } } else { Op::Failed { name, error } });
        added
    });
    if let Some(profile) = added {
        delete_profile(profile);
    }
    update();
}

pub fn cancel_prompt() {
    with(|s| {
        if matches!(s.op, Some(Op::Password { .. } | Op::Failed { .. })) {
            s.op = None;
        }
    });
    update();
}

pub fn forget(name: &str) {
    if let Some((_, Some(profile))) = with(|s| s.target(name)) {
        delete_profile(profile.path);
    }
}

pub fn disconnect() {
    let Some(active) = with(|s| s.wifi_active(ACTIVATED).map(|(p, _)| p.clone())) else { return };
    on_bus(|conn| async move {
        let _ = bus::call::<()>(&conn, NM, ROOT, NM, "DeactivateConnection", &(path(&active),)).await;
    });
}

pub async fn vpn_settings(uuid: &str) -> Result<bus::Props, String> {
    let conn = conn().ok_or("NetworkManager isn't running.")?;
    let (profile, _) = vpns().into_iter().find(|(p, _)| p.uuid == uuid).ok_or("Unknown VPN profile.")?;
    let mut settings: HashMap<String, bus::Props> = bus::call(&conn, NM, &profile.path, PROFILE, "GetSettings", &()).await.map_err(|e| error_text(&e))?;
    Ok(settings.remove("vpn").unwrap_or_default())
}

pub async fn deactivate(active: String) -> Result<(), String> {
    let conn = conn().ok_or("NetworkManager isn't running.")?;
    bus::call::<()>(&conn, NM, ROOT, NM, "DeactivateConnection", &(path(&active),)).await.map_err(|e| error_text(&e))
}

pub fn wifi_enabled() -> bool {
    with(|s| s.wifi_on())
}

pub fn set_wifi(on: bool) {
    on_bus(|conn| async move {
        let _ = bus::set(&conn, NM, ROOT, NM, "WirelessEnabled", on).await;
    });
}

pub fn shown(open: bool) {
    let timer = open.then(|| {
        let timer = slint::Timer::default();
        timer.start(slint::TimerMode::Repeated, Duration::from_secs(15), publish);
        timer
    });
    with(|s| {
        s.ago = timer;
        s.watching.clear();
        s.reread.stop();
    });
    if open {
        update();
    }
}

fn watch_nearby() {
    let Some(conn) = conn() else { return };
    let watching = vec![
        bus::follow(&conn, |r| r.sender(NM)?.interface(WIRELESS), |_| reread()),
        bus::follow(
            &conn,
            |r| bus::changes(r.sender(NM)?)?.arg(0, DEVICE),
            |msg| {
                if bus::changed(&msg).is_some_and(|(_, p)| p.contains_key("AvailableConnections") || p.contains_key("Interface")) {
                    reread();
                }
            },
        ),
        bus::follow(&conn, |r| bus::changes(r.sender(NM)?.path_namespace(format!("{ROOT}/AccessPoint"))?), heard_nearby),
    ];
    with(|s| s.watching = watching);
    if !with(|s| s.scanning) {
        let _ = slint::spawn_local(async move {
            read_nearby(&conn, false).await;
            update();
        });
    }
}

pub fn start() {
    load();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_network_must_match_the_access_points_adapter() {
        let mut ap =
            Point { device: "/wifi".into(), path: "/ap".into(), name: "Lab".into(), join: Join::WpaPsk, strength: 90, seen: Instant::now(), live: true };
        let profile = |id: &str, iface: &str| Profile {
            path: format!("/{id}"),
            uuid: id.into(),
            id: id.into(),
            kind: WIFI.into(),
            ssid: ap.name.clone(),
            iface: iface.into(),
            key_mgmt: "wpa-psk".into(),
        };
        let mut s = State { profiles: vec![profile("old", "wlan9"), profile("restricted", ""), profile("current", "wlan0")], ..State::default() };
        let adapter = Device { iface: "wlan0".into(), kind: DEVICE_WIFI, state: DEVICE_ACTIVATED, available: Some(vec![path("/current")]) };
        s.devices.insert(ap.device.clone(), adapter);
        assert_eq!(s.saved(&ap).unwrap().id, "current");

        // Live AP with empty availability list means join as new.
        s.devices.get_mut(&ap.device).unwrap().available = Some(Vec::new());
        assert!(s.saved(&ap).is_none());

        // Cached AP (aged out from NM scan list) still matches saved profiles by SSID + iface.
        ap.live = false;
        assert_eq!(s.saved(&ap).unwrap().id, "restricted");
        ap.live = true;

        // Without an availability list an explicit interface binding still applies.
        s.devices.get_mut(&ap.device).unwrap().available = None;
        assert_eq!(s.saved(&ap).unwrap().id, "restricted");
        s.profiles.truncate(1);
        assert!(s.saved(&ap).is_none());
    }

    #[test]
    fn reads_access_point_security() {
        assert_eq!(Join::of(0, 0, 0), Join::Open);
        assert_eq!(Join::of(0x1, 0, 0), Join::Other);
        assert_eq!(Join::of(0x1, 0x100 | 0x8, 0x100 | 0x8), Join::WpaPsk);
        assert_eq!(Join::of(0x1, 0, 0x400 | 0x100), Join::Sae);
        assert_eq!(Join::of(0x1, 0x200, 0x200), Join::Other);
        assert_eq!(Join::of(0, 0, 0x800), Join::Owe);
    }
}
