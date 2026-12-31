//! Wi-Fi and wired networking through NetworkManager, and the profiles and active connections the
//! VPNs read. Networks that were around stay listed for ten minutes (`KEEP`), and activating
//! always passes `/` as `specific_object`, so NetworkManager matches or probes the SSID instead of
//! rejecting an access point that aged out.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use slint::VecModel;
use zbus::zvariant::{OwnedObjectPath, Value};

use super::{radio, tailscale, vpn};
use crate::core::{
    all,
    bus::{self, Follow, Mirror, News, Part, Props},
    windows, within,
};
use crate::{NetworkState, WifiNetwork};

const NM: &str = "org.freedesktop.NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";
const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
const PROFILE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const DEVICES: &str = "/org/freedesktop/NetworkManager/Devices";
const AP_DIR: &str = "/org/freedesktop/NetworkManager/AccessPoint";
const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const WIFI: &str = "802-11-wireless";
const WIFI_SECURITY: &str = "802-11-wireless-security";
const KEEP: Duration = Duration::from_secs(600);

const DEVICE_WIRED: u32 = 1;
const DEVICE_WIFI: u32 = 2;
const DEVICE_UNMANAGED: u32 = 10;
const DEVICE_UNAVAILABLE: u32 = 20;
const DEVICE_DISCONNECTED: u32 = 30;
const DEVICE_PREPARE: u32 = 40;
const DEVICE_DEACTIVATING: u32 = 110;
const DEVICE_FAILED: u32 = 120;

/// Whether a connection is up.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Off,
    Connecting,
    On,
    Leaving,
}

impl Link {
    fn of(state: u32) -> Self {
        match state {
            1 => Link::Connecting,
            2 => Link::On,
            3 => Link::Leaving,
            _ => Link::Off,
        }
    }
}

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
}

struct Active {
    path: String,
    kind: String,
    id: String,
    uuid: String,
    link: Link,
    ap: String,
    profile: String,
    devices: Vec<OwnedObjectPath>,
}

#[derive(Clone, Default)]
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
    /// For an access point in range, NetworkManager says which profiles can bring it up. It says
    /// nothing of one that left, which the name and the adapter then match.
    fn fits(&self, ap: &Point, device: &Device) -> bool {
        self.kind == WIFI
            && self.ssid == ap.name
            && (self.iface.is_empty() || self.iface == device.iface)
            && (!ap.live || device.available.as_ref().is_none_or(|paths| paths.iter().any(|p| p.as_str() == self.path)))
    }

    fn takes_password(&self) -> bool {
        matches!(self.key_mgmt.as_str(), "wpa-psk" | "sae")
    }
}

#[derive(Clone)]
struct Point {
    device: String,
    name: String,
    strength: u8,
    join: Join,
    seen: Instant,
    /// False once it left NetworkManager's list and is only remembered.
    live: bool,
}

impl Point {
    fn of(device: &str, props: &Props) -> Point {
        let num = |key| bus::get::<u32>(props, key).unwrap_or(0);
        Point {
            device: device.into(),
            name: bus::get::<Vec<u8>>(props, "Ssid").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default(),
            strength: bus::get(props, "Strength").unwrap_or(0),
            join: Join::of(num("Flags"), num("WpaFlags"), num("RsnFlags")),
            seen: Instant::now(),
            live: true,
        }
    }

    fn security(&self) -> &'static str {
        if self.join.open() { "Open" } else { "Secured" }
    }
}

enum Op {
    Password {
        name: String,
        error: String,
    },
    /// `added` is the profile a first connection made, deleted again if it fails.
    Joining {
        device: String,
        name: String,
        password: bool,
        added: String,
    },
    Failed {
        name: String,
        error: String,
    },
}

impl Op {
    fn name(&self) -> &str {
        match self {
            Op::Password { name, .. } | Op::Joining { name, .. } | Op::Failed { name, .. } => name,
        }
    }

