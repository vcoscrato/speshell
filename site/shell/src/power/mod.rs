//! A laptop on its battery; its power mode is the real one, and paces the effects.
use std::cell::{Cell, RefCell};

use slint::{ModelRc, VecModel};

use crate::bar::panels;
use crate::core::{
    ipc,
    settings::{self, PowerMode as Mode},
    windows,
};
use crate::notifications;
use crate::{BatteryState, PeripheralBattery, PowerState};

const MODES: [Mode; 3] = [Mode::Saver, Mode::Balanced, Mode::Maximum];

thread_local! {
    static AWAKE_ON: Cell<bool> = const { Cell::new(false) };
    static ERROR: RefCell<String> = const { RefCell::new(String::new()) };
}

pub mod battery {
    pub fn available() -> bool {
        true
    }
}

pub mod idle {
    pub fn screen_off() -> bool {
        false
    }
}

pub mod session {
    pub fn on_resume(_: impl Fn() + 'static) {}
    pub fn release_sleep() {}
    pub fn holds_sleep() -> bool {
        false
    }
    pub fn set_locked_hint(_: bool) {}
    pub fn session_id() -> String {
        "1".into()
    }
}

fn mode() -> Mode {
    settings::get().power.mode
}

fn apply() {
    let rate = match mode() {
        Mode::Maximum => Some(0),
        Mode::Balanced => Some(60),
        Mode::Saver => None,
    };
    if crate::themes::fx::host::frame_rate() != rate {
        crate::themes::fx::host::set_frame_rate(rate);
        windows::publish("power.motion", move |w| w.global::<crate::Theme>().set_motion(rate.is_some()));
        windows::redraw_all();
    }
    publish();
}

fn publish() {
    let state = PowerState {
        mode: MODES.iter().position(|m| *m == mode()).unwrap_or(0) as i32,
        profiles: true,
        saving: false,
        keep_awake: AWAKE_ON.get(),
        can_hibernate: false,
        error: ERROR.with_borrow(|e| e.as_str().into()),
        version: env!("SPESHELL_VERSION").into(),
        ..Default::default()
    };
    windows::publish("power", move |w| w.global::<crate::Power>().set_state(state.clone()));
}

fn pick(mode: Mode) {
    let _ = settings::set_property("Power", "mode", mode.name());
    apply();
}

fn run(action: &str) {
    match action {
        "lock" => crate::lock::lock(),
        _ => {
            panels::close();
            notifications::toast("Still here", "On your computer, that would have done it. This one is a web page.", &[], None);
        }
    }
}

pub const MODE: ipc::Command = ipc::Command::new("mode", "[maximum | balanced | saver]", |args| {
    if !args.is_empty() {
        pick(Mode::parse(args)?);
    }
    Some(mode().name().into())
});

pub const AWAKE: ipc::Command = ipc::Command::new("awake", ipc::SWITCH, |args| {
    ipc::switch(args, AWAKE_ON.get(), |on| {
        AWAKE_ON.set(on);
        publish();
        Ok(())
    })
})
.public("");

pub fn start() {
    windows::publish("power.actions", |w| {
        crate::slint_set!(w.global::<crate::Power>(),
            on_pick_mode => |i| pick(MODES[i.clamp(0, 2) as usize]),
            on_toggle_keep_awake => || { AWAKE_ON.set(!AWAKE_ON.get()); publish(); },
            on_run => |action| run(&action),
            on_open_config => || { panels::close(); crate::core::launch::edit(&crate::core::paths::config_dir().join("config.ini")); },
            on_relaunch => || run("relaunch"),
        );
    });
    let headphones = PeripheralBattery { name: "Headphones".into(), icon: "headphones".into(), percent: 80 };
    let devices = std::rc::Rc::new(VecModel::from(vec![headphones]));
    windows::publish("power.devices", move |w| w.global::<crate::Power>().set_peripherals(ModelRc::from(devices.clone())));
    let state = BatteryState {
        available: true,
        on_battery: true,
        percent: 76,
        icon: "battery-high".into(),
        tone: "normal".into(),
        bar_text: "76%".into(),
        detail: "4 h 20 min left".into(),
        watts: "9.4 W".into(),
        low_level: 20,
        health: 94,
        ..Default::default()
    };
    windows::publish("power.battery", move |w| w.global::<crate::Power>().set_battery(state.clone()));
    panels::register("power", |_| {});
    panels::register("battery", |_| {});
    settings::on_change(|_| apply());
    apply();
}
