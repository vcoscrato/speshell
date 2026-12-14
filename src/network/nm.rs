//! Wi-Fi and wired networking through NetworkManager on the system bus, and the profiles and
//! active connections the VPNs read. At rest it follows only what the bar shows, from the
//! changes NetworkManager sends: whether Wi-Fi is on, the connections that are up, the
//! devices' states, and the connected access point's strength. The networks nearby are read
//! and followed while the panel shows; a scan runs only when the user asks (scans stall
//! 2.4 GHz input on some cards), and what one found stays listed for ten minutes. Joining a
//! new network adds its profile with the password, and deletes it if joining fails.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use futures_lite::StreamExt;
use slint::{ModelRc, VecModel};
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
/// How long a network found nearby stays listed.
const KEEP: Duration = Duration::from_secs(600);

const DEVICE_WIRED: u32 = 1;
const DEVICE_WIFI: u32 = 2;
const DEVICE_ACTIVATED: u32 = 100;
const DEVICE_FAILED: u32 = 120;
const ACTIVATING: u32 = 1;
const ACTIVATED: u32 = 2;

/// How a network is joined, from its access point's flags.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Join {
    Open,
    Owe,
    WpaPsk,
    Sae,
    /// Needs more than a password: WEP, 802.1X.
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

/// A connection that is up or on its way.
#[derive(Clone)]
pub struct Active {
    pub kind: String,
    pub id: String,
    pub uuid: String,
    pub state: u32,
    ap: String,
    profile: String,
}

/// A saved profile.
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
    fn usable_on(&self, device: &Device) -> bool {
        (self.iface.is_empty() || self.iface == device.iface) && device.available.as_ref().is_none_or(|paths| paths.iter().any(|p| p.as_str() == self.path))
    }

    fn takes_password(&self) -> bool {
        matches!(self.key_mgmt.as_str(), "wpa-psk" | "sae")
    }
}

/// An access point: the connected one, or one in the nearby list.
#[derive(Clone)]
struct Point {
    /// The adapter that saw this access point. Only needed for nearby networks.
    device: String,
    path: String,
    name: String,
    strength: u8,
    join: Join,
    seen: Instant,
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
    }
}

/// What the user is doing with network `name`.
enum Op {
    /// Its row asks for a password; `error` says why when one was rejected.
    Password {
        name: String,
        error: String,
    },
    /// A saved profile is connecting; `password` when it can take one.
    Connect {
        device: String,
        name: String,
        password: bool,
    },
    /// A new network is being joined; `profile` is the one it added, deleted if joining fails.
    Join {
        device: String,
        name: String,
        secured: bool,
        profile: String,
    },
    Failed {
        name: String,
        error: String,
    },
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

#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    Starting,
    /// NetworkManager isn't running.
    Gone,
    Ready,
}

#[derive(Default)]
struct State {
    phase: Phase,
    conn: Option<Connection>,
    wifi_on: bool,
    devices: BTreeMap<String, Device>,
    active: HashMap<String, Active>,
    profiles: Vec<Profile>,
    /// The connected access point, once read, and the following of its strength by path.
    ap: Option<Point>,
    ap_following: Option<(String, Task)>,
    nearby: Vec<Point>,
    scanning: bool,
    scan_error: String,
    scanned: Option<SystemTime>,
    op: Option<Op>,
    /// What connects this machine, to look for tailscaled again when it changes.
    link: (String, bool),
    following: Vec<Task>,
    /// While the panel shows: the following of the access points, and a read of the list due.
    watching: Vec<Task>,
    reread: slint::Timer,
    ago: Option<slint::Timer>,
}

impl State {
    fn wifi_device(&self) -> Option<(&String, &Device)> {
        self.devices.iter().find(|(_, d)| d.kind == DEVICE_WIFI)
    }

    fn wifi_ready(&self) -> bool {
        self.wifi_on && self.wifi_device().is_some()
    }

    fn wired(&self) -> Option<&Device> {
        self.devices.values().find(|d| d.kind == DEVICE_WIRED && d.state == DEVICE_ACTIVATED)
    }

    fn wifi_active(&self, state: u32) -> Option<(&String, &Active)> {
        self.active.iter().find(|(_, a)| a.kind == WIFI && a.state == state)
    }