    fn error(&self) -> &str {
        match self {
            Op::Password { error, .. } | Op::Failed { error, .. } => error,
            Op::Joining { .. } => "",
        }
    }
}

#[derive(Default)]
struct State {
    profiles: Vec<Profile>,
    nearby: Vec<Point>,
    scanning: bool,
    scanned: bool,
    scan_error: String,
    op: Option<Op>,
    /// The Wi-Fi network and whether the wire is connected, as last told to Tailscale.
    link: (String, bool),
    /// The bar's icon, as last published.
    icon: &'static str,
    panel: bool,
    follow: Option<Follow>,
    /// The connected access point, for its strength.
    ap: Option<(String, Follow)>,
    /// The access points in range, while the panel shows them or a scan runs.
    around: Option<Follow>,
    /// Whether they were read, which happens once ahead of the panel, for it to open with them.
    looked: bool,
}

thread_local! {
    static MIRROR: Mirror = Mirror::new(NM, "/org/freedesktop");
    static STATE: RefCell<State> = RefCell::default();
    static NETWORKS: Rc<VecModel<WifiNetwork>> = Rc::new(VecModel::default());
}

pub fn model() -> Rc<VecModel<WifiNetwork>> {
    NETWORKS.with(Rc::clone)
}

fn nm() -> Mirror {
    MIRROR.with(Clone::clone)
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with_borrow_mut(f)
}

fn path(p: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(p).unwrap_or_default()
}

// ── What NetworkManager says ──

pub fn wifi_enabled() -> bool {
    let on = |name| nm().get::<bool>(ROOT, NM, name);
    on("WirelessEnabled").unwrap_or(false) && on("WirelessHardwareEnabled").unwrap_or(true)
}

fn wifi_device() -> Option<String> {
    nm().each(DEVICE).into_iter().find(|(_, props)| bus::get(props, "DeviceType") == Some(DEVICE_WIFI)).map(|(path, _)| path)
}

fn wifi_ready() -> bool {
    wifi_enabled() && wifi_device().is_some()
}

fn device(path: &str) -> Option<Device> {
    let props = nm().props(path, DEVICE);
    Some(Device { iface: bus::get(&props, "Interface")?, available: bus::get(&props, "AvailableConnections") })
}

fn actives() -> Vec<Active> {
    let active = |(path, props): (String, Rc<Props>)| {
        let text = |name| bus::text(&props, name).unwrap_or_default();
        Active {
            path,
            kind: text("Type"),
            id: text("Id"),
            uuid: text("Uuid"),
            link: Link::of(bus::get(&props, "State").unwrap_or(0)),
            ap: text("SpecificObject"),
            profile: text("Connection"),
            devices: bus::get(&props, "Devices").unwrap_or_default(),
        }
    };
    nm().each(ACTIVE).into_iter().map(active).collect()
}

fn wifi_active(actives: &[Active], link: Link) -> Option<&Active> {
    actives.iter().find(|a| a.kind == WIFI && a.link == link)
}

/// The connected Ethernet adapter's name.
fn wired(actives: &[Active]) -> Option<String> {
    let devices = actives.iter().filter(|a| a.link == Link::On).flat_map(|a| &a.devices);
    devices
        .map(|path| nm().props(path, DEVICE))
        .find(|props| bus::get(props, "DeviceType") == Some(DEVICE_WIRED))
        .and_then(|props| bus::get(&props, "Interface"))
}

/// The connected access point.
fn connected_ap(actives: &[Active]) -> Option<Point> {
    let props = nm().props(&wifi_active(actives, Link::On)?.ap, AP);
    (!props.is_empty()).then(|| Point::of("", &props))
}

fn is_vpn(kind: &str) -> bool {
    matches!(kind, "vpn" | "wireguard")
}

