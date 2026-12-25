//! The night light, by [NightLight]: every output warmed to its temperature while it is
//! enabled, through the compositor's gamma control, so nothing runs beside the shell. The
//! Displays panel and `msg nightlight` switch it, writing [NightLight] enabled as Speshell does.
//! An output another client holds keeps its colours, and the panel says so.

use std::cell::{Cell, RefCell};

use crate::core::{ipc, settings, windows};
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
    let outputs: Vec<String> = platform::outputs();
    let failed: Vec<String> = FAILED.with(|f| f.borrow().iter().filter(|n| outputs.contains(n)).cloned().collect());
    match failed.len() {
        0 => ERROR.with(|e| e.borrow().clone()),
        1 => format!("{} kept its colours: another app holds them, or it has none to set", failed[0]),
        _ => format!("{} kept their colours: another app holds them, or they have none to set", failed.join(", ")),
    }
}

fn publish() {
    let (available, on, error) = (platform::gamma_supported(), enabled() && platform::gamma_supported(), error());
    let kelvin = settings::get().night_light.temperature as f32;
    windows::publish("display.night", move |w| {
        crate::slint_set!(w.global::<crate::Display>(),
            set_night_available => available, set_night_on => on, set_night_error => error.as_str().into(), set_night_kelvin => kelvin,
        );
    });
}

/// Warms the outputs while the slider moves; `keep_warmth` saves it.
pub fn warm(kelvin: u32) {
    if APPLIED.replace(Some(kelvin)) != Some(kelvin) {
        platform::set_night_light(Some(kelvin));
    }
}

pub fn keep_warmth(kelvin: u32) {
    let result = settings::set_property("NightLight", "temperature", &kelvin.to_string());
    ERROR.set(result.err().unwrap_or_default());
    publish();
}

/// The panel's switch.
pub fn toggle() {
    let _ = set_enabled(!enabled());
}

/// `msg nightlight`, for a key: a switch shows the OSD.
pub fn command(args: &str) -> Option<String> {
    if !platform::gamma_supported() {
        return Some("error: no nightlight switch here".into());
    }
    ipc::switch(args, enabled(), |on| {
        set_enabled(on)?;
        osd::show("night-light", if on { "Night light on" } else { "Night light off" }, "");
        Ok(())
    })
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
