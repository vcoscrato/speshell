//! What the shell needs from the compositor: workspaces, open windows, the displays'
//! arrangement and power, keyboard layouts and touchpads, the focused screen, and ending the
//! session. Hyprland's IPC answers all of it. The standard protocols fall short there:
//! output management can neither mirror nor unmirror and overrides Hyprland's monitor rules
//! while bound, activating a foreign toplevel leaves an open scratchpad over it, and
//! wl_keyboard tells an unfocused client nothing of layout switches. Features ask here in
//! their own terms and hide what isn't available.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    os::unix::net::{SocketAddr, UnixStream},
    path::PathBuf,
    process::Stdio,
    rc::Rc,
};

use async_io::Async;
use futures_lite::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, io::BufReader};
use serde_json::Value;
use slint::{ModelRc, VecModel};

use crate::Workspace;
use crate::core::{Coalesce, Listeners, command, launch, paths, windows};

fn socket(name: &str) -> Option<PathBuf> {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    Some(socket_path(paths::runtime_dir().join("hypr").join(sig).join(name)))
}

fn socket_path(path: PathBuf) -> PathBuf {
    if SocketAddr::from_pathname(&path).is_ok() { path } else { path.canonicalize().unwrap_or(path) }
}

/// Whether the compositor answers. Without it the features below stay hidden.
pub fn available() -> bool {
    socket(".socket.sock").is_some_and(|p| p.exists())
}

/// Names this compositor session, for state that should last as long as it does.
pub fn session_id() -> String {
    std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default()
}

/// The compositor this module speaks to, as people know it.
pub const NAME: &str = "Hyprland";

/// Its login session, which the greeter picks when nobody has picked one yet.
pub const SESSION: &str = "hyprland";

/// The desktop's name for OnlyShowIn and NotShowIn when the session doesn't set one.
pub fn desktop_name() -> &'static str {
    if available() { NAME } else { "" }
}

async fn request(command: &str) -> Option<String> {
    let mut stream = Async::<UnixStream>::connect(socket(".socket.sock")?).await.ok()?;
    stream.write_all(command.as_bytes()).await.ok()?;
    let mut out = String::new();
    stream.read_to_string(&mut out).await.ok()?;
    Some(out)
}