pub fn vpns() -> Vec<(Profile, Link)> {
    let actives = actives();
    let link = |p: &Profile| actives.iter().find(|a| a.uuid == p.uuid).map_or(Link::Off, |a| a.link);
    let mut list: Vec<_> = with(|s| s.profiles.iter().filter(|p| is_vpn(&p.kind)).map(|p| (p.clone(), link(p))).collect());
    list.sort_by(|(a, _), (b, _)| a.id.cmp(&b.id));
    list
}

pub fn active_path(uuid: &str) -> Option<String> {
    actives().into_iter().find(|a| a.uuid == uuid).map(|a| a.path)
}

impl State {
    fn profile_name(&self, a: &Active) -> String {
        self.profiles.iter().find(|p| p.path == a.profile && !p.ssid.is_empty()).map_or(&a.id, |p| &p.ssid).clone()
    }

    /// The connected Wi-Fi network's name, or nothing.
    fn connected(&self, actives: &[Active]) -> String {
        let named = || wifi_active(actives, Link::On).map(|a| self.profile_name(a));
        connected_ap(actives).map(|ap| ap.name).filter(|name| !name.is_empty()).or_else(named).unwrap_or_default()
    }

    fn saved(&self, ap: &Point) -> Option<&Profile> {
        let device = device(&ap.device)?;
        self.profiles.iter().find(|p| p.fits(ap, &device))
    }

    fn target(&self, name: &str) -> Option<(Point, Option<Profile>)> {
        let ap = self.nearby.iter().find(|p| p.name == name)?;
        Some((ap.clone(), self.saved(ap).cloned()))
    }

    fn joining(&self) -> Option<&str> {
        self.op.as_ref().filter(|op| matches!(op, Op::Joining { .. })).map(Op::name)
    }

    /// The network being connected to, by Speshell or another program.
    fn connecting(&self, actives: &[Active]) -> String {
        wifi_active(actives, Link::Connecting).map(|a| self.profile_name(a)).or_else(|| self.joining().map(str::to_string)).unwrap_or_default()
    }

    /// Takes the access points in range, the best of each name. Unless a scan just told them all,
    /// those that left stay for `KEEP`.
    fn look_around(&mut self, scanned: bool) {
        let nm = nm();
        let mut found: Vec<Point> = Vec::new();
        for (device, wireless) in nm.each(WIRELESS) {
            for path in bus::get::<Vec<OwnedObjectPath>>(&wireless, "AccessPoints").unwrap_or_default() {
                let ap = Point::of(&device, &nm.props(&path, AP));
                let rank = |p: &Point| (self.saved(p).is_some(), p.strength);
                match found.iter_mut().find(|p| p.name == ap.name) {
                    _ if ap.name.is_empty() => {}
                    Some(best) if rank(&ap) > rank(best) => *best = ap,
                    Some(_) => {}
                    None => found.push(ap),
                }
            }
        }
        if !scanned {
            let left = self.nearby.drain(..).filter(|p| device(&p.device).is_some() && !found.iter().any(|f| f.name == p.name));
            let left: Vec<Point> = left.map(|p| Point { live: false, ..p }).collect();
            found.extend(left);
        }
        self.nearby = found;
    }
}

// ── Following it ──

pub fn start() {
    let follow = nm().follow(
        vec![
            Part::Object(ROOT.into(), NM),
            Part::Object(SETTINGS_PATH.into(), SETTINGS),
            Part::Listed(NM, "Devices", DEVICE),
            Part::Listed(NM, "ActiveConnections", ACTIVE),
            Part::Changes(ACTIVE),
            Part::Signal(DEVICES, DEVICE, "StateChanged"),
            Part::Signal(SETTINGS_PATH, PROFILE, "Updated"),
        ],
        heard,
    );
    with(|s| s.follow = Some(follow));
}

fn heard(news: News) {
    match news {
        News::Loaded => {
            if nm().each(NM).is_empty() {
                with(|s| s.op = None);
            }
            sync_profiles(true);
        }
        News::Changed => sync_profiles(false),
        News::Signal(msg) => {
            let from = msg.header().path().map(|p| p.to_string()).unwrap_or_default();
            match msg.body().deserialize::<(u32, u32, u32)>() {
                Ok((state, old, reason)) => device_changed(&from, state, old, reason),
                Err(_) => read_profiles(vec![from]),
            }
        }
    }
    update();
}