    /// The connected network's name, "" for none.
    fn connected(&self) -> &str {
        match (&self.ap, self.wifi_active(ACTIVATED)) {
            (Some(ap), Some(_)) if !ap.name.is_empty() => &ap.name,
            (_, Some((_, a))) => self.profile_name(a),
            _ => "",
        }
    }

    fn profile_name<'a>(&'a self, a: &'a Active) -> &'a str {
        self.profiles.iter().find(|p| p.path == a.profile && !p.ssid.is_empty()).map_or(&a.id, |p| &p.ssid)
    }

    /// NetworkManager can keep several profiles for one SSID. Its availability
    /// list also accounts for adapter restrictions beyond the interface name.
    fn saved(&self, ap: &Point) -> Option<&Profile> {
        let device = self.devices.get(&ap.device)?;
        self.profiles.iter().find(|p| p.kind == WIFI && p.ssid == ap.name && p.usable_on(device))
    }

    fn target(&self, name: &str) -> Option<(Point, Option<Profile>)> {
        let ap = self.nearby.iter().find(|p| p.name == name && self.devices.contains_key(&p.device))?;
        Some((ap.clone(), self.saved(ap).cloned()))
    }

    /// Whether network `name` is on its way up.
    fn busy(&self, name: &str) -> bool {
        matches!(&self.op, Some(Op::Join { name: n, .. } | Op::Connect { name: n, .. }) if n == name)
            || self.wifi_active(ACTIVATING).is_some_and(|(_, a)| self.profile_name(a) == name)
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    static NETWORKS: Rc<VecModel<WifiNetwork>> = Rc::new(VecModel::default());
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn conn() -> Option<Connection> {
    with(|s| s.conn.clone())
}

/// Runs `f` with the bus on the loop.
fn on_bus<F: Future<Output = ()> + 'static>(f: impl FnOnce(Connection) -> F) {
    if let Some(conn) = conn() {
        let _ = slint::spawn_local(f(conn));
    }
}

fn path(p: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(p).unwrap_or_else(|_| OwnedObjectPath::try_from("/").unwrap())
}

/// The VPN and WireGuard profiles, each with its active connection's state (0 when down).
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

/// The active connection of the profile `uuid`.
pub fn active_path(uuid: &str) -> Option<String> {
    with(|s| s.active.iter().find(|(_, a)| a.uuid == uuid).map(|(p, _)| p.clone()))
}

/// The bar's icon for what is connected, below airplane mode.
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

/// Reads NetworkManager's objects, following their changes first so none is missed.
fn load() {
    let _ = slint::spawn_local(async {
        let Ok(conn) = bus::system().await else { return };
        if with(|s| s.following.is_empty()) {
            follow(&conn);
        }
        let Ok(objects) = bus::objects(&conn, NM, "/org/freedesktop").await else {
            with(|s| s.phase = Phase::Gone);
            return update();
        };
        with(|s| {
            s.conn = Some(conn.clone());
            s.phase = Phase::Ready;
            s.devices.clear();
            s.active.clear();
            for (path, ifaces) in &objects {
                if let Some(root) = ifaces.get(NM) {
                    s.wifi_on = bus::get(root, "WirelessEnabled").unwrap_or(false);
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

/// Reads the profiles NetworkManager doesn't have here yet, and drops the ones it no longer has.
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
    let section = |name: &str| settings.get(name);
    let text = |name: &str, key: &str| section(name).and_then(|s| bus::get::<String>(s, key)).unwrap_or_default();
    let ssid = section(WIFI).and_then(|w| bus::get::<Vec<u8>>(w, "ssid")).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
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

/// Follows what the bar needs: the manager's own properties, the active connections, the
/// devices' states, the profiles, and NetworkManager coming and going.
fn follow(conn: &Connection) {
    let following = vec![
        bus::follow(
            conn,
            |r| bus::changes(r.sender(NM)?.path(ROOT)?),
            |msg| {
                let Some((_, props)) = bus::changed(&msg) else { return };
                if let Some(on) = bus::get::<bool>(&props, "WirelessEnabled") {
                    with(|s| s.wifi_on = on);
                }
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
                let (Some(path), Ok((state, _, reason))) = (msg.header().path().map(|p| p.to_string()), msg.body().deserialize::<(u32, u32, u32)>()) else {
                    return;
                };
                let joining = with(|s| {
                    let Some(d) = s.devices.get_mut(&path) else { return false };
                    d.state = state;
                    matches!(&s.op, Some(Op::Connect { device, .. } | Op::Join { device, .. }) if device == &path)
                });
                if joining && state == DEVICE_FAILED {
                    failed(reason);
                }
                update();
            },
        ),
        bus::follow(
            conn,
            |r| r.sender(NM)?.path_namespace(SETTINGS),
            |msg: Message| {
                let member = msg.header().member().map(|m| m.to_string()).unwrap_or_default();
                let path = msg.header().path().map(|p| p.to_string()).unwrap_or_default();
                match member.as_str() {
                    "NewConnection" | "ConnectionRemoved" => on_bus(|conn| async move { load_profiles(&conn).await }),
                    "Updated" => on_bus(|conn| async move {
                        read_profile(&conn, &path).await;
                        update();
                    }),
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
                        s.phase = Phase::Gone;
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

/// Reads the devices or active connections in `paths` not known yet.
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

/// Follows the connected access point's strength, when it changes.
fn follow_ap() {
    let wanted = with(|s| s.wifi_active(ACTIVATED).map(|(_, a)| a.ap.clone()).filter(|p| p != "/"));
    if with(|s| s.ap_following.as_ref().map(|(p, _)| p) == wanted.as_ref()) {
        return;
    }
    with(|s| {
        s.ap = None;
        s.ap_following = None;
    });
    let (Some(path), Some(conn)) = (wanted, conn()) else { return };
    let at = path.clone();
    let following = bus::follow(
        &conn,
        |r| bus::changes(r.sender(NM)?.path(at)?),
        |msg| {
            let Some(strength) = bus::changed(&msg).and_then(|(_, props)| bus::get::<u8>(&props, "Strength")) else { return };
            let before = with(|s| s.ap.as_mut().map(|ap| std::mem::replace(&mut ap.strength, strength)));
            // At rest only a step of the bar's icon shows.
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

// ── What it shows ──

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
            s.scanned = None;
            s.scan_error.clear();
            s.watching.clear();
            s.reread.stop();
        }
        (changed, ready && s.ago.is_some() && s.watching.is_empty())
    });
    // The panel can open before NetworkManager appears, or while Wi-Fi is off.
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
                let busy = s.busy(&p.name);
                let saved = s.saved(p).is_some();
                let detail = if busy {
                    "Connecting…".into()
                } else {
                    format!("{}{} · {}%", if saved { "Saved · " } else { "" }, if p.join.open() { "Open" } else { "Secured" }, p.strength)
                };
                WifiNetwork { name: p.name.as_str().into(), detail: detail.into(), icon: signal_icon(p.strength).into(), saved, busy }
            })
            .collect::<Vec<_>>()
    });
    let networks = NETWORKS.with(|n| {
        crate::components::sync_rows(n, rows);
        n.clone()
    });
    let apply = with(|s| {
        let connected = s.connected().to_string();
        let ap = s.ap.as_ref().filter(|_| !connected.is_empty());
        let detail = ap.map(|ap| format!("Connected · {} · {}%", if ap.join.open() { "Open" } else { "Secured" }, ap.strength)).unwrap_or_default();
        let icon = ap.map_or("wifi", |ap| signal_icon(ap.strength));
        let connecting = match (s.wifi_active(ACTIVATING), &s.op) {
            (Some((_, a)), _) => s.profile_name(a).to_string(),
            (None, Some(Op::Join { name, .. })) => name.clone(),
            _ => String::new(),
        };
        let password = if let Some(Op::Password { name, .. }) = &s.op { name.clone() } else { String::new() };
        let error = s.op.as_ref().map(|op| op.error().to_string()).unwrap_or_default();
        let error_name = s.op.as_ref().filter(|_| !error.is_empty()).map(|op| op.name().to_string()).unwrap_or_default();
        let in_list = s.nearby.iter().any(|p| p.name == error_name);
        let status = if s.scanning {
            "Scanning…".into()
        } else if !s.scan_error.is_empty() {
            "Scan failed".into()
        } else {
            s.scanned.map(|t| format!("Scanned {}", crate::notifications::ago(t))).unwrap_or_default()
        };
        let wired = s.wired().map(|d| d.iface.clone());
        let (has_wifi, wifi_on, ready, scanning, scanned) = (s.wifi_device().is_some(), s.wifi_on, s.wifi_ready(), s.scanning, s.scanned.is_some());
        let scan_error = s.scan_error.clone();
        move |w: &windows::Win| {
            let g = w.global::<crate::Network>();
            g.set_wired_connected(wired.is_some());
            g.set_wired_name(wired.as_deref().unwrap_or("Ethernet").into());
            g.set_has_wifi_device(has_wifi);
            g.set_wifi_enabled(wifi_on);
            g.set_wifi_ready(ready);
            g.set_wifi_scanning(scanning);
            g.set_scan_error(scan_error.as_str().into());
            g.set_has_scanned(scanned);
            g.set_nearby_status(status.as_str().into());
            g.set_connected_wifi_name(connected.as_str().into());
            g.set_connected_wifi_detail(detail.as_str().into());
            g.set_connected_wifi_icon(icon.into());
            g.set_connecting_wifi_name(connecting.as_str().into());
            g.set_password_row_name(password.as_str().into());
            g.set_connect_error_name(error_name.as_str().into());
            g.set_connect_error(error.as_str().into());
            g.set_connect_error_in_list(in_list);
            g.set_networks(ModelRc::from(networks.clone()));
        }
    });
    windows::publish("network.wifi", apply);
}

pub fn describe() -> String {
    with(|s| {
        let connected = s.connected();
        format!(
            "wifi={}, connected={}, wired={}, nearby={}",
            if s.wifi_on { "on" } else { "off" },
            if connected.is_empty() { "none" } else { connected },
            if s.wired().is_some() { "on" } else { "off" },
            s.nearby.len()
        )
    })
}

// ── The nearby list ──

/// Reads NetworkManager's access points: a scan's list replaces what was there; a look adds
/// to it, as NetworkManager forgets networks a few minutes after a scan.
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
                // Prefer a usable saved connection over a stronger signal on a different adapter.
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
                .collect();
            found.extend(kept);
        } else {
            s.scanned = Some(SystemTime::now());
        }
        s.nearby = found;
    });
}

/// An access point NetworkManager added or dropped while the panel shows: the list is read
/// again, once for a burst of them.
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
    let found = with(|s| {
        s.nearby.iter_mut().find(|p| p.path == path).map(|p| {
            p.strength = strength;
            p.seen = Instant::now();
        })
    });
    if found.is_some() {
        publish();
    }
}

/// Asks for one scan and lists what it found once NetworkManager says it is done.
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

/// Connect with a compatible saved profile or join the selected access point.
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

/// Brings a saved profile up, with a new password when one was typed.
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
            done = bus::call::<OwnedObjectPath>(&conn, NM, ROOT, NM, "ActivateConnection", &(path(&profile.path), path(&ap.device), path(&ap.path)))
                .await
                .map(drop);
        }
        if let Err(e) = done {
            give_up(error_text(&e), false);
        }
    });
}

