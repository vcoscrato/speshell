//! NetworkManager on the Wi-Fi at home, with a VPN to work, and the kernel's switch for all radios.
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io::Write,
    os::unix::net::UnixStream,
    process::Run,
};

use async_io::Async;
use futures_lite::AsyncReadExt;
use zbus::zvariant::OwnedObjectPath;

use super::{
    bluetooth,
    bus::{self, Call, Does, Props, Service, path, props},
    soon,
};

const NM: Service = Service { name: "org.freedesktop.NetworkManager", manager: "/org/freedesktop" };
const ROOT: &str = "/org/freedesktop/NetworkManager";
const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const PROFILE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const DEVICE_PATH: &str = "/org/freedesktop/NetworkManager/Devices/1";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const WIFI: &str = "802-11-wireless";
const SECURITY: &str = "802-11-wireless-security";

/// Name, strength and whether it asks for a password.
const NETWORKS: [(&str, u8, bool); 5] =
    [("Homestead", 88, true), ("Homestead Guest", 64, false), ("Corner Café", 58, true), ("The LAN Before Time", 55, true), ("Printer 4F2A", 31, true)];
/// Those joined before, the first of them now, and the VPN.
const SAVED: [&str; 2] = ["Homestead", "Corner Café"];
const VPN: &str = "Work";

/// How long joining a network takes.
const JOINING: u64 = 1100;

struct Profile {
    path: String,
    id: String,
    uuid: String,
    kind: &'static str,
    secured: bool,
}

thread_local! {
    static PROFILES: RefCell<Vec<Profile>> = const { RefCell::new(Vec::new()) };
    static MADE: Cell<u32> = const { Cell::new(0) };
    static BLOCKED: Cell<bool> = const { Cell::new(false) };
    /// Who reads the radios' switch.
    static READERS: RefCell<Vec<UnixStream>> = const { RefCell::new(Vec::new()) };
}

fn number() -> u32 {
    MADE.replace(MADE.get() + 1) + 1
}

fn point(name: &str) -> String {
    NETWORKS.iter().position(|n| n.0 == name).map_or("/".into(), |i| format!("{ROOT}/AccessPoint/{}", i + 1))
}

/// Tells of the profiles there are now, and which of them suit the networks in range.
fn list_profiles() {
    let (all, near) = PROFILES.with_borrow(|p| {
        let near = p.iter().filter(|p| p.kind == WIFI && NETWORKS.iter().any(|n| n.0 == p.id));
        (bus::paths(p.iter().map(|p| &p.path)), bus::paths(near.map(|p| &p.path)))
    });
    NM.set(SETTINGS_PATH, SETTINGS, "Connections", all);
    NM.set(DEVICE_PATH, DEVICE, "AvailableConnections", near);
}

fn save(id: &str, kind: &'static str, secured: bool) -> String {
    let n = number();
    let path = format!("{SETTINGS_PATH}/{n}");
    let uuid = format!("00000000-0000-4000-8000-{n:012}");
    PROFILES.with_borrow_mut(|p| p.push(Profile { path: path.clone(), id: id.into(), uuid, kind, secured }));
    list_profiles();
    path
}

fn settings(profile: &str) -> HashMap<&'static str, Props> {
    PROFILES.with_borrow(|all| {
        let Some(p) = all.iter().find(|p| p.path == profile) else { return HashMap::new() };
        let about = props([("id", p.id.clone().into()), ("uuid", p.uuid.clone().into()), ("type", p.kind.into())]);
        let mut settings = HashMap::from([("connection", about)]);
        if p.kind == WIFI {
            settings.insert(WIFI, props([("ssid", p.id.as_bytes().to_vec().into())]));
        }
        if p.secured {
            settings.insert(SECURITY, props([("key-mgmt", "wpa-psk".into())]));
        }
        settings
    })
}

fn list_actives() {
    NM.set(ROOT, NM.name, "ActiveConnections", bus::paths(&NM.each(ACTIVE)));
}

/// Takes down the connections `which` picks by their kind and profile.
fn leave(which: impl Fn(&str, &str) -> bool) {
    for active in NM.each(ACTIVE) {
        let text = |name| NM.props(&active, ACTIVE).and_then(|p| crate::core::bus::text(&p, name)).unwrap_or_default();
        if which(&text("Type"), &text("Connection")) {
            NM.remove(&active, ACTIVE);
        }
    }
    list_actives();
}

/// Brings a profile up, in place of another network's.
fn join(profile: &str, after: u64) -> String {
    let active = format!("{ROOT}/ActiveConnection/{}", number());
    let found = PROFILES.with_borrow(|all| all.iter().find(|p| p.path == profile).map(|p| (p.id.clone(), p.uuid.clone(), p.kind)));
    let Some((id, uuid, kind)) = found else { return "/".into() };
    if kind == WIFI {
        leave(|kind, _| kind == WIFI);
    }
    let about = props([
        ("Type", kind.into()),
        ("Id", id.clone().into()),
        ("Uuid", uuid.into()),
        ("State", if after == 0 { 2u32 } else { 1 }.into()),
        ("SpecificObject", path(&if kind == WIFI { point(&id) } else { "/".into() }).into()),
        ("Connection", path(profile).into()),
        ("Devices", if kind == WIFI { vec![path(DEVICE_PATH)] } else { Vec::new() }.into()),
    ]);
    NM.add(&active, ACTIVE, about);
    list_actives();
    let joined = active.clone();
    if after > 0 {
        soon(after, move || NM.set(&joined, ACTIVE, "State", 2u32));
    }
    active
}