/// Reads the profiles that came, or all of them, and lets go of those that left.
fn sync_profiles(all: bool) {
    let listed: Vec<OwnedObjectPath> = nm().get(SETTINGS_PATH, SETTINGS, "Connections").unwrap_or_default();
    let new = with(|s| {
        s.profiles.retain(|p| listed.iter().any(|path| path.as_str() == p.path));
        let known = |path: &str| s.profiles.iter().any(|p| p.path == path);
        let new: Vec<String> = listed.iter().filter(|path| all || !known(path)).map(|path| path.to_string()).collect();
        // Known from now on, so that the next change doesn't read them again.
        let unread: Vec<Profile> = new.iter().filter(|path| !known(path)).map(|path| Profile { path: path.clone(), ..Default::default() }).collect();
        s.profiles.extend(unread);
        new
    });
    if !new.is_empty() {
        read_profiles(new);
    }
}

fn read_profiles(paths: Vec<String>) {
    let _ = slint::spawn_local(async move {
        for read in all(paths.into_iter().map(read_profile)).await {
            with(|s| {
                if let Some(profile) = s.profiles.iter_mut().find(|p| p.path == read.path) {
                    *profile = read;
                }
            });
        }
        update();
    });
}

async fn settings(profile: &str) -> zbus::Result<HashMap<String, Props>> {
    nm().call(profile, PROFILE, "GetSettings", &()).await
}

async fn read_profile(path: String) -> Profile {
    let settings = settings(&path).await.unwrap_or_default();
    let text = |name: &str, key: &str| settings.get(name).and_then(|s| bus::text(s, key)).unwrap_or_default();
    Profile {
        path,
        uuid: text("connection", "uuid"),
        id: text("connection", "id"),
        kind: text("connection", "type"),
        ssid: settings.get(WIFI).and_then(|w| bus::get::<Vec<u8>>(w, "ssid")).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default(),
        iface: text("connection", "interface-name"),
        key_mgmt: text(WIFI_SECURITY, "key-mgmt"),
    }
}

/// Ends the joining under way when its adapter says it failed.
fn device_changed(device: &str, state: u32, old: u32, reason: u32) {
    let joining = with(|s| matches!(&s.op, Some(Op::Joining { device: d, .. }) if d == device));
    let stopped = matches!(state, DEVICE_UNMANAGED | DEVICE_UNAVAILABLE | DEVICE_DISCONNECTED | DEVICE_DEACTIVATING) && old >= DEVICE_PREPARE;
    if joining && (state == DEVICE_FAILED || (stopped && !matches!(reason, 0 | 2))) {
        failed(reason);
    } else if joining
        && stopped
        && let Some(Op::Joining { added, .. }) = with(|s| s.op.take())
    {
        delete_profile(&added);
    }
}

/// Follows the connected access point, whose strength the bar shows.
fn follow_ap(actives: &[Active]) {
    let ap = wifi_active(actives, Link::On).map(|a| a.ap.clone()).filter(|path| path != "/");
    if with(|s| s.ap.as_ref().map(|(path, _)| path) == ap.as_ref()) {
        return;
    }
    let follow = ap.map(|path| {
        let follow = nm().follow(vec![Part::Object(path.clone(), AP)], |_| {
            if with(|s| s.panel || s.icon != bar_icon(&self::actives())) {
                update();
            }
        });
        (path, follow)
    });
    with(|s| s.ap = follow);
}

fn follow_around(ready: bool) {
    let wanted = with(|s| (ready && (s.panel || s.scanning || !s.looked)) != s.around.is_some());
    if !wanted {
        return;
    }
    let follow = with(|s| s.around.is_none()).then(|| {
        nm().follow(vec![Part::Under(DEVICES, DEVICE), Part::Under(DEVICES, WIRELESS), Part::Under(AP_DIR, AP)], |_| {
            with(|s| {
                s.look_around(false);
                s.looked = true;
            });
            update();
        })
    });
    with(|s| s.around = follow);
}