/// Joins a network new to NetworkManager, as a profile of its own.
fn add(ap: Point, password: &str) {
    let name = ap.name.as_str();
    let join = ap.join;
    with(|s| s.op = Some(Op::Join { device: ap.device.clone(), name: name.into(), secured: !password.is_empty(), profile: String::new() }));
    let mut settings: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
    settings.insert("connection", HashMap::from([("id", Value::from(name.to_string())), ("type", Value::from(WIFI))]));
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
            bus::call::<(OwnedObjectPath, OwnedObjectPath)>(&conn, NM, ROOT, NM, "AddAndActivateConnection", &(settings, path(&ap.device), path(&ap.path)))
                .await;
        match added {
            Ok((profile, _)) => with(|s| {
                if let Some(Op::Join { profile: p, .. }) = &mut s.op {
                    *p = profile.to_string();
                }
            }),
            Err(e) => give_up(error_text(&e), false),
        }
    });
}

/// The Wi-Fi device failed to bring the network up, for `reason`.
fn failed(reason: u32) {
    let error = match reason {
        7 => "A password is required or the saved password was rejected.",
        8..=11 => "Authentication failed. Check the password and try again.",
        53 => "The network is no longer in range. Scan again and retry.",
        _ => "Could not connect to the network.",
    };
    give_up(error.into(), matches!(reason, 7..=11));
}

