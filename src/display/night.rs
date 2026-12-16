//! The night light, by [NightLight]: every output warmed to its temperature while it is
//! enabled, through the compositor's gamma control, so nothing runs beside the shell. The
//! Displays panel's header and `msg nightlight` switch it, writing [NightLight] enabled as
//! Speshell does. An output another client holds keeps its colours, and the header says so.

use std::cell::{Cell, RefCell};

use crate::core::{settings, windows};
use crate::notifications::osd;
use crate::platform;

thread_local! {
    /// The temperature the outputs were last asked for.
    static APPLIED: Cell<Option<u32>> = const { Cell::new(None) };
    /// The outputs that refused it, and why config.ini couldn't take a switch.
    static FAILED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static ERROR: RefCell<String> = const { RefCell::new(String::new()) };
}

fn enabled() -> bool {
    settings::get().night_light.enabled
}

/// Asks the outputs for [NightLight] as it is now; asking again tries outputs that refused.
fn apply() {
    let night = settings::get().night_light.clone();
    let want = (night.enabled && platform::gamma_supported()).then_some(night.temperature as u32);
    if APPLIED.replace(want) != want {
        FAILED.with(|f| f.borrow_mut().clear());
        platform::set_night_light(want);
    }
    publish();
}

fn set_enabled(on: bool) -> Result<(), String> {
    let result = settings::set_property("NightLight", "enabled", if on { "true" } else { "false" });
    ERROR.set(result.clone().err().unwrap_or_default());
    publish();
    result
}

fn error() -> String {
    let outputs: Vec<String> = platform::outputs().into_iter().map(|o| o.0).collect();
    let failed: Vec<String> = FAILED.with(|f| f.borrow().iter().filter(|n| outputs.contains(n)).cloned().collect());
    match failed.len() {
        0 => ERROR.with(|e| e.borrow().clone()),
        1 => format!("{} kept its colours: another app holds them, or it has none to set", failed[0]),
        _ => format!("{} kept their colours: another app holds them, or they have none to set", failed.join(", ")),
    }
}

fn publish() {
    let (available, on, error) = (platform::gamma_supported(), enabled() && platform::gamma_supported(), error());
    windows::publish("display.night", move |w| {
        crate::slint_set!(w.global::<crate::Display>(),
            set_night_available => available, set_night_on => on, set_night_error => error.as_str().into(),
        );
    });
}

/// The panel's header button.
pub fn toggle() {
    let _ = set_enabled(!enabled());
}

/// `msg nightlight`, for a key: a switch shows the OSD.
pub fn command(args: &str) -> String {
    if !platform::gamma_supported() {
        return "error: no nightlight switch here".into();
    }
    let state = |on: bool| if on { "on" } else { "off" }.to_string();
    match args {
        "" | "get" => state(enabled()),
        "on" | "off" | "toggle" => {
            let on = if args == "toggle" { !enabled() } else { args == "on" };
            match set_enabled(on) {
                Ok(()) => {
                    osd::show("night-light", if on { "Night light on" } else { "Night light off" }, "");
                    state(on)
                }
                Err(e) => format!("error: could not change nightlight: {e}"),
            }
        }
        other => format!("error: nightlight takes on, off, or toggle, not {other}"),
    }
}

pub fn describe() -> String {
    format!("supported={}, enabled={}, applied={:?}, error={:?}", platform::gamma_supported(), enabled(), APPLIED.get(), error())
}

pub fn start() {
    platform::on_gamma_failed(|name| {
        FAILED.with(|f| {
            let mut f = f.borrow_mut();
            if !f.iter().any(|n| n == name) {
                f.push(name.to_string());
            }
        });
        eprintln!("speshell: night light: {name} refused its gamma");
        publish();
    });
    // A refused output that goes takes its error with it; the list may also come after the refusal.
    platform::on_outputs_changed(publish);
    settings::on_change(|_| apply());
    apply();
}