pub fn shown(open: bool) {
    with(|s| s.panel = open);
    update();
}

fn update() {
    let actives = actives();
    let (ready, wired) = (wifi_ready(), wired(&actives).is_some());
    let (relinked, panel) = with(|s| {
        let connected = s.connected(&actives);
        if !ready || s.joining() == Some(connected.as_str()) {
            s.op = None;
        }
        if !ready {
            s.nearby.clear();
            s.scan_error.clear();
            (s.scanned, s.looked) = (false, false);
        }
        let link = (connected, wired);
        (std::mem::replace(&mut s.link, link.clone()) != link, s.panel)
    });
    follow_ap(&actives);
    follow_around(ready);
    if relinked {
        tailscale::refresh();
    }
    publish_with(&actives);
    if panel {
        vpn::publish();
    }
}

// ── Publishing ──

fn signal_icon(strength: u8) -> &'static str {
    match strength {
        76.. => "wifi",
        51.. => "wifi-medium",
        26.. => "wifi-low",
        _ => "wifi-empty",
    }
}

/// Airplane mode, then a VPN, the wire, or the Wi-Fi's strength.
fn bar_icon(actives: &[Active]) -> &'static str {
    if radio::airplane() {
        "airplane"
    } else if actives.iter().any(|a| is_vpn(&a.kind) && a.link == Link::On) {
        "vpn"
    } else if wired(actives).is_some() {
        "network-wired"
    } else if wifi_active(actives, Link::On).is_some() {
        connected_ap(actives).map_or("wifi", |ap| signal_icon(ap.strength))
    } else {
        "wifi-off"
    }
}

impl State {
    fn rows(&self, actives: &[Active]) -> Vec<WifiNetwork> {
        let (connected, connecting) = (self.connected(actives), self.connecting(actives));
        // The panel shows this one above the list.
        let current = if connected.is_empty() { &connecting } else { &connected };
        let listed = self.nearby.iter().filter(|p| p.name != *current && (p.live || p.seen.elapsed() <= KEEP));
        let mut listed: Vec<(bool, &Point)> = listed.map(|p| (self.saved(p).is_some(), p)).collect();
        listed.sort_by(|(a_saved, a), (b_saved, b)| b_saved.cmp(a_saved).then(b.strength.cmp(&a.strength)).then(a.name.cmp(&b.name)));
        let row = |(saved, p): (bool, &Point)| {
            let busy = p.name == connecting || self.joining() == Some(&p.name);
            WifiNetwork { name: p.name.as_str().into(), icon: signal_icon(p.strength).into(), saved, secured: !p.join.open(), busy }
        };
        listed.into_iter().map(row).collect()
    }

    fn view(&self, actives: &[Active], rows: &[WifiNetwork]) -> NetworkState {
        let ap = connected_ap(actives);
        let error = self.op.as_ref().filter(|op| !op.error().is_empty());
        let error_for = error.map_or("", Op::name);
        NetworkState {
            icon: self.icon.into(),
            radios: radio::available(),
            airplane: radio::airplane(),
            wired: wired(actives).unwrap_or_default().into(),
            wifi_device: wifi_device().is_some(),
            wifi_enabled: wifi_enabled(),
            scanning: self.scanning,
            scanned: self.scanned,
            scan_error: self.scan_error.as_str().into(),
            connected: self.connected(actives).into(),
            connected_detail: ap.as_ref().map(|ap| format!("Connected · {} · {}%", ap.security(), ap.strength)).unwrap_or_default().into(),
            connected_icon: ap.map_or("wifi", |ap| signal_icon(ap.strength)).into(),
            connecting: self.connecting(actives).into(),
            password_for: if let Some(Op::Password { name, .. }) = &self.op { name.as_str() } else { "" }.into(),
            error: error.map_or("", Op::error).into(),
            error_for: error_for.into(),
            error_in_list: rows.iter().any(|row| row.name == error_for),
        }
    }
}