/// Ends the connect or join in flight with `error`; a profile it added goes.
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
        on_bus(|conn| async move {
            let _ = bus::call::<()>(&conn, NM, &profile, PROFILE, "Delete", &()).await;
        });
    }
    update();
}

/// Closes the password prompt, or forgets the last failure.
pub fn cancel_prompt() {
    with(|s| {
        if matches!(s.op, Some(Op::Password { .. } | Op::Failed { .. })) {
            s.op = None;
        }
    });
    update();
}

/// Forget only the profile that the displayed row would activate.
pub fn forget(name: &str) {
    let Some((_, Some(profile))) = with(|s| s.target(name)) else { return };
    on_bus(|conn| async move {
        let _ = bus::call::<()>(&conn, NM, &profile.path, PROFILE, "Delete", &()).await;
    });
}

pub fn disconnect() {
    let Some(active) = with(|s| s.wifi_active(ACTIVATED).map(|(p, _)| p.clone())) else { return };
    on_bus(|conn| async move {
        let _ = bus::call::<()>(&conn, NM, ROOT, NM, "DeactivateConnection", &(path(&active),)).await;
    });
}

/// Fetch the current profile when connecting. WireGuard has no VPN section.
pub async fn vpn_settings(uuid: &str) -> Result<bus::Props, String> {
    let conn = conn().ok_or("NetworkManager isn't running.")?;
    let (profile, _) = vpns().into_iter().find(|(p, _)| p.uuid == uuid).ok_or("Unknown VPN profile.")?;
    let mut settings: HashMap<String, bus::Props> = bus::call(&conn, NM, &profile.path, PROFILE, "GetSettings", &()).await.map_err(|e| error_text(&e))?;
    Ok(settings.remove("vpn").unwrap_or_default())
}

