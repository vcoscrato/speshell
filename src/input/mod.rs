//! Keyboard layouts and the touchpad switch, as the compositor keeps them.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use slint::{ModelRc, VecModel};

use crate::KeyboardLayout;
use crate::bar::panels;
use crate::core::{Coalesce, compositor, ipc, paths, windows};
use crate::notifications::osd;

#[derive(Default, PartialEq, Debug)]
struct Devices {
    touchpads: Vec<String>,
    layouts: Vec<(String, String)>,
    active_index: usize,
}

#[derive(Default)]
struct State {
    xkb_names: HashMap<String, String>,
    devices: Devices,
    touchpad_disabled: bool,
    instance: String,
    refresh_timer: slint::Timer,
    coalesce: Coalesce,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static LAYOUT_MODEL: Rc<VecModel<KeyboardLayout>> = Rc::new(VecModel::default());
}
fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn parse_xkb_names(text: &str) -> HashMap<String, String> {
    let mut names = HashMap::new();
    let mut section = "";
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("! ") {
            section = rest.trim();
        } else if line.starts_with([' ', '\t'])
            && let Some((code, desc)) = line.trim().split_once(char::is_whitespace)
        {
            let desc = desc.trim();
            if section == "layout" && !desc.is_empty() {
                names.insert(code.to_string(), desc.to_string());
            } else if section == "variant"
                && let Some((layout, vname)) = desc.split_once(": ")
            {
                names.insert(format!("{layout}:{code}"), vname.to_string());
            }
        }
    }
    names
}

/// The layouts by their codes and names: the compositor's name for the active one, else
/// XKB's for the layout and variant.
fn named(d: &compositor::Devices, xkb: &HashMap<String, String>) -> Devices {
    let layouts = d
        .layouts
        .iter()
        .enumerate()
        .map(|(i, (layout, variant))| {
            let code = layout.to_uppercase();
            let name = if i == d.active && !d.active_name.is_empty() {
                d.active_name.clone()
            } else if !variant.is_empty()
                && let Some(n) = xkb.get(&format!("{layout}:{variant}"))
            {
                n.clone()
            } else {
                xkb.get(layout).cloned().unwrap_or_else(|| code.clone())
            };
            (code, name)
        })
        .collect();
    Devices { touchpads: d.touchpads.clone(), layouts, active_index: d.active }
}

fn publish() {
    let (rows, active_index) = with(|s| {
        let rows: Vec<KeyboardLayout> = s.devices.layouts.iter().map(|(c, n)| KeyboardLayout { code: c.as_str().into(), name: n.as_str().into() }).collect();
        let idx = if rows.is_empty() { -1 } else { s.devices.active_index as i32 };
        (rows, idx)
    });
    LAYOUT_MODEL.with(|m| crate::components::sync_rows(m, rows));
    windows::publish("input.state", move |w| w.global::<crate::Input>().set_active_index(active_index));
}

fn refresh_devices() {
    if compositor::available() {
        with(|s| s.coalesce.run(read_devices));
    }
}

async fn read_devices() {
    let Some(devices) = compositor::devices().await else { return };
    if with(|s| {
        let named = named(&devices, &s.xkb_names);
        std::mem::replace(&mut s.devices, named) != s.devices
    }) {
        publish();
    }
}

fn switch_layout(index: i32) {
    if index >= 0 && (index as usize) < layouts() {
        compositor::switch_layout(index as usize);
    }
}

fn step_layout(delta: i32) {
    if let Some(i) = with(|s| {
        let n = s.devices.layouts.len() as i32;
        (n > 1).then(|| (s.devices.active_index as i32 + delta).rem_euclid(n) as usize)
    }) {
        compositor::switch_layout(i);
    }
}

fn set_touchpad(on: bool) {
    let (touchpads, instance) = with(|s| {
        s.touchpad_disabled = !on;
        (s.devices.touchpads.clone(), s.instance.clone())
    });
    if !instance.is_empty() {
        let path = paths::own_runtime_dir().join("touchpad-off");
        let _ = path.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(path, if on { "" } else { instance.as_str() });
    }
    let _ = slint::spawn_local(async move {
        for name in touchpads {
            if let Err(e) = compositor::set_touchpad(&name, on).await {
                eprintln!("speshell: touchpad {name}: {e}");
            }
        }
    });
    osd::show(if on { "touchpad" } else { "touchpad-off" }, if on { "Touchpad on" } else { "Touchpad off" }, "");
}