pub fn publish() {
    publish_with(&actives());
}

fn publish_with(actives: &[Active]) {
    let (state, rows) = with(|s| {
        s.icon = bar_icon(actives);
        let rows = s.panel.then(|| s.rows(actives));
        (s.view(actives, rows.as_deref().unwrap_or(&[])), rows)
    });
    if let Some(r) = rows {
        NETWORKS.with(|model| crate::components::sync_rows(model, r));
    }
    windows::publish("network", move |w| w.global::<crate::Network>().set_state(state.clone()));
}

pub fn describe() -> String {
    let actives = actives();
    let on = |on| if on { "on" } else { "off" };
    let (connected, nearby) = with(|s| (s.connected(&actives), s.nearby.len()));
    let connected = if connected.is_empty() { "none" } else { &connected };
    format!("wifi={}, connected={connected}, wired={}, nearby={nearby}", on(wifi_enabled()), on(wired(&actives).is_some()))
}

// ── Scanning ──

pub fn scan() {
    let Some(device) = wifi_device().filter(|_| wifi_enabled() && !with(|s| s.scanning)) else { return };
    with(|s| {
        s.scanning = true;
        s.scan_error.clear();
    });
    update();
    let _ = slint::spawn_local(async move {
        let scanned = request_scan(&device).await;
        with(|s| {
            s.scanning = false;
            match scanned {
                Ok(()) => {
                    s.scanned = true;
                    s.look_around(true);
                }
                Err(e) => s.scan_error = error_text(&e),
            }
        });
        update();
    });
}

/// Asks the adapter for a scan and waits for its end.
async fn request_scan(device: &str) -> zbus::Result<()> {
    let nm = nm();
    let limit = Duration::from_secs(15);
    // With the panel closed, the scan is what follows the adapter.
    within(limit, nm.until(|| !nm.props(device, WIRELESS).is_empty())).await;
    let last = || nm.get::<i64>(device, WIRELESS, "LastScan");
    let before = last();
    nm.call::<()>(device, WIRELESS, "RequestScan", &(HashMap::<&str, Value>::new(),)).await?;
    within(limit, nm.until(|| last() != before)).await;
    Ok(())
}

fn error_text(e: &zbus::Error) -> String {
    bus::reason(e).map_or_else(|| e.to_string(), str::to_string)
}

// ── Joining and leaving ──