/// Deactivates the active connection at `active`; its error, if any.
pub async fn deactivate(active: String) -> Result<(), String> {
    let conn = conn().ok_or("NetworkManager isn't running.")?;
    bus::call::<()>(&conn, NM, ROOT, NM, "DeactivateConnection", &(path(&active),)).await.map_err(|e| error_text(&e))
}

pub fn wifi_enabled() -> bool {
    with(|s| s.wifi_on)
}

pub fn set_wifi(on: bool) {
    on_bus(|conn| async move {
        let _ = bus::set(&conn, NM, ROOT, NM, "WirelessEnabled", on).await;
    });
}

/// The panel opened (`true`) or closed: while it shows, it reads the list as it stands and
/// follows it, never scanning, and keeps its "Scanned … ago" current.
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
        let ap = Point { device: "/wifi".into(), path: "/ap".into(), name: "Lab".into(), join: Join::WpaPsk, strength: 90, seen: Instant::now() };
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

        // No eligible profile means join as new. Keep the other adapters' profiles.
        s.devices.get_mut(&ap.device).unwrap().available = Some(Vec::new());
        assert!(s.saved(&ap).is_none());

        // Without an availability list an explicit interface binding still applies.
        s.devices.get_mut(&ap.device).unwrap().available = None;
        assert_eq!(s.saved(&ap).unwrap().id, "restricted");
        s.profiles.truncate(1);
        assert!(s.saved(&ap).is_none());
    }

    #[test]
    fn reads_access_point_security() {
        assert_eq!(Join::of(0, 0, 0), Join::Open);
        assert_eq!(Join::of(0x1, 0, 0), Join::Other); // WEP
        assert_eq!(Join::of(0x1, 0x100 | 0x8, 0x100 | 0x8), Join::WpaPsk);
        assert_eq!(Join::of(0x1, 0, 0x400 | 0x100), Join::Sae); // WPA2/WPA3 transition
        assert_eq!(Join::of(0x1, 0x200, 0x200), Join::Other); // 802.1X
        assert_eq!(Join::of(0, 0, 0x800), Join::Owe);
    }
}