fn handle_touchpad_ipc(args: &str) -> String {
    let (available, enabled) = with(|s| (compositor::available() && !s.devices.touchpads.is_empty(), !s.touchpad_disabled));
    match (available, args) {
        (false, "" | "get" | "on" | "off" | "toggle") => "error: no touchpad switch here".into(),
        (true, "" | "get") => if enabled { "on" } else { "off" }.into(),
        (true, "on" | "off" | "toggle") => {
            let target = if args == "toggle" { !enabled } else { args == "on" };
            set_touchpad(target);
            if target { "on" } else { "off" }.into()
        }
        (_, other) => format!("error: touchpad takes on, off, or toggle, not {other}"),
    }
}

fn handle_keyboard_ipc(args: &str) -> String {
    let mut parts = args.split_whitespace();
    match parts.next().unwrap_or("") {
        "" | "panel" if layouts() > 1 => {
            panels::toggle_on_focused("keyboard");
            "ok".into()
        }
        "" | "panel" => "error: no keyboard panel here".into(),
        "status" if !compositor::available() => "unavailable".into(),
        "status" => with(|s| {
            let list: Vec<String> =
                s.devices.layouts.iter().enumerate().map(|(i, (c, n))| format!("{}{c} ({n})", if i == s.devices.active_index { "*" } else { "" })).collect();
            if list.is_empty() { "none".into() } else { list.join(", ") }
        }),
        "next" => {
            step_layout(1);
            "ok".into()
        }
        "prev" => {
            step_layout(-1);
            "ok".into()
        }
        "set" => parts.next().and_then(|s| s.parse::<i32>().ok()).map_or_else(
            || "error: keyboard set requires INDEX".into(),
            |i| {
                switch_layout(i);
                "ok".into()
            },
        ),
        other => format!("error: unknown keyboard command: {other}"),
    }
}

pub fn layouts() -> usize {
    with(|s| s.devices.layouts.len())
}

pub fn start() {
    let model = LAYOUT_MODEL.with(Rc::clone);
    windows::publish("input.actions", move |w| {
        crate::slint_set!(w.global::<crate::Input>(),
            set_layouts => ModelRc::from(model.clone()), on_switch_layout => switch_layout, on_step_layout => step_layout,
        );
    });
    panels::register("keyboard", |_| {});
    ipc::register("touchpad", "[get|on|off|toggle]", handle_touchpad_ipc);
    ipc::register("keyboard", "[panel|status|next|prev|set INDEX]", handle_keyboard_ipc);

    if !compositor::available() {
        return publish();
    }
    let instance = compositor::session_id();
    let off_path = paths::own_runtime_dir().join("touchpad-off");
    let disabled = !instance.is_empty() && std::fs::read_to_string(off_path).is_ok_and(|t| t.trim() == instance);
    with(|s| (s.instance, s.touchpad_disabled) = (instance, disabled));
    compositor::on_devices_changed(|| with(|s| s.refresh_timer.start(slint::TimerMode::SingleShot, Duration::from_millis(50), refresh_devices)));
    std::thread::spawn(|| {
        let xkb = std::fs::read_to_string("/usr/share/X11/xkb/rules/evdev.lst").map(|t| parse_xkb_names(&t)).unwrap_or_default();
        let _ = slint::invoke_from_event_loop(move || {
            with(|s| s.xkb_names = xkb);
            refresh_devices();
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_layouts_from_evdev_lst() {
        let xkb = parse_xkb_names("! layout\n  us  English (US)\n  br  Portuguese (Brazil)\n! variant\n  nodeadkeys  br: Portuguese (Brazil, no dead keys)\n");
        assert_eq!(xkb.get("us").map(String::as_str), Some("English (US)"));
        assert_eq!(xkb.get("br:nodeadkeys").map(String::as_str), Some("Portuguese (Brazil, no dead keys)"));

        let layouts = [("us", ""), ("br", "nodeadkeys"), ("de", "")].map(|(l, v)| (l.to_string(), v.to_string())).to_vec();
        let d = named(&compositor::Devices { layouts, active: 0, active_name: "English (US, intl.)".into(), touchpads: Vec::new() }, &xkb);
        assert_eq!(
            d.layouts,
            vec![("US".into(), "English (US, intl.)".into()), ("BR".into(), "Portuguese (Brazil, no dead keys)".into()), ("DE".into(), "DE".into())]
        );
    }
}
