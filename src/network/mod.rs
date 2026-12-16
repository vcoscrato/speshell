//! Network and Bluetooth: Wi-Fi and wired networking and the VPNs through NetworkManager,
//! Tailscale through tailscaled's LocalAPI, airplane mode through rfkill, and Bluetooth
//! through BlueZ, with their panels, the bar's buttons, and the network, bluetooth and
//! airplane commands.

mod bluetooth;
mod nm;
mod radio;
mod tailscale;
mod vpn;

use std::cell::Cell;

use crate::bar::panels;
use crate::core::{ipc, windows};

thread_local! {
    static BAR_ICON: Cell<&'static str> = const { Cell::new("") };
}

/// The bar's network icon, published when it changes: airplane mode, then a VPN, the wire,
/// or the Wi-Fi's strength.
fn publish_bar() {
    let icon = if radio::airplane() { "airplane" } else { nm::bar_icon() };
    if BAR_ICON.replace(icon) != icon {
        windows::publish("network.bar", move |w| w.global::<crate::Network>().set_network_bar_icon(icon.into()));
    }
}

fn command(args: &str) -> String {
    let words: Vec<&str> = args.split_whitespace().collect();
    match words.as_slice() {
        [] | ["panel"] => panels::toggle_on_focused("network"),
        ["status"] => {
            let airplane = if !radio::available() {
                "none"
            } else if radio::airplane() {
                "on"
            } else {
                "off"
            };
            return format!("{}; airplane={airplane}; tailscale={}", nm::describe(), tailscale::describe());
        }
        ["wifi", "on"] => nm::set_wifi(true),
        ["wifi", "off"] => nm::set_wifi(false),
        ["wifi", "toggle"] => nm::set_wifi(!nm::wifi_enabled()),
        ["wifi", "scan"] => nm::scan(),
        ["wifi", "disconnect"] => nm::disconnect(),
        ["wifi", ..] => return "error: network wifi takes on, off, toggle, scan, or disconnect".into(),
        ["vpn"] | ["vpn", "list"] => return vpn::describe(),
        ["vpn", "connect", uuid] => vpn::connect(uuid, false),
        ["vpn", "disconnect", uuid] => vpn::disconnect(uuid),
        ["vpn", ..] => return "error: network vpn takes list, connect UUID, or disconnect UUID".into(),
        ["tailscale"] | ["tailscale", "status"] => return tailscale::describe(),
        ["tailscale", "up"] => tailscale::set_up(true),
        ["tailscale", "down"] => tailscale::set_up(false),
        ["tailscale", "cancel"] => tailscale::cancel(),
        ["tailscale", ..] => return "error: network tailscale takes status, up, down, or cancel".into(),
        _ => return format!("error: unknown network command: {args}"),
    }
    "ok".into()
}

/// Whether there is a Bluetooth adapter, as the Bluetooth panel needs.
pub fn bluetooth_available() -> bool {
    bluetooth::available()
}

/// Airplane mode and its command, which work with an invalid config.ini too.
pub fn start_radio() {
    radio::start();
}

pub fn start() {
    let networks = nm::model();
    let (vpns, vpn_choices) = vpn::models();
    let bt_lists = bluetooth::models();
    windows::publish("network.actions", move |w| {
        crate::slint_set!(w.global::<crate::Network>(),
            set_networks => slint::ModelRc::from(networks.clone()),
            set_vpns => slint::ModelRc::from(vpns.clone()),
            set_vpn_prompt_choices => slint::ModelRc::from(vpn_choices.clone()),
            set_bt_connected => slint::ModelRc::from(bt_lists[0].clone()),
            set_bt_paired => slint::ModelRc::from(bt_lists[1].clone()),
            set_bt_nearby => slint::ModelRc::from(bt_lists[2].clone()),
            on_set_wifi_enabled => nm::set_wifi, on_scan_wifi => nm::scan, on_disconnect_wifi => nm::disconnect,
            on_activate_wifi => |n| nm::activate(&n), on_connect_wifi_password => |n, p| nm::connect_with_password(&n, &p),
            on_cancel_wifi_prompt => nm::cancel_prompt, on_forget_wifi => |n| nm::forget(&n),
            on_set_airplane_mode => |on| { radio::set(on, true); },
            on_vpn_connect => |u, f| vpn::connect(&u, f), on_vpn_disconnect => |u| vpn::disconnect(&u),
            on_vpn_cancel => vpn::cancel, on_vpn_submit_login => |u, p| vpn::submit_login(&u, &p), on_vpn_answer => |t| vpn::answer(&t),
            on_tailscale_set_up => tailscale::set_up, on_tailscale_open_login => tailscale::open_login, on_tailscale_cancel => tailscale::cancel,
            on_bt_set_enabled => bluetooth::set_enabled, on_bt_toggle_discovery => bluetooth::toggle_discovery,
            on_bt_connect => |p, on| bluetooth::connect(&p, on), on_bt_cancel_pairing => bluetooth::cancel_pairing,
        );
    });
    panels::register("network", |shown| {
        nm::shown(shown);
        if shown {
            tailscale::refresh();
        }
    });
    ipc::register(
        "network",
        "[panel|status|wifi on|off|toggle|scan|disconnect|vpn list|connect UUID|disconnect UUID|tailscale status|up|down|cancel]",
        command,
    );
    nm::start();
    tailscale::start();
    bluetooth::start();
    vpn::publish();
}