pub fn activate(name: &str) {
    let actives = actives();
    let target = with(|s| {
        if s.joining().is_some() || s.connecting(&actives) == name || s.connected(&actives) == name {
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

fn delete_profile(profile: &str) {
    if !profile.is_empty() {
        nm().tell(profile, PROFILE, "Delete", ());
    }
}

fn joining(ap: &Point, password: bool) {
    with(|s| s.op = Some(Op::Joining { device: ap.device.clone(), name: ap.name.clone(), password, added: String::new() }));
}

/// Brings a saved profile up, with a new password if there is one.
fn connect(ap: Point, profile: Profile, password: Option<String>) {
    joining(&ap, profile.takes_password());
    let _ = slint::spawn_local(async move {
        let done = async {
            if let Some(password) = password {
                let mut settings = settings(&profile.path).await?;
                settings.entry(WIFI_SECURITY.into()).or_default().insert("psk".into(), Value::from(password).try_into()?);
                nm().call::<()>(&profile.path, PROFILE, "Update", &(settings,)).await?;
            }
            nm().call::<OwnedObjectPath>(ROOT, NM, "ActivateConnection", &(path(&profile.path), path(&ap.device), path("/"))).await
        };
        if let Err(e) = done.await {
            give_up(error_text(&e), false);
        }
    });
}

/// Joins a network for the first time, which saves a profile for it.
fn add(ap: Point, password: &str) {
    joining(&ap, !password.is_empty());
    let Point { device, name, join, .. } = ap;
    let mut settings: HashMap<&str, HashMap<&str, Value>> = HashMap::from([
        ("connection", HashMap::from([("id", Value::from(name.clone())), ("type", Value::from(WIFI))])),
        (WIFI, HashMap::from([("ssid", Value::from(name.as_bytes().to_vec()))])),
    ]);
    if join != Join::Open {
        let mut security = HashMap::from([("key-mgmt", Value::from(join.key_mgmt()))]);
        if !password.is_empty() {
            security.insert("psk", Value::from(password.to_string()));
        }
        settings.insert(WIFI_SECURITY, security);
    }
    let _ = slint::spawn_local(async move {
        let call = (settings, path(&device), path("/"));
        match nm().call::<(OwnedObjectPath, OwnedObjectPath)>(ROOT, NM, "AddAndActivateConnection", &call).await {
            Ok((profile, _)) => {
                let actives = actives();
                let kept = with(|s| match &mut s.op {
                    Some(Op::Joining { name: n, added, .. }) if *n == name => {
                        *added = profile.to_string();
                        true
                    }
                    // It may have connected before this answer came.
                    _ => s.connected(&actives) == name,
                });
                if !kept {
                    delete_profile(&profile);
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

fn give_up(error: String, authentication: bool) {
    let added = with(|s| {
        let (name, password, added) = match s.op.take()? {
            Op::Joining { name, password, added, .. } => (name, password, added),
            other => {
                s.op = Some(other);
                return None;
            }
        };
        s.op = Some(if authentication && password { Op::Password { name, error } } else { Op::Failed { name, error } });
        Some(added)
    });
    if let Some(profile) = added {
        delete_profile(&profile);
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
        delete_profile(&profile.path);
    }
}

pub fn disconnect() {
    if let Some(active) = wifi_active(&actives(), Link::On) {
        nm().tell(ROOT, NM, "DeactivateConnection", (path(&active.path),));
    }
}

pub fn set_wifi(on: bool) {
    nm().put(ROOT, NM, "WirelessEnabled", on);
}

pub async fn vpn_settings(uuid: &str) -> Result<Props, String> {
    let (profile, _) = vpns().into_iter().find(|(p, _)| p.uuid == uuid).ok_or("Unknown VPN profile.")?;
    let mut settings = settings(&profile.path).await.map_err(|e| error_text(&e))?;
    Ok(settings.remove("vpn").unwrap_or_default())
}

pub async fn deactivate(active: &str) -> Result<(), String> {
    nm().call(ROOT, NM, "DeactivateConnection", &(path(active),)).await.map_err(|e| error_text(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_network_must_match_the_access_points_adapter() {
        let mut ap = Point { device: "/wifi".into(), name: "Lab".into(), join: Join::WpaPsk, strength: 90, seen: Instant::now(), live: true };
        let on = |iface: &str| Profile { path: "/current".into(), kind: WIFI.into(), ssid: "Lab".into(), iface: iface.into(), ..Default::default() };
        let mut adapter = Device { iface: "wlan0".into(), available: Some(vec![path("/current")]) };
        assert!(on("wlan0").fits(&ap, &adapter) && on("").fits(&ap, &adapter) && !on("wlan9").fits(&ap, &adapter));

        // In range, but NetworkManager can't bring the profile up there: it is joined as new.
        adapter.available = Some(Vec::new());
        assert!(!on("wlan0").fits(&ap, &adapter));

        // Out of NetworkManager's list, or without one to go by, the name and adapter decide.
        ap.live = false;
        assert!(on("wlan0").fits(&ap, &adapter) && !on("wlan9").fits(&ap, &adapter));
        (ap.live, adapter.available) = (true, None);
        assert!(on("").fits(&ap, &adapter) && !on("wlan9").fits(&ap, &adapter));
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
