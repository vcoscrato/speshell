//! The night light, by [NightLight]: every output warmed to its temperature while it is
//! enabled, through the compositor's gamma control, so nothing runs beside the shell. The
//! Displays panel and `msg nightlight` switch it, writing [NightLight] enabled as Speshell does.
//! An output another client holds keeps its colours, and the panel says so.

use std::cell::{Cell, RefCell};

use crate::core::{ipc, settings, windows};
use crate::launcher::Ask;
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

/// Asks the outputs for a temperature, those that refused another one too.
fn ask(want: Option<u32>) {
    if APPLIED.replace(want) != want {
        FAILED.take();
        platform::set_night_light(want);
    }
}

/// Asks the outputs for [NightLight] as it is now.
fn apply() {
    let night = settings::get().night_light.clone();
    ask((night.enabled && platform::gamma_supported()).then_some(night.temperature as u32));
    publish();
}

fn save(key: &str, value: &str) -> Result<(), String> {
    let result = settings::set_property("NightLight", key, value);
    ERROR.set(result.clone().err().unwrap_or_default());
    publish();
    result
}

fn set_enabled(on: bool) -> Result<(), String> {
    save("enabled", if on { "true" } else { "false" })
}

fn error() -> String {
    FAILED.with_borrow(|failed| match failed.as_slice() {
        [] => ERROR.with(|e| e.borrow().clone()),
        [one] => format!("{one} kept its colours: another app holds them, or it has none to set"),
        _ => format!("{} kept their colours: another app holds them, or they have none to set", failed.join(", ")),
    })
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
    ask(Some(kelvin));
}

pub fn keep_warmth(kelvin: u32) {
    let _ = save("temperature", &kelvin.to_string());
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

/// What the launcher finds.
pub fn asks() -> Vec<Ask> {
    let ask = || Ask::switch("night-light", "Night light", enabled(), set_enabled).words("warm blue screen display");
    platform::gamma_supported().then(ask).into_iter().collect()
}

pub fn describe() -> String {
    format!("supported={}, enabled={}, applied={:?}, error={:?}", platform::gamma_supported(), enabled(), APPLIED.get(), error())
}

pub fn start() {
    platform::on_gamma_failed(|name| {
        FAILED.with_borrow_mut(|failed| {
            if !failed.iter().any(|n| n == name) {
                failed.push(name.to_string());
            }
        });
        eprintln!("speshell: night light: {name} refused its gamma");
        publish();
    });
    // One that goes takes its error with it.
    platform::on_outputs_changed(|| {
        let outputs = platform::outputs();
        FAILED.with_borrow_mut(|failed| failed.retain(|name| outputs.contains(name)));
        publish();
    });
    settings::on_change(|_| apply());
    apply();
}