fn called(call: Call) {
    let at = call.path();
    match call.method().as_str() {
        "GetSettings" => call.reply(&settings(&at)),
        "Update" => call.reply(&()),
        "Delete" => {
            PROFILES.with_borrow_mut(|p| p.retain(|p| p.path != at));
            leave(|_, profile| profile == at);
            list_profiles();
            call.reply(&());
        }
        "ActivateConnection" => {
            let Some((profile, ..)) = call.args::<(OwnedObjectPath, OwnedObjectPath, OwnedObjectPath)>() else { return call.unknown() };
            call.reply(&path(&join(&profile, JOINING)));
        }
        "AddAndActivateConnection" => {
            let Some((new, ..)) = call.args::<(HashMap<String, Props>, OwnedObjectPath, OwnedObjectPath)>() else { return call.unknown() };
            let id = new.get("connection").and_then(|c| bus::get::<String>(c, "id")).unwrap_or_default();
            let profile = save(&id, WIFI, new.contains_key(SECURITY));
            call.reply(&(path(&profile), path(&join(&profile, JOINING))));
        }
        "DeactivateConnection" => {
            let active: OwnedObjectPath = call.args().unwrap_or_default();
            soon(250, move || {
                NM.remove(&active, ACTIVE);
                list_actives();
            });
            call.reply(&());
        }
        "RequestScan" => {
            soon(1400, || NM.set(DEVICE_PATH, WIRELESS, "LastScan", i64::from(number())));
            call.reply(&());
        }
        _ => call.unknown(),
    }
}

fn wifi() -> bool {
    NM.get(ROOT, NM.name, "WirelessEnabled").unwrap_or(false)
}

/// Turned on again, it goes back to the network it knows best.
fn wifi_set() {
    if !wifi() {
        return leave(|_, _| true);
    }
    soon(700, || {
        let known = PROFILES.with_borrow(|p| p.iter().find(|p| p.kind == WIFI).map(|p| p.path.clone()));
        if let Some(known) = known.filter(|_| wifi()) {
            join(&known, JOINING);
        }
    });
}

/// `nmcli connection up uuid ID`, which asks for nothing here.
pub fn nmcli(run: Run) {
    let profile = PROFILES.with_borrow(|p| p.iter().find(|p| run.args.contains(&p.uuid)).map(|p| p.path.clone()));
    if let Some(profile) = profile {
        join(&profile, JOINING);
        soon(JOINING + 50, move || drop(run));
    }
}

/// The kernel's word on a radio: its number, its kind, what happened, and whether it is blocked.
fn event(radio: u8, happened: u8) -> [u8; 8] {
    [radio, 0, 0, 0, radio + 1, happened, BLOCKED.get().into(), 0]
}

fn rfkill(shell: UnixStream) {
    const ADD: u8 = 0;
    const CHANGE: u8 = 2;
    const CHANGE_ALL: u8 = 3;
    if let Ok(mut reader) = shell.try_clone() {
        [0, 1].iter().for_each(|radio| _ = reader.write_all(&event(*radio, ADD)));
        READERS.with_borrow_mut(|r| r.push(reader));
    }
    let _ = slint::spawn_local(async move {
        let Ok(mut shell) = Async::new(shell) else { return };
        let mut asked = [0; 8];
        while shell.read_exact(&mut asked).await.is_ok() {
            let on = asked[6] == 0;
            if asked[5] != CHANGE_ALL || BLOCKED.replace(!on) != on {
                continue;
            }
            READERS.with_borrow_mut(|r| r.retain_mut(|r| [0, 1].iter().all(|radio| r.write_all(&event(*radio, CHANGE)).is_ok())));
            bluetooth::power(on);
            NM.set(ROOT, NM.name, "WirelessEnabled", on);
            wifi_set();
        }
    });
}

pub fn start() {
    std::net::serve("/dev/rfkill", rfkill);
    NM.start(Does {
        called,
        set: |_, name| {
            if name == "WirelessEnabled" {
                wifi_set()
            }
        },
    });
    let none = Vec::<OwnedObjectPath>::new;
    let device = path(DEVICE_PATH);
    NM.add(
        ROOT,
        NM.name,
        props([
            ("WirelessEnabled", true.into()),
            ("WirelessHardwareEnabled", true.into()),
            ("Devices", vec![device].into()),
            ("ActiveConnections", none().into()),
        ]),
    );
    NM.add(SETTINGS_PATH, SETTINGS, props([("Connections", none().into())]));
    NM.add(DEVICE_PATH, DEVICE, props([("DeviceType", 2u32.into()), ("Interface", "wlan0".into()), ("AvailableConnections", none().into())]));
    for (name, strength, secured) in NETWORKS {
        let keys = if secured { 0x100u32 } else { 0 };
        let about = [
            ("Ssid", name.as_bytes().to_vec().into()),
            ("Strength", strength.into()),
            ("Flags", 0u32.into()),
            ("WpaFlags", 0u32.into()),
            ("RsnFlags", keys.into()),
        ];
        NM.add(&point(name), AP, props(about));
    }
    NM.add(DEVICE_PATH, WIRELESS, props([("AccessPoints", bus::paths(&NM.each(AP)).into()), ("LastScan", 0i64.into())]));
    let home = SAVED.map(|name| save(name, WIFI, true));
    save(VPN, "wireguard", false);
    join(&home[0], 0);
}
