//! UPower, the power profiles and logind: a laptop that is plugged in, and that its shell can't turn off.
use std::fs;

use zbus::zvariant::Value;

use super::{
    bus::{self, Call, Does, Service, props},
    still_here,
};
use crate::platform::host;

const UPOWER: Service = Service { name: "org.freedesktop.UPower", manager: "" };
const UPOWER_ROOT: &str = "/org/freedesktop/UPower";
const DEVICE: &str = "org.freedesktop.UPower.Device";
/// What the computer goes by, and the devices it has.
const DISPLAY: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
const BATTERY: &str = "/org/freedesktop/UPower/devices/battery_BAT0";
const HEADPHONES: &str = "/org/freedesktop/UPower/devices/headphones";

const PROFILES: Service = Service { name: "org.freedesktop.UPower.PowerProfiles", manager: "" };
const LOGIND: Service = Service { name: "org.freedesktop.login1", manager: "" };
const LOGIND_ROOT: &str = "/org/freedesktop/login1";
const SESSION: &str = "/org/freedesktop/login1/session/_1";

/// A battery on its way up.
fn battery() -> bus::Props {
    props([
        ("Type", 2u32.into()),
        ("PowerSupply", true.into()),
        ("IsPresent", true.into()),
        ("State", 1u32.into()),
        ("Percentage", 76.0.into()),
        ("TimeToFull", 2520i64.into()),
        ("EnergyRate", 23.6.into()),
        ("Capacity", 93.0.into()),
        ("Model", "Battery".into()),
    ])
}

/// The headphones' charge, while they are connected.
pub fn headphones(charge: Option<u8>) {
    let signal = |name| UPOWER.signal(UPOWER_ROOT, UPOWER.name, name, &bus::path(HEADPHONES));
    match charge {
        Some(charge) => {
            UPOWER.add(HEADPHONES, DEVICE, props([("Type", 19u32.into()), ("Percentage", f64::from(charge).into()), ("Model", "Headphones".into())]));
            signal("DeviceAdded");
        }
        None => {
            UPOWER.remove(HEADPHONES, DEVICE);
            signal("DeviceRemoved");
        }
    }
}

fn upower(call: Call) {
    match call.method().as_str() {
        "EnumerateDevices" => call.reply(&bus::paths(UPOWER.each(DEVICE).iter().filter(|path| *path != DISPLAY))),
        _ => call.unknown(),
    }
}

fn logind(call: Call) {
    match call.method().as_str() {
        "GetSessionByPID" => call.reply(&bus::path(SESSION)),
        "CanHibernate" => call.reply(&"yes"),
        "Inhibit" => call.reply(&Value::from(true)),
        // The visitor comes back to the lock screen.
        "SetLockedHint" | "Suspend" | "Hibernate" => call.reply(&()),
        "PowerOff" | "Reboot" | "Terminate" => {
            still_here();
            call.reply(&());
        }
        "SetBrightness" => {
            let Some((subsystem, name, raw)) = call.args::<(String, String, u32)>() else { return call.unknown() };
            let _ = fs::write(format!("/sys/class/{subsystem}/{name}/brightness"), raw.to_string());
            if subsystem == "backlight" {
                host().brightness(raw as i32);
            }
            call.reply(&());
        }
        _ => call.unknown(),
    }
}

pub fn start() {
    for (light, max, now) in [("backlight/intel_backlight", 100, 85), ("leds/tpacpi::kbd_backlight", 3, 1)] {
        let _ = fs::write(format!("/sys/class/{light}/max_brightness"), max.to_string());
        let _ = fs::write(format!("/sys/class/{light}/brightness"), now.to_string());
    }

    UPOWER.start(Does { called: upower, set: |_, _| {} });
    UPOWER.add(UPOWER_ROOT, UPOWER.name, props([("OnBattery", false.into())]));
    UPOWER.add(DISPLAY, DEVICE, battery());
    UPOWER.add(BATTERY, DEVICE, battery());

    PROFILES.start(Does { called: |call| call.unknown(), set: |_, _| {} });
    let profiles: Vec<Value> = ["power-saver", "balanced", "performance"].map(|name| props([("Profile", name.into())]).into()).into();
    PROFILES.add("/org/freedesktop/UPower/PowerProfiles", PROFILES.name, props([("Profiles", profiles.into()), ("ActiveProfile", "performance".into())]));

    LOGIND.start(Does { called: logind, set: |_, _| {} });
    LOGIND.add(LOGIND_ROOT, "org.freedesktop.login1.Manager", props([("LidClosed", false.into()), ("InhibitDelayMaxUSec", 5_000_000u64.into())]));
    LOGIND.add(SESSION, "org.freedesktop.login1.Session", props([("Id", "1".into())]));
}