async fn json(what: &str) -> Value {
    request(&format!("j/{what}")).await.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// Runs a dispatcher in Lua syntax, falling back to legacy `dispatcher args`.
async fn dispatch_one(lua: &str, legacy: &str) -> bool {
    request(&format!("/dispatch {lua}")).await.is_some_and(|r| r.trim() == "ok")
        || request(&format!("/dispatch {legacy}")).await.is_some_and(|r| r.trim() == "ok")
}

fn dispatch(lua: String, legacy: String) {
    let _ = slint::spawn_local(async move {
        dispatch_one(&lua, &legacy).await;
    });
}

async fn lua_config() -> bool {
    if let Some(lua) = LUA.get() {
        return lua;
    }
    let status = json("status").await;
    let lua = status["configProvider"] == "lua";
    if !status.is_null() {
        LUA.set(Some(lua));
    }
    lua
}

async fn configure(lua: &str, keyword: &str, value: &str) -> Result<(), String> {
    let asked = if lua_config().await { format!("/eval {lua}") } else { format!("/keyword {keyword} {value}") };
    let answer = request(&asked).await.ok_or_else(|| "Hyprland did not answer.".to_string())?;
    match answer.trim() {
        "ok" => Ok(()),
        error => Err(error.strip_prefix("error:").unwrap_or(error).trim().to_string()),
    }
}

fn lua_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

thread_local! {
    static MODELS: RefCell<HashMap<String, Rc<VecModel<Workspace>>>> = RefCell::new(HashMap::new());
    static FOCUSED: RefCell<String> = const { RefCell::new(String::new()) };
    static WORKSPACES_SYNC: Coalesce = Coalesce::default();
    static OUTPUT_LISTENERS: Listeners = const { Listeners::new() };
    static FOCUS_LISTENERS: Listeners = const { Listeners::new() };
    static DEVICE_LISTENERS: Listeners = const { Listeners::new() };
    static LUA: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Displays came or went.
pub fn on_outputs_changed(f: impl Fn() + 'static) {
    OUTPUT_LISTENERS.with(|l| l.add(Rc::new(f)));
}

/// Another screen took the focus.
pub fn on_focus_changed(f: impl Fn() + 'static) {
    FOCUS_LISTENERS.with(|l| l.add(Rc::new(f)));
}

/// The keyboard layout or the input devices changed.
pub fn on_devices_changed(f: impl Fn() + 'static) {
    DEVICE_LISTENERS.with(|l| l.add(Rc::new(f)));
}

/// The screen with the focus, or the first screen while the compositor hasn't said.
pub fn focused_output() -> String {
    let focused = FOCUSED.with(|f| f.borrow().clone());
    if !focused.is_empty() { focused } else { crate::platform::outputs().into_iter().next().map_or_default(|o| o.0) }
}

fn set_focused(name: &str) {
    if FOCUSED.replace(name.to_string()) != name {
        FOCUS_LISTENERS.with(Listeners::notify);
    }
}

// ── Workspaces ──

fn model(monitor: &str) -> Rc<VecModel<Workspace>> {
    MODELS.with(|m| m.borrow_mut().entry(monitor.to_string()).or_default().clone())
}

fn workspaces(monitors: &Value, workspaces: &Value) -> HashMap<String, Vec<Workspace>> {
    let mut out = HashMap::new();
    for m in monitors.as_array().into_iter().flatten() {
        let Some(monitor) = m["name"].as_str() else { continue };
        let active = m["activeWorkspace"]["id"].as_i64().unwrap_or(-1) as i32;
        let mut list: Vec<Workspace> = workspaces
            .as_array()
            .into_iter()
            .flatten()
            .filter(|w| w["monitor"] == monitor && w["id"].as_i64().unwrap_or(0) > 0)
            .map(|w| {
                let id = w["id"].as_i64().unwrap_or(0) as i32;
                Workspace {
                    id,
                    name: w["name"].as_str().unwrap_or("").into(),
                    active: id == active,
                    occupied: w["windows"].as_i64().unwrap_or(0) > 0,
                    title: w["lastwindowtitle"].as_str().unwrap_or("").into(),
                }
            })
            .filter(|w| w.occupied || w.active)
            .collect();
        list.sort_by_key(|w| w.id);
        out.insert(monitor.to_string(), list);
    }
    out
}

fn workspaces_changed() {
    WORKSPACES_SYNC.with(|c| c.run(read_workspaces));
}

async fn read_workspaces() {
    let (monitors, all) = futures_lite::future::zip(json("monitors"), json("workspaces")).await;
    for (monitor, list) in workspaces(&monitors, &all) {
        crate::components::sync_rows(&model(&monitor), list);
    }
    if let Some(name) = monitors.as_array().and_then(|ms| ms.iter().find(|m| m["focused"] == true)).and_then(|m| m["name"].as_str()) {
        set_focused(name);
    }
}

fn on_event(line: &[u8]) {
    let line = String::from_utf8_lossy(line);
    let (name, data) = line.trim_end().split_once(">>").unwrap_or((&line, ""));
    match name {
        "focusedmon" | "focusedmonv2" => {
            set_focused(data.split(',').next().unwrap_or_default());
            workspaces_changed();
        }
        "workspace" | "workspacev2" | "createworkspace" | "createworkspacev2" | "destroyworkspace" | "destroyworkspacev2" | "openwindow" | "closewindow"
        | "movewindow" | "movewindowv2" | "moveworkspace" | "moveworkspacev2" | "renameworkspace" | "windowtitle" | "windowtitlev2" => workspaces_changed(),
        "activelayout" | "configreloaded" => DEVICE_LISTENERS.with(Listeners::notify),
        "monitoradded" | "monitoraddedv2" | "monitorremoved" | "monitorremovedv2" => OUTPUT_LISTENERS.with(Listeners::notify),
        _ => {}
    }
}

// ── Windows ──

#[derive(Clone, Debug)]
pub struct Window {
    id: String,
    pub app_id: String,
    pub title: String,
    pub workspace: String,
    /// On a scratchpad workspace, which shows over the others.
    pub scratchpad: bool,
    shown: bool,
}

fn parse_windows(monitors: &Value, clients: &Value) -> Vec<Window> {
    let shown_specials: Vec<&str> =
        monitors.as_array().into_iter().flatten().filter_map(|m| m["specialWorkspace"]["name"].as_str()).filter(|s| !s.is_empty()).collect();
    let mut list: Vec<(i64, Window)> = clients
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| {
            c["mapped"].as_bool() != Some(false)
                && c["workspace"].is_object()
                && (c["workspace"]["id"].as_i64().unwrap_or(0) > 0 || c["workspace"]["name"].as_str().is_some_and(|n| n.starts_with("special:")))
        })
        .map(|c| {
            let name = c["workspace"]["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from)
                .unwrap_or_else(|| c["workspace"]["id"].as_i64().unwrap_or(0).to_string());
            let scratchpad = name.starts_with("special:");
            let shown = scratchpad && shown_specials.contains(&name.as_str());
            let app_id = c["class"].as_str().filter(|s| !s.is_empty()).or_else(|| c["initialClass"].as_str()).unwrap_or("").to_string();
            (
                c["focusHistoryID"].as_i64().unwrap_or(i64::MAX),
                Window {
                    id: c["address"].as_str().unwrap_or("").to_string(),
                    app_id,
                    title: c["title"].as_str().unwrap_or("").to_string(),
                    workspace: name,
                    scratchpad,
                    shown,
                },
            )
        })
        .collect();
    list.sort_by_key(|(history, _)| *history);
    list.into_iter().map(|(_, w)| w).collect()
}

/// The open windows, the most recently focused first.
pub async fn open_windows() -> Vec<Window> {
    if !available() {
        return Vec::new();
    }
    let (monitors, clients) = futures_lite::future::zip(json("monitors"), json("clients")).await;
    parse_windows(&monitors, &clients)
}

/// Brings a window forward, showing its scratchpad or leaving an open one.
pub fn focus_window(window: &Window) {
    let addr = format!("address:{}", window.id);
    let special = (window.scratchpad && !window.shown).then(|| window.workspace.strip_prefix("special:").unwrap_or("").to_string());
    let _ = slint::spawn_local(async move {
        if let Some(name) = special {
            dispatch_one(&format!("hl.dsp.workspace.toggle_special({})", lua_quote(&name)), &format!("togglespecialworkspace {name}")).await;
        }
        dispatch_one(&format!("hl.dsp.focus({{ window = {} }})", lua_quote(&addr)), &format!("focuswindow {addr}")).await;
    });
}

/// Focuses the most recent window of any of these app ids; false when none is open.
pub async fn focus_app(app_ids: &[String]) -> bool {
    if !available() {
        return false;
    }
    let clients = json("clients").await;
    let window = clients
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["class"].as_str().is_some_and(|class| app_ids.iter().any(|w| w.eq_ignore_ascii_case(class))))
        .min_by_key(|c| c["focusHistoryID"].as_i64().unwrap_or(i64::MAX));
    let Some(address) = window.and_then(|c| c["address"].as_str()) else { return false };
    let addr = format!("address:{address}");
    dispatch_one(&format!("hl.dsp.focus({{ window = {} }})", lua_quote(&addr)), &format!("focuswindow {addr}")).await
}

// ── Displays ──

/// A display as the compositor arranges it. Modes are keyed `WxH@R.RR`; "preferred" asks
/// for the display's own.
#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub model: String,
    pub on: bool,
    pub focused: bool,
    pub width: i64,
    pub height: i64,
    pub mode: String,
    pub modes: Vec<String>,
    pub scale: f64,
    pub transform: i64,
    pub x: i64,
    pub y: i64,
    pub mirror_of: String,
}

