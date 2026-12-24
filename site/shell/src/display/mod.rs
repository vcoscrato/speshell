//! A backlight, which dims the page's screens, and the night light, which warms them.
use std::cell::Cell;

use slint::{ModelRc, VecModel};

use crate::bar::panels;
use crate::core::{ipc, settings, windows};
use crate::notifications::osd;
use crate::{BacklightState, platform};

/// What the bar's code asks of the monitors. The page's screens can't mirror each other.
pub mod monitors {
    pub fn can_mirror() -> bool {
        false
    }
    pub fn mirrored() -> bool {
        false
    }
    pub fn toggle_mirror() -> String {
        String::new()
    }
}

thread_local! {
    static BRIGHTNESS_AT: Cell<i32> = const { Cell::new(85) };
    static KEYS: Cell<i32> = const { Cell::new(1) };
    static NIGHT: Cell<bool> = const { Cell::new(false) };
}

fn publish() {
    let state = BacklightState { available: true, brightness: BRIGHTNESS_AT.get() as f32, keyboard_max: 3, keyboard_level: KEYS.get() };
    let night = NIGHT.get();
    windows::publish("display", move |w| {
        crate::slint_set!(w.global::<crate::Display>(),
            set_available => true, set_bar_icon => "brightness".into(), set_backlight => state.clone(), set_night_available => true, set_night_on => night,
        );
    });
}

fn set_brightness(value: i32) {
    BRIGHTNESS_AT.set(value.clamp(5, 100));
    let _ = js_sys::Reflect::get(&platform::host(), &"brightness".into())
        .and_then(|f| js_sys::Function::from(f).call1(&platform::host(), &BRIGHTNESS_AT.get().into()));
    publish();
}

fn set_night(on: bool) {
    NIGHT.set(on);
    platform::set_night_light(on.then(|| settings::get().night_light.temperature as u32));
    publish();
}

pub const BRIGHTNESS: ipc::Command = ipc::Command::new("brightness", "[get | up | down | set PERCENT]", |args| {
    let now = BRIGHTNESS_AT.get();
    match args.split_once(' ').unwrap_or((args, "")) {
        ("" | "get", _) => return Some(now.to_string()),
        ("up", _) => set_brightness(now + 5),
        ("down", _) => set_brightness(now - 5),
        ("set", n) => set_brightness(n.trim_end_matches('%').parse().ok()?),
        _ => return None,
    }
    osd::show_level("brightness");
    Some(BRIGHTNESS_AT.get().to_string())
})
.public("");

pub const NIGHTLIGHT: ipc::Command = ipc::Command::new("nightlight", ipc::SWITCH, |args| {
    ipc::switch(args, NIGHT.get(), |on| {
        set_night(on);
        osd::show("night-light", if on { "Night light on" } else { "Night light off" }, "");
        Ok(())
    })
})
.public("");

pub(crate) fn available() -> bool {
    true
}

pub fn start() {
    let steps = std::rc::Rc::new(VecModel::from(["Off", "Low", "Medium", "High"].map(slint::SharedString::from).to_vec()));
    windows::publish("display.actions", move |w| {
        crate::slint_set!(w.global::<crate::Display>(),
            set_keyboard_steps => ModelRc::from(steps.clone()),
            on_set_brightness => |v| set_brightness(v.round() as i32),
            on_step_brightness => |by| set_brightness(BRIGHTNESS_AT.get() + by.signum() * 5),
            on_set_keyboard => |level| { KEYS.set(level); publish(); },
            on_toggle_night => || set_night(!NIGHT.get()),
        );
    });
    let level = || osd::Level {
        header: "Brightness".into(),
        icon: "brightness".into(),
        value: BRIGHTNESS_AT.get() as f32,
        maximum: 100.0,
        text: format!("{}%", BRIGHTNESS_AT.get()),
    };
    osd::register_level("brightness", move || Some(level()), |v| set_brightness(v.round() as i32));
    panels::register("display", |_| {});
    publish();
}
