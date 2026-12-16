//! Keyboard layouts and touchpad toggle through Hyprland.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use serde_json::Value;
use slint::{ModelRc, SharedString, VecModel};

use crate::KeyboardLayout;
use crate::bar::panels;
use crate::core::{Coalesce, hyprland, ipc, paths, windows};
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
    Devices { touchpads, active_index: active_index.min(layouts.len().saturating_sub(1)), layouts }
}

fn publish() {
    let (rows, active_index, hypr_code) = with(|s| {
        let rows: Vec<KeyboardLayout> = s.devices.layouts.iter().map(|(c, n)| KeyboardLayout { code: c.as_str().into(), name: n.as_str().into() }).collect();
        let idx = if rows.is_empty() { -1 } else { s.devices.active_index as i32 };
        let hypr_code: SharedString =
            (s.devices.layouts.len() > 1).then(|| s.devices.layouts.get(s.devices.active_index).map(|(c, _)| c.as_str())).flatten().unwrap_or("").into();
        (rows, idx, hypr_code)
    });
    LAYOUT_MODEL.with(|m| crate::components::sync_rows(m, rows));
    windows::publish("input.state", move |w| {
        w.global::<crate::Input>().set_active_index(active_index);
        w.global::<crate::Hyprland>().set_layout(hypr_code.clone());
    });
}

fn refresh_devices() {
    if hyprland::running() {
        with(|s| s.coalesce.run(read_devices));
    }
}

async fn read_devices() {
    let raw = hyprland::json("devices").await;
    if raw.is_object()
        && with(|s| {
            let parsed = parse_devices(&raw, &s.xkb_names);
            std::mem::replace(&mut s.devices, parsed) != s.devices
        })
    {
        publish();
    }
}

fn switch_layout(index: i32) {
    if index >= 0 && (index as usize) < layouts() {
        hyprland::switch_xkb_layout(index as usize);
    }
}

fn step_layout(delta: i32) {
    if let Some(i) = with(|s| {
        let n = s.devices.layouts.len() as i32;
        (n > 1).then(|| (s.devices.active_index as i32 + delta).rem_euclid(n) as usize)
    }) {
        hyprland::switch_xkb_layout(i);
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
    let (available, enabled) = with(|s| (hyprland::running() && !s.devices.touchpads.is_empty(), !s.touchpad_disabled));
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
        "status" if !hyprland::running() => "unavailable".into(),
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

    if !hyprland::running() {
        return publish();
    }
    let instance = hyprland::instance_signature();
    let off_path = paths::own_runtime_dir().join("touchpad-off");
    let disabled = !instance.is_empty() && std::fs::read_to_string(off_path).is_ok_and(|t| t.trim() == instance);
    with(|s| (s.instance, s.touchpad_disabled) = (instance, disabled));
    hyprland::on_devices_changed(|| with(|s| s.refresh_timer.start(slint::TimerMode::SingleShot, Duration::from_millis(50), refresh_devices)));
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