pub fn parse_mode(text: &str) -> Option<(i64, i64, f64)> {
    let text = text.trim();
    let (size, rate) = text.strip_suffix("Hz").unwrap_or(text).split_once('@')?;
    let (w, h) = size.split_once('x')?;
    let (w, h, r): (i64, i64, f64) = (w.parse().ok()?, h.parse().ok()?, rate.trim().parse().ok()?);
    (w > 0 && h > 0 && r > 0.0).then_some((w, h, r))
}

pub fn mode_key((w, h, r): (i64, i64, f64)) -> String {
    format!("{w}x{h}@{r:.2}")
}

fn parse_monitor(m: &Value, names: &HashMap<i64, String>) -> Option<Monitor> {
    let int = |key: &str| m.get(key).and_then(Value::as_i64).unwrap_or(0);
    let rate = m.get("refreshRate").and_then(Value::as_f64).unwrap_or(0.0);
    let current = (int("width") > 0 && int("height") > 0 && rate > 0.0).then_some((int("width"), int("height"), rate));
    let mut modes: Vec<_> =
        m.get("availableModes").and_then(Value::as_array).into_iter().flatten().filter_map(|v| parse_mode(v.as_str()?)).chain(current).collect();
    modes.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(b.2.total_cmp(&a.2)));
    let mut keys: Vec<String> = modes.into_iter().map(mode_key).collect();
    keys.dedup();
    Some(Monitor {
        name: m.get("name")?.as_str()?.to_string(),
        model: m.get("model").and_then(Value::as_str).unwrap_or_default().to_string(),
        on: !m.get("disabled").and_then(Value::as_bool).unwrap_or(false),
        focused: m.get("focused").and_then(Value::as_bool).unwrap_or(false),
        width: int("width").max(1),
        height: int("height").max(1),
        mode: current.map_or_else(|| "preferred".into(), mode_key),
        modes: keys,
        scale: m.get("scale").and_then(Value::as_f64).filter(|s| *s > 0.0).unwrap_or(1.0),
        transform: int("transform").clamp(0, 7),
        x: int("x"),
        y: int("y"),
        mirror_of: m.get("mirrorOf").and_then(|v| v.as_str()?.parse().ok()).and_then(|id: i64| names.get(&id).cloned()).unwrap_or_default(),
    })
}

