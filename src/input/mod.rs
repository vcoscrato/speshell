//! Keyboard layouts and touchpad toggle through Hyprland (gated on Hyprland running).
//! Layouts read from Hyprland's `j/devices` with friendly names from xkb's `evdev.lst`.
//! Touchpad off-state is saved per Hyprland instance in `$XDG_RUNTIME_DIR/speshell/touchpad-off`.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use serde_json::Value;
use slint::{ModelRc, SharedString, VecModel};

use crate::KeyboardLayout;
use crate::bar::panels;
use crate::core::{hyprland, ipc, paths, windows};
use crate::notifications::osd;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Unavailable,
    Loading,
    Ready,
}

#[derive(Default, PartialEq, Debug)]
struct Devices {
    touchpads: Vec<String>,
    layouts: Vec<(String, String)>,
    active_index: usize,
    active_name: String,
}

struct State {
    phase: Phase,
    xkb_names: HashMap<String, String>,
    devices: Devices,
    touchpad_enabled: bool,
    instance: String,
    refresh_timer: slint::Timer,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        phase: Phase::Unavailable, xkb_names: HashMap::new(), devices: Devices::default(),
        touchpad_enabled: true, instance: String::new(), refresh_timer: slint::Timer::default(),
    });
    static LAYOUT_MODEL: Rc<VecModel<KeyboardLayout>> = Rc::new(VecModel::default());
}

/// Parses xkb's `evdev.lst` into `"layout" -> name` and `"layout:variant" -> name`.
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

