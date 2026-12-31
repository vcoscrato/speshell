//! Network and Bluetooth: Wi-Fi and wired networking and the VPNs through NetworkManager,
//! Tailscale through tailscaled's LocalAPI, airplane mode through rfkill, and Bluetooth
//! through BlueZ, with their panels, the bar's buttons, and the network, bluetooth and
//! airplane commands.

mod bluetooth;
mod http;
mod nm;
mod radio;
mod tailscale;
mod vpn;

use crate::PanelName;
use crate::bar::panels;
use crate::core::{ipc, windows};
use crate::launcher::Ask;

fn command(args: &str) -> Option<String> {
    let words: Vec<&str> = args.split_whitespace().collect();
    match words.as_slice() {
        [] | ["status"] => {
            let airplane = if !radio::available() {
                "none"
            } else if radio::airplane() {
                "on"
            } else {
                "off"
            };
            return Some(format!("{}; airplane={airplane}; tailscale={}", nm::describe(), tailscale::describe()));
        }
        ["wifi", "on"] => nm::set_wifi(true),
        ["wifi", "off"] => nm::set_wifi(false),
        ["wifi", "toggle"] => nm::set_wifi(!nm::wifi_enabled()),
        ["wifi", "scan"] => nm::scan(),
        ["wifi", "disconnect"] => nm::disconnect(),
        ["vpn"] | ["vpn", "list"] => return Some(vpn::describe()),
        ["vpn", "connect", uuid] => vpn::connect(uuid, false),
        ["vpn", "disconnect", uuid] => vpn::disconnect(uuid),
        ["tailscale"] | ["tailscale", "status"] => return Some(tailscale::describe()),
        ["tailscale", "up"] => tailscale::set_up(true),
        ["tailscale", "down"] => tailscale::set_up(false),
        ["tailscale", "cancel"] => tailscale::cancel(),
        _ => return None,
    }
    Some("ok".into())
}

pub const PANEL: panels::Panel = panels::Panel {
    name: PanelName::Network,
    id: "network",
    title: "Network",
    icon: "wifi",
    description: "Wi-Fi and VPN connections",
    words: "wifi wi-fi vpn ethernet internet",
    available: || true,
    shown,
};

fn shown(shown: bool) {
    nm::shown(shown);
    if shown {
        tailscale::refresh();
    }
}

/// What the launcher finds: airplane mode, the paired devices and the VPNs.
pub fn asks() -> Vec<Ask> {
    radio::asks().into_iter().chain(bluetooth::asks()).chain(vpn::asks()).collect()
}

/// Airplane mode and its command, which work with an invalid config.ini too.
pub fn start_radio() {
    radio::start();
}

pub use bluetooth::{COMMAND as BLUETOOTH, PANEL as BLUETOOTH_PANEL};
pub use radio::COMMAND as AIRPLANE;
pub const COMMAND: ipc::Command = ipc::Command::new(
    "network",
    "[status | wifi on|off|toggle|scan|disconnect | vpn [list | connect UUID | disconnect UUID] | tailscale [status|up|down|cancel]]",
    command,
);

pub fn start() {
    let networks = nm::model();
    let (vpns, vpn_choices) = vpn::models();
    windows::publish("network.actions", move |w| {
        crate::slint_set!(w.global::<crate::Network>(),
            set_networks => slint::ModelRc::from(networks.clone()),
            set_vpns => slint::ModelRc::from(vpns.clone()),
            set_vpn_choices => slint::ModelRc::from(vpn_choices.clone()),
            on_set_wifi_enabled => nm::set_wifi, on_scan_wifi => nm::scan, on_disconnect_wifi => nm::disconnect,
            on_activate_wifi => |n| nm::activate(&n), on_connect_wifi_password => |n, p| nm::connect_with_password(&n, &p),
            on_cancel_wifi_prompt => nm::cancel_prompt, on_forget_wifi => |n| nm::forget(&n),
            on_set_airplane_mode => |on| { radio::set(on, true); },
            on_vpn_connect => |u, f| vpn::connect(&u, f), on_vpn_disconnect => |u| vpn::disconnect(&u),
            on_vpn_cancel => vpn::cancel, on_vpn_submit_login => |u, p| vpn::submit_login(&u, &p), on_vpn_answer => |t| vpn::answer(&t),
            on_tailscale_set_up => tailscale::set_up, on_tailscale_open_login => tailscale::open_login, on_tailscale_cancel => tailscale::cancel,
        );
    });
    nm::start();
    tailscale::refresh();
    bluetooth::start();
    vpn::publish();
}