fn parse_monitors(raw: &Value) -> Option<Vec<Monitor>> {
    let all = raw.as_array()?;
    let names: HashMap<i64, String> = all.iter().filter_map(|m| Some((m.get("id")?.as_i64()?, m.get("name")?.as_str()?.to_string()))).collect();
    Some(all.iter().filter_map(|m| parse_monitor(m, &names)).collect())
}

/// Every display, those turned off included; None when the compositor didn't answer.
pub async fn monitors() -> Option<Vec<Monitor>> {
    parse_monitors(&json("monitors all").await)
}

fn monitor_rule(m: &Monitor) -> (String, String) {
    let q = lua_quote;
    if !m.on {
        return (format!("hl.monitor({{ output = {}, disabled = true }})", q(&m.name)), format!("{},disable", m.name));
    }
    let position = if m.mirror_of.is_empty() { format!("{}x{}", m.x, m.y) } else { "0x0".into() };
    let lua = format!(
        "hl.monitor({{ output = {}, mode = {}, position = {}, scale = {}, transform = {}, mirror = {}, disabled = false }})",
        q(&m.name),
        q(&m.mode),
        q(&position),
        m.scale,
        m.transform,
        q(&m.mirror_of)
    );
    let mut legacy = format!("{},{},{position},{},transform,{}", m.name, m.mode, m.scale, m.transform);
    if !m.mirror_of.is_empty() {
        legacy += &format!(",mirror,{}", m.mirror_of);
    }
    (lua, legacy)
}

/// Sets these displays as given, one by one; the others keep theirs.
pub async fn arrange(monitors: &[Monitor]) -> Result<(), String> {
    for m in monitors {
        let (lua, legacy) = monitor_rule(m);
        configure(&lua, "monitor", &legacy).await?;
    }
    Ok(())
}

/// Turns every display's picture off or back on, leaving the arrangement alone.
pub fn set_displays_powered(on: bool) {
    if available() {
        let action = if on { "on" } else { "off" };
        dispatch(format!("hl.dsp.dpms({{ action = \"{action}\" }})"), format!("dpms {action}"));
    }
}

// ── Input devices ──

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Devices {
    /// The keyboard's layouts as XKB layout and variant.
    pub layouts: Vec<(String, String)>,
    pub active: usize,
    /// The active layout's name, when the compositor gives one.
    pub active_name: String,
    pub touchpads: Vec<String>,
}

fn parse_devices(parsed: &Value) -> Devices {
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
    let layouts: Vec<(String, String)> =
        raw.split(',').map(str::trim).enumerate().map(|(i, layout)| (layout.to_string(), variants.get(i).copied().unwrap_or("").to_string())).collect();
    let active = (kb["active_layout_index"].as_u64().unwrap_or(0) as usize).min(layouts.len().saturating_sub(1));
    Devices { touchpads, active, active_name: kb["active_keymap"].as_str().unwrap_or("").to_string(), layouts }
}

/// The keyboard layouts and touchpads; None when the compositor didn't answer.
pub async fn devices() -> Option<Devices> {
    let raw = json("devices").await;
    raw.is_object().then(|| parse_devices(&raw))
}

/// Switches every keyboard to its layout at `index`.
pub fn switch_layout(index: usize) {
    if available() {
        let _ = slint::spawn_local(async move {
            let _ = request(&format!("/switchxkblayout all {index}")).await;
        });
    }
}

pub async fn set_touchpad(name: &str, on: bool) -> Result<(), String> {
    let lua = format!("hl.device({{ name = {}, enabled = {on} }})", lua_quote(name));
    configure(&lua, &format!("device[{name}]:enabled"), &on.to_string()).await
}

// ── Session ──

/// Ends the session, closing apps gracefully where hyprshutdown is installed. None when the
/// compositor isn't there to end it.
pub async fn end_session() -> Option<Result<(), String>> {
    if !available() {
        return None;
    }
    if !launch::has_command("hyprshutdown") {
        return Some(if dispatch_one("hl.dsp.exit()", "exit").await { Ok(()) } else { Err(String::new()) });
    }
    let Ok(out) = command("hyprshutdown").stdout(Stdio::null()).output().await else { return Some(Err(String::new())) };
    Some(if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("").trim().to_string()) })
}