/// Extracts touchpads and the main keyboard's layouts from `hyprctl devices -j`.
fn parse_devices(parsed: &Value, xkb: &HashMap<String, String>) -> Devices {
    let touchpads: Vec<String> = parsed["mice"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["name"].as_str())
        .filter(|n| n.to_ascii_lowercase().contains("touchpad"))
        .map(String::from)
        .collect();
    let Some(kb) = parsed["keyboards"].as_array().and_then(|ks| ks.iter().find(|k| k["main"] == true).or(ks.first())) else {
        return Devices { touchpads, ..Default::default() };
    };
    let raw = kb["layout"].as_str().unwrap_or("");
    if raw.trim().is_empty() {
        return Devices { touchpads, ..Default::default() };
    }
    let variants: Vec<&str> = kb["variant"].as_str().unwrap_or("").split(',').map(str::trim).collect();
    let active_keymap = kb["active_keymap"].as_str().unwrap_or("").to_string();
    let active_index = kb["active_layout_index"].as_u64().unwrap_or(0) as usize;
    let layouts: Vec<(String, String)> = raw
        .split(',')
        .map(str::trim)
        .enumerate()
        .map(|(i, layout)| {
            let code = layout.to_uppercase();
            let variant = variants.get(i).copied().unwrap_or("");
            let name = if i == active_index && !active_keymap.is_empty() {
                active_keymap.clone()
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
    Devices { touchpads, active_index: active_index.min(layouts.len().saturating_sub(1)), layouts, active_name: active_keymap }
}

fn publish() {
    let (rows, active_index, active_code, active_name, multi) = STATE.with(|s| {
        let s = s.borrow();
        let rows: Vec<KeyboardLayout> = s.devices.layouts.iter().map(|(c, n)| KeyboardLayout { code: c.as_str().into(), name: n.as_str().into() }).collect();
        let idx = if rows.is_empty() { -1 } else { s.devices.active_index as i32 };
        let code: SharedString = s.devices.layouts.get(s.devices.active_index).map_or("", |(c, _)| c.as_str()).into();
        (rows, idx, code, SharedString::from(s.devices.active_name.as_str()), s.devices.layouts.len() > 1)
    });
    LAYOUT_MODEL.with(|m| crate::components::sync_rows(m, rows));
    let hypr_code: SharedString = if multi { active_code.clone() } else { SharedString::new() };
    windows::publish("input.state", move |w| {
        let g = w.global::<crate::Input>();
        g.set_active_index(active_index);
        g.set_active_code(active_code.clone());
        g.set_active_name(active_name.clone());
        w.global::<crate::Hyprland>().set_layout(hypr_code.clone());
    });
}

fn refresh_devices() {
    if !hyprland::running() {
        return;
    }
    let _ = slint::spawn_local(async {
        let raw = hyprland::json("devices").await;
        let changed = STATE.with(|s| {
            let mut s = s.borrow_mut();
            let parsed = parse_devices(&raw, &s.xkb_names);
            let changed = s.phase != Phase::Ready || s.devices != parsed;
            s.phase = Phase::Ready;
            s.devices = parsed;
            changed
        });
        if changed {
            publish();
        }
    });
}

fn switch_layout(index: i32) {
    if index >= 0 && (index as usize) < STATE.with(|s| s.borrow().devices.layouts.len()) {
        hyprland::switch_xkb_layout(index as usize);
    }
}

fn step_layout(delta: i32) {
    let next = STATE.with(|s| {
        let s = s.borrow();
        let n = s.devices.layouts.len() as i32;
        (n > 1).then(|| (s.devices.active_index as i32 + delta).rem_euclid(n) as usize)
    });
    if let Some(i) = next {
        hyprland::switch_xkb_layout(i);
    }
}

fn set_touchpad(on: bool) {
    let (touchpads, instance) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.touchpad_enabled = on;
        (s.devices.touchpads.clone(), s.instance.clone())
    });
    if !instance.is_empty() {
        let path = paths::own_runtime_dir().join("touchpad-off");
        if let Some(p) = path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let _ = std::fs::write(path, if on { "" } else { instance.as_str() });
    }
    let value = if on { "true" } else { "false" };
    let _ = slint::spawn_local(async move {
        for name in touchpads {
            let lua = format!("hl.device({{ name = {}, enabled = {value} }})", hyprland::lua_quote(&name));
            let _ = hyprland::configure(&lua, &format!("device[{name}]:enabled"), value).await;
        }
    });
    osd::show(if on { "touchpad" } else { "touchpad-off" }, if on { "Touchpad on" } else { "Touchpad off" }, "");
}

fn handle_touchpad_ipc(args: &str) -> String {
    let (available, enabled) = STATE.with(|s| {
        let s = s.borrow();
        (s.phase != Phase::Unavailable && !s.devices.touchpads.is_empty(), s.touchpad_enabled)
    });
    match args {
        "" | "get" => if !available {
            "error: no touchpad switch here"
        } else if enabled {
            "on"
        } else {
            "off"
        }
        .into(),
        "on" | "off" | "toggle" if !available => "error: no touchpad switch here".into(),
        "on" | "off" | "toggle" => {
            let target = if args == "toggle" { !enabled } else { args == "on" };
            set_touchpad(target);
            if target { "on" } else { "off" }.into()
        }
        other => format!("error: touchpad takes on, off, or toggle, not {other}"),
    }
}

fn handle_keyboard_ipc(args: &str) -> String {
    let mut parts = args.split_whitespace();
    match parts.next().unwrap_or("") {
        "" | "panel" => {
            if STATE.with(|s| s.borrow().devices.layouts.len() > 1) {
                panels::toggle_on_focused("keyboard");
                "ok".into()
            } else {
                "error: no keyboard panel here".into()
            }
        }
        "status" => STATE.with(|s| {
            let s = s.borrow();
            if s.phase == Phase::Unavailable {
                return "unavailable".into();
            }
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
        "set" => match parts.next().and_then(|s| s.parse::<i32>().ok()) {
            Some(i) => {
                switch_layout(i);
                "ok".into()
            }
            None => "error: keyboard set requires INDEX".into(),
        },
        other => format!("error: unknown keyboard command: {other}"),
    }
}

/// How many layouts the keyboard has; its panel needs more than one.
pub fn layouts() -> usize {
    STATE.with(|s| s.borrow().devices.layouts.len())
}

/// Starts keyboard layouts, touchpad toggle, KeyboardPanel, and IPC verbs (outside `when_valid`
/// so the touchpad hotkey works even with an invalid config.ini).
pub fn start() {
    let model = LAYOUT_MODEL.with(Rc::clone);
    windows::publish("input.actions", move |w| {
        let model = model.clone();
        let g = w.global::<crate::Input>();
        g.set_layouts(ModelRc::from(model));
        g.on_switch_layout(switch_layout);
        g.on_step_layout(step_layout);
    });
    panels::register("keyboard", |_| {});
    ipc::register("touchpad", "[get|on|off|toggle]", handle_touchpad_ipc);
    ipc::register("keyboard", "[panel|status|next|prev|set INDEX]", handle_keyboard_ipc);

    if !hyprland::running() {
        return publish();
    }
    let instance = hyprland::instance_signature();
    let off_path = paths::own_runtime_dir().join("touchpad-off");
    let enabled = instance.is_empty() || std::fs::read_to_string(off_path).map_or(true, |t| t.trim() != instance);
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.phase = Phase::Loading;
        s.instance = instance;
        s.touchpad_enabled = enabled;
    });
    hyprland::on_devices_changed(|| {
        STATE.with(|s| s.borrow().refresh_timer.start(slint::TimerMode::SingleShot, Duration::from_millis(50), refresh_devices));
    });
    std::thread::spawn(|| {
        let xkb = std::fs::read_to_string("/usr/share/X11/xkb/rules/evdev.lst").map(|t| parse_xkb_names(&t)).unwrap_or_default();
        let _ = slint::invoke_from_event_loop(move || {
            STATE.with(|s| s.borrow_mut().xkb_names = xkb);
            refresh_devices();
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_evdev_lst_and_hyprctl_devices() {
        let xkb = parse_xkb_names("! layout\n  us  English (US)\n  br  Portuguese (Brazil)\n! variant\n  nodeadkeys  br: Portuguese (Brazil, no dead keys)\n");
        assert_eq!(xkb.get("us").map(String::as_str), Some("English (US)"));
        assert_eq!(xkb.get("br:nodeadkeys").map(String::as_str), Some("Portuguese (Brazil, no dead keys)"));

        let raw: Value = serde_json::from_str(r#"{
            "mice": [{"name":"logitech-mouse"},{"name":"elan0678-Touchpad"}],
            "keyboards": [
                {"name":"power-button","main":false,"layout":"us","variant":"","active_keymap":"English (US)","active_layout_index":0},
                {"name":"at-kb","main":true,"layout":"us,br,de","variant":",nodeadkeys,","active_keymap":"Portuguese (Brazil, no dead keys)","active_layout_index":1}
            ]
        }"#).unwrap();
        let d = parse_devices(&raw, &xkb);
        assert_eq!(d.touchpads, vec!["elan0678-Touchpad"]);
        assert_eq!(d.active_index, 1);
        assert_eq!(
            d.layouts,
            vec![("US".into(), "English (US)".into()), ("BR".into(), "Portuguese (Brazil, no dead keys)".into()), ("DE".into(), "DE".into())]
        );
        assert!(parse_devices(&Value::Null, &xkb).layouts.is_empty());
    }
}
