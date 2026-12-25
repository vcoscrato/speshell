//! BlueZ, with headphones on, a keyboard in a drawer, and a neighbor's things in the air.
use std::cell::RefCell;

use super::{
    bus::{Call, Does, Service, props},
    power, soon, sound,
};

const BLUEZ: Service = Service { name: "org.bluez", manager: "/" };
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const HCI: &str = "/org/bluez/hci0";

/// Name, address, kind and charge.
type Thing = (&'static str, &'static str, &'static str, Option<u8>);
const HEADPHONES: Thing = ("Headphones", "38_18_4C_00_10_01", "audio-headphones", Some(80));
const KEYBOARD: Thing = ("Keyboard", "DC_2C_26_00_10_02", "input-keyboard", Some(55));
/// What a scan finds, and after how long.
const NEARBY: [(u64, Thing); 2] =
    [(900, ("Speaker", "40_EF_4C_00_10_03", "audio-card", None)), (2300, ("Game controller", "98_B6_E9_00_10_04", "input-gaming", None))];

thread_local! {
    static PAIRING: RefCell<Option<Call>> = const { RefCell::new(None) };
}

fn at((_, address, ..): Thing) -> String {
    format!("{HCI}/dev_{address}")
}

fn appear(thing: Thing, paired: bool) {
    let (name, address, icon, _) = thing;
    if BLUEZ.each(DEVICE).contains(&at(thing)) {
        return;
    }
    let about = props([
        ("Alias", name.into()),
        ("Address", address.replace('_', ":").into()),
        ("Icon", icon.into()),
        ("Paired", paired.into()),
        ("Connected", false.into()),
        ("Adapter", super::bus::path(HCI).into()),
    ]);
    BLUEZ.add(&at(thing), DEVICE, about);
}

fn powered() -> bool {
    BLUEZ.get(HCI, ADAPTER, "Powered").unwrap_or(false)
}

fn connect(path: &str, on: bool) {
    if BLUEZ.get(path, DEVICE, "Connected") == Some(on) {
        return;
    }
    let charge = [HEADPHONES, KEYBOARD].into_iter().find(|t| at(*t) == path).and_then(|t| t.3);
    match charge {
        Some(charge) if on => BLUEZ.add(path, BATTERY, props([("Percentage", charge.into())])),
        Some(_) => BLUEZ.remove(path, BATTERY),
        None => {}
    }
    if path == at(HEADPHONES) {
        power::headphones(charge.filter(|_| on));
        sound::headphones(on);
    }
    BLUEZ.set(path, DEVICE, "Connected", on);
}

fn called(call: Call) {
    let path = call.path();
    match call.method().as_str() {
        "StartDiscovery" => {
            BLUEZ.set(HCI, ADAPTER, "Discovering", true);
            for (after, thing) in NEARBY {
                soon(after, move || {
                    if BLUEZ.get(HCI, ADAPTER, "Discovering") == Some(true) {
                        appear(thing, false);
                    }
                });
            }
            call.reply(&());
        }
        "StopDiscovery" => {
            BLUEZ.set(HCI, ADAPTER, "Discovering", false);
            call.reply(&());
        }
        "Pair" => {
            PAIRING.set(Some(call));
            soon(1300, move || {
                if let Some(call) = PAIRING.with_borrow_mut(|p| p.take_if(|call| call.path() == path)) {
                    BLUEZ.set(&path, DEVICE, "Paired", true);
                    call.reply(&());
                }
            });
        }
        "CancelPairing" => {
            if let Some(pairing) = PAIRING.take() {
                pairing.refuse("org.bluez.Error.AuthenticationCanceled", "Authentication Canceled");
            }
            call.reply(&());
        }
        what @ ("Connect" | "Disconnect") => {
            let on = what == "Connect";
            soon(if on { 900 } else { 350 }, move || {
                if on && !powered() {
                    return call.refuse("org.bluez.Error.NotReady", "Resource Not Ready");
                }
                connect(&path, on);
                call.reply(&());
            });
        }
        _ => call.unknown(),
    }
}

/// Turned on again, it finds the headphones by itself.
pub fn power(on: bool) {
    BLUEZ.set(HCI, ADAPTER, "Powered", on);
    if on {
        soon(1500, || {
            if powered() {
                connect(&at(HEADPHONES), true);
            }
        });
    } else {
        BLUEZ.set(HCI, ADAPTER, "Discovering", false);
        BLUEZ.each(DEVICE).iter().for_each(|path| connect(path, false));
    }
}

pub fn start() {
    BLUEZ.start(Does {
        called,
        set: |_, name| {
            if name == "Powered" {
                power(powered())
            }
        },
    });
    BLUEZ.add(HCI, ADAPTER, props([("Powered", true.into()), ("Discovering", false.into())]));
    appear(HEADPHONES, true);
    appear(KEYBOARD, true);
    connect(&at(HEADPHONES), true);
}