pub fn start() {
    windows::publish("workspaces", |w| {
        crate::slint_set!(w.global::<crate::Workspaces>(),
            on_list => |m| ModelRc::from(model(&m)),
            on_focus => |id| dispatch(format!("hl.dsp.focus({{ workspace = {id} }})"), format!("workspace {id}")),
        );
    });
    if !available() {
        return;
    }
    workspaces_changed();
    let Some(path) = socket(".socket2.sock") else { return };
    let _ = slint::spawn_local(async move {
        let stream = match Async::<UnixStream>::connect(path).await {
            Ok(stream) => stream,
            Err(e) => return eprintln!("speshell: Hyprland events: {e}"),
        };
        let mut events = BufReader::new(stream);
        let mut line = Vec::new();
        while events.read_until(b'\n', &mut line).await.is_ok_and(|n| n > 0) {
            on_event(&line);
            line.clear();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::{fs::symlink, net::UnixListener};

    #[test]
    fn preview_can_reach_both_sockets_through_a_long_runtime_alias() {
        let root = tempfile::tempdir().unwrap();
        let real = root.path().join("hypr");
        std::fs::create_dir(&real).unwrap();
        let alias = root.path().join("preview".repeat(16));
        symlink(&real, &alias).unwrap();
        for name in [".socket.sock", ".socket2.sock"] {
            let _listener = UnixListener::bind(real.join(name)).unwrap();
            let path = alias.join(name);
            assert!(SocketAddr::from_pathname(&path).is_err());
            UnixStream::connect(socket_path(path)).unwrap();
        }
    }

    #[test]
    fn reads_monitors() {
        let raw: Value = serde_json::from_str(
            r#"[{"id": 0, "name": "eDP-1", "width": 1920, "height": 1200, "refreshRate": 60.00200, "x": 0, "y": 0, "scale": 1.25,
                 "transform": 1, "disabled": false, "mirrorOf": "none", "availableModes": ["1920x1200@60.00Hz", "1280x800@59.81Hz"]},
                {"id": 1, "name": "DP-2", "width": 2560, "height": 1440, "refreshRate": 143.99800, "x": 960, "y": 0, "scale": 1.00,
                 "disabled": false, "mirrorOf": "0"},
                {"id": 2, "name": "HDMI-A-1", "width": 0, "height": 0, "refreshRate": 0, "x": 0, "y": 0, "scale": 1, "disabled": true}]"#,
        )
        .unwrap();
        let m = parse_monitors(&raw).unwrap();
        assert_eq!(m.iter().map(|m| (m.name.as_str(), m.on)).collect::<Vec<_>>(), [("eDP-1", true), ("DP-2", true), ("HDMI-A-1", false)]);
        assert_eq!((m[0].mode.as_str(), m[0].scale, m[0].transform, m[1].x, m[2].mode.as_str()), ("1920x1200@60.00", 1.25, 1, 960, "preferred"));
        assert_eq!((m[0].modes.clone(), m[1].mode.as_str()), (vec!["1920x1200@60.00".to_string(), "1280x800@59.81".into()], "2560x1440@144.00"));
        assert_eq!((m[0].mirror_of.as_str(), m[1].mirror_of.as_str()), ("", "eDP-1"));
        assert_eq!(parse_monitors(&Value::Null), None);
    }

    #[test]
    fn reads_devices() {
        let raw: Value = serde_json::from_str(r#"{
            "mice": [{"name":"logitech-mouse"},{"name":"elan0678-Touchpad"}],
            "keyboards": [
                {"name":"power-button","main":false,"layout":"us","variant":"","active_keymap":"English (US)","active_layout_index":0},
                {"name":"at-kb","main":true,"layout":"us,br,de","variant":",nodeadkeys,","active_keymap":"Portuguese (Brazil, no dead keys)","active_layout_index":1}
            ]
        }"#).unwrap();
        let d = parse_devices(&raw);
        assert_eq!(d.touchpads, vec!["elan0678-Touchpad"]);
        assert_eq!((d.active, d.active_name.as_str()), (1, "Portuguese (Brazil, no dead keys)"));
        assert_eq!(d.layouts, [("us", ""), ("br", "nodeadkeys"), ("de", "")].map(|(l, v)| (l.to_string(), v.to_string())));
        assert!(parse_devices(&Value::Null).layouts.is_empty());
    }
}
