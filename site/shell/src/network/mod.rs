//! Wi-Fi networks, a VPN and Bluetooth devices, made up.
use std::{cell::RefCell, rc::Rc, time::Duration};

use slint::{ModelRc, SharedString, VecModel};

use crate::bar::panels;
use crate::core::{ipc, windows};
use crate::{BluetoothState, BtDevice, NetworkState, VpnItem, WifiNetwork};

/// Name, detail, icon, whether it is saved and whether it asks for a password.
const WIFI: [(&str, &str, &str, bool, bool); 5] = [
    ("Homestead", "5 GHz", "wifi", true, true),
    ("Homestead Guest", "2.4 GHz", "wifi-medium", false, false),
    ("Corner Café", "5 GHz", "wifi-medium", true, true),
    ("The LAN Before Time", "5 GHz", "wifi-medium", false, true),
    ("Printer 4F2A", "2.4 GHz", "wifi-low", false, true),
];

struct Net {
    wifi: bool,
    airplane: bool,
    on: Option<usize>,
    connecting: Option<usize>,
    asking: Option<usize>,
    vpn: bool,
    vpn_busy: bool,
    bluetooth: bool,
    scanning: bool,
    /// Name, icon, battery, and whether it is connected and paired.
    devices: Vec<(&'static str, &'static str, i32, bool, bool)>,
    busy: Option<usize>,
}

#[derive(Default)]
struct Lists {
    networks: Rc<VecModel<WifiNetwork>>,
    vpns: Rc<VecModel<VpnItem>>,
    devices: [Rc<VecModel<BtDevice>>; 3],
}

thread_local! {
    static NET: RefCell<Net> = RefCell::new(Net {
        wifi: true,
        airplane: false,
        on: Some(0),
        connecting: None,
        asking: None,
        vpn: false,
        vpn_busy: false,
        bluetooth: true,
        scanning: false,
        devices: vec![
            ("Headphones", "device-headphones", 80, true, true),
            ("Keyboard", "device-keyboard", 55, false, true),
            ("Speaker", "device-speaker", -1, false, false),
            ("Game controller", "device-gamepad", -1, false, false),
        ],
        busy: None,
    });
    static LISTS: Lists = Lists::default();
}

fn with<T>(f: impl FnOnce(&mut Net) -> T) -> T {
    NET.with_borrow_mut(f)
}

/// Changes something, and shows it.
fn change(f: impl FnOnce(&mut Net)) {
    with(f);
    publish();
}

fn soon(ms: u64, f: impl FnOnce(&mut Net) + 'static) {
    slint::Timer::single_shot(Duration::from_millis(ms), move || change(f));
}

fn publish() {
    let (state, bluetooth) = with(|n| {
        let name = |i: Option<usize>| i.map_or("", |i| WIFI[i].0);
        let shown = n.on.filter(|_| n.wifi);
        LISTS.with(|l| {
            let others = WIFI.iter().enumerate().filter(|(i, _)| n.wifi && Some(*i) != shown);
            let rows = others.map(|(i, (name, detail, icon, saved, secured))| WifiNetwork {
                name: (*name).into(),
                detail: (*detail).into(),
                icon: (*icon).into(),
                saved: *saved,
                secured: *secured,
                busy: n.connecting == Some(i),
            });
            crate::components::sync_rows(&l.networks, rows.collect());
            let vpn = VpnItem {
                uuid: "work".into(),
                name: "Work".into(),
                subtitle: if n.vpn { "Connected" } else { "WireGuard" }.into(),
                connected: n.vpn,
                busy: n.vpn_busy,
                ..Default::default()
            };
            crate::components::sync_rows(&l.vpns, vec![vpn]);
            let rows = |wanted: fn(bool, bool) -> bool| {
                let some = n.devices.iter().enumerate().filter(|(_, d)| n.bluetooth && wanted(d.3, d.4));
                some.map(|(i, (name, icon, battery, connected, paired))| BtDevice {
                    path: i.to_string().into(),
                    name: (*name).into(),
                    detail: if *connected {
                        "Connected"
                    } else if *paired {
                        "Paired"
                    } else {
                        "Nearby"
                    }
                    .into(),
                    icon: (*icon).into(),
                    connected: *connected,
                    paired: *paired,
                    busy: n.busy == Some(i),
                    battery: if *connected { *battery } else { -1 },
                    ..Default::default()
                })
                .collect::<Vec<_>>()
            };
            crate::components::sync_rows(&l.devices[0], rows(|on, _| on));
            crate::components::sync_rows(&l.devices[1], rows(|on, paired| paired && !on));
            crate::components::sync_rows(&l.devices[2], if n.scanning { rows(|_, paired| !paired) } else { Vec::new() });
        });
        let state = NetworkState {
            icon: if n.airplane {
                "airplane"
            } else if shown.is_some() {
                "wifi"
            } else {
                "wifi-off"
            }
            .into(),
            radios: true,
            airplane: n.airplane,
            wifi_device: true,
            wifi_enabled: n.wifi,
            scanned: true,
            connected: name(shown).into(),
            connected_detail: shown.map_or("", |i| WIFI[i].1).into(),
            connected_icon: shown.map_or("", |i| WIFI[i].2).into(),
            connecting: name(n.connecting).into(),
            password_for: name(n.asking).into(),
            ..Default::default()
        };
        (state, BluetoothState { available: true, enabled: n.bluetooth, scanning: n.scanning, any_busy: n.busy.is_some() })
    });
    windows::publish("network", move |w| {
        w.global::<crate::Network>().set_state(state.clone());
        w.global::<crate::Bluetooth>().set_state(bluetooth.clone());
    });
}

fn join(at: usize) {
    change(|n| (n.connecting, n.asking) = (Some(at), None));
    soon(900, move |n| (n.on, n.connecting) = (Some(at), None));
}

fn wifi(name: &str) -> Option<usize> {
    WIFI.iter().position(|w| w.0 == name)
}

fn activate(name: &str) {
    let Some(at) = wifi(name) else { return };
    if WIFI[at].3 || !WIFI[at].4 { join(at) } else { change(|n| n.asking = Some(at)) }
}

fn connect(path: &SharedString, on: bool) {
    let Some(at) = path.parse::<usize>().ok() else { return };
    change(|n| n.busy = Some(at));
    soon(800, move |n| {
        n.busy = None;
        (n.devices[at].3, n.devices[at].4) = (on, true);
    });
}

fn set_airplane(on: bool) {
    change(|n| (n.airplane, n.wifi, n.bluetooth) = (on, !on, !on));
}

pub fn bluetooth_available() -> bool {
    true
}

pub const AIRPLANE: ipc::Command = ipc::Command::new("airplane", ipc::SWITCH, |args| {
    ipc::switch(args, with(|n| n.airplane), |on| {
        set_airplane(on);
        crate::notifications::osd::show("airplane", if on { "Airplane mode on" } else { "Airplane mode off" }, "");
        Ok(())
    })
})
.public("");

pub fn start() {
    windows::publish("network.actions", |w| {
        let lists = LISTS.with(|l| (l.networks.clone(), l.vpns.clone(), l.devices.clone()));
        crate::slint_set!(w.global::<crate::Network>(),
            set_networks => ModelRc::from(lists.0.clone()), set_vpns => ModelRc::from(lists.1.clone()),
            on_set_wifi_enabled => |on| change(|n| n.wifi = on),
            on_disconnect_wifi => || change(|n| n.on = None),
            on_activate_wifi => |name| activate(&name),
            on_connect_wifi_password => |name, _| { wifi(&name).map(join); },
            on_cancel_wifi_prompt => || change(|n| n.asking = None),
            on_set_airplane_mode => set_airplane,
            on_vpn_connect => |_, _| { change(|n| n.vpn_busy = true); soon(900, |n| (n.vpn, n.vpn_busy) = (true, false)); },
            on_vpn_disconnect => |_| change(|n| n.vpn = false),
        );
        let [connected, paired, nearby] = lists.2;
        crate::slint_set!(w.global::<crate::Bluetooth>(),
            set_connected => ModelRc::from(connected), set_paired => ModelRc::from(paired), set_nearby => ModelRc::from(nearby),
            on_set_enabled => |on| change(|n| n.bluetooth = on),
            on_toggle_scan => || change(|n| n.scanning = !n.scanning),
            on_connect => |path, on| connect(&path, on),
        );
    });
    panels::register("network", |_| {});
    panels::register("bluetooth", |shown| {
        if !shown {
            change(|n| n.scanning = false)
        }
    });
    publish();
}
