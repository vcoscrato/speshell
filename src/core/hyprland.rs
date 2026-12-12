//! Hyprland over its sockets, on the shell's loop: requests on .socket.sock (what hyprctl
//! does, without a process per call), and the events on .socket2.sock that keep each
//! screen's workspaces, the focused screen and the keyboard layout up to date in the
//! Hyprland global.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    os::unix::net::{SocketAddr, UnixStream},
    path::PathBuf,
    rc::Rc,
};

use async_io::Async;
use futures_lite::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, io::BufReader};
use serde_json::Value;
use slint::{ModelRc, VecModel};

use crate::Workspace;
use crate::core::{paths, windows};

fn socket(name: &str) -> Option<PathBuf> {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    Some(socket_path(paths::runtime_dir().join("hypr").join(sig).join(name)))
}

// A private runtime directory can symlink hypr/ to the compositor's directory.
// UnixStream checks the length of the supplied path before following symlinks.
fn socket_path(path: PathBuf) -> PathBuf {
    if SocketAddr::from_pathname(&path).is_ok() {
        return path;
    }
    path.canonicalize().unwrap_or(path)
}

pub fn instance_signature() -> String {
    std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default()
}

pub fn running() -> bool {
    socket(".socket.sock").is_some_and(|p| p.exists())
}

async fn request(command: &str) -> Option<String> {
    let mut stream = Async::<UnixStream>::connect(socket(".socket.sock")?).await.ok()?;
    stream.write_all(command.as_bytes()).await.ok()?;
    let mut out = String::new();
    stream.read_to_string(&mut out).await.ok()?;
    Some(out)
}

pub async fn json(what: &str) -> Value {
    request(&format!("j/{what}")).await.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// Runs a Lua dispatcher, as the user's config is Lua.
pub fn dispatch(lua: String) {
    let _ = slint::spawn_local(async move {
        let _ = request(&format!("/dispatch {lua}")).await;
    });
}

async fn dispatch_one(lua: &str, legacy: &str) {
    let ok = request(&format!("/dispatch {lua}")).await.is_some_and(|r| r.trim() == "ok");
    if !ok {
        let _ = request(&format!("/dispatch {legacy}")).await;
    }
}

/// Runs a dispatcher in Lua syntax, falling back to legacy `dispatcher args` if Hyprland
/// rejects the Lua call.
pub fn dispatch_with_fallback(lua: String, legacy: String) {
    let _ = slint::spawn_local(async move {
        dispatch_one(&lua, &legacy).await;
    });
}

/// Switches every keyboard to the layout at `index`.
pub fn switch_xkb_layout(index: usize) {
    if !running() {
        return;
    }
    let _ = slint::spawn_local(async move {
        let _ = request(&format!("/switchxkblayout all {index}")).await;
    });
}

/// Whether Hyprland reads a Lua config, as its status says; asked until it answers.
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

/// Changes a runtime Hyprland setting, written for each config syntax: `lua` evaluated
/// under a Lua config, else `keyword` set to `value`. The error is Hyprland's answer.
pub async fn configure(lua: &str, keyword: &str, value: &str) -> Result<(), String> {
    let asked = if lua_config().await { format!("/eval {lua}") } else { format!("/keyword {keyword} {value}") };
    let answer = request(&asked).await.ok_or_else(|| "Hyprland did not answer.".to_string())?;
    match answer.trim() {
        "ok" => Ok(()),
        error => Err(error.strip_prefix("error:").unwrap_or(error).trim().to_string()),
    }
}

/// Escapes a string as a Lua string literal.
pub fn lua_quote(value: &str) -> String {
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
    /// Each screen's workspaces, the list its bar shows.
    static MODELS: RefCell<HashMap<String, Rc<VecModel<Workspace>>>> = RefCell::new(HashMap::new());
    static FOCUSED: RefCell<String> = const { RefCell::new(String::new()) };
    /// A change came since the last read began; and a read runs.
    static DUE: Cell<bool> = const { Cell::new(false) };
    static READING: Cell<bool> = const { Cell::new(false) };
    static MONITOR_LISTENERS: RefCell<Vec<Rc<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
    static FOCUS_LISTENERS: RefCell<Vec<Rc<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
    static DEVICE_LISTENERS: RefCell<Vec<Rc<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
    static LUA: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Runs `f` whenever Hyprland reports a monitor added or removed.
pub fn on_monitors_changed(f: impl Fn() + 'static) {
    MONITOR_LISTENERS.with(|l| l.borrow_mut().push(Rc::new(f)));
}

/// Runs `f` whenever Hyprland focuses another monitor, as the pointer moves onto it.
pub fn on_focus_changed(f: impl Fn() + 'static) {
    FOCUS_LISTENERS.with(|l| l.borrow_mut().push(Rc::new(f)));
}

/// Runs `f` whenever Hyprland's active layout or config reloads.
pub fn on_devices_changed(f: impl Fn() + 'static) {
    DEVICE_LISTENERS.with(|l| l.borrow_mut().push(Rc::new(f)));
}

/// The screen Hyprland has focused; without Hyprland, or before it says, the first output.
pub fn focused_monitor() -> String {
    let focused = FOCUSED.with(|f| f.borrow().clone());
    if !focused.is_empty() {
        return focused;
    }
    crate::platform::outputs().into_iter().next().map(|o| o.0).unwrap_or_default()
}

fn model(monitor: &str) -> Rc<VecModel<Workspace>> {
    MODELS.with(|m| m.borrow_mut().entry(monitor.to_string()).or_default().clone())
}

/// Each monitor's workspaces with windows, and its active one, by id.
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

/// Reads the workspaces again after a change, changing only the lists that differ; changes
/// that come while it reads make one more read, not one each.
fn workspaces_changed() {
    DUE.set(true);
    if READING.replace(true) {
        return;
    }
    let _ = slint::spawn_local(async {
        while DUE.replace(false) {
            let (monitors, all) = futures_lite::future::zip(json("monitors"), json("workspaces")).await;
            if let Some(name) = monitors.as_array().and_then(|ms| ms.iter().find(|m| m["focused"] == true)).and_then(|m| m["name"].as_str()) {
                FOCUSED.set(name.to_string());
            }
            for (monitor, list) in workspaces(&monitors, &all) {
                let model = model(&monitor);
                crate::components::sync_rows(&model, list);
            }
        }
        READING.set(false);
    });
}

/// An event line: its name, then ">>" and its data.
fn on_event(line: &[u8]) {
    let line = String::from_utf8_lossy(line);
    let (name, data) = line.trim_end().split_once(">>").unwrap_or((&line, ""));
    match name {
        "focusedmon" | "focusedmonv2" => {
            FOCUSED.set(data.split(',').next().unwrap_or_default().to_string());
            workspaces_changed();
            for f in FOCUS_LISTENERS.with(|l| l.borrow().clone()) {
                f();
            }
        }
        "workspace" | "workspacev2" | "createworkspace" | "createworkspacev2" | "destroyworkspace" | "destroyworkspacev2" | "openwindow" | "closewindow"
        | "movewindow" | "movewindowv2" | "moveworkspace" | "moveworkspacev2" | "renameworkspace" | "windowtitle" | "windowtitlev2" => workspaces_changed(),
        "activelayout" | "configreloaded" => {
            for f in DEVICE_LISTENERS.with(|l| l.borrow().clone()) {
                f();
            }
        }
        "monitoradded" | "monitoraddedv2" | "monitorremoved" | "monitorremovedv2" => {
            for f in MONITOR_LISTENERS.with(|l| l.borrow().clone()) {
                f();
            }
        }
        _ => {}
    }
}

/// A mapped Hyprland window for the launcher.
#[derive(Clone, Debug)]
pub struct OpenWindow {
    pub address: String,
    pub app_class: String,
    pub title: String,
    pub workspace_name: String,
    pub special: bool,
    pub shown: bool,
}

/// Parses `monitors` and `clients` JSON into mapped windows, last focused first.
pub fn parse_open_windows(monitors: &Value, clients: &Value) -> Vec<OpenWindow> {
    let shown_specials: Vec<&str> =
        monitors.as_array().into_iter().flatten().filter_map(|m| m["specialWorkspace"]["name"].as_str()).filter(|s| !s.is_empty()).collect();
    let mut list: Vec<(i64, OpenWindow)> = clients
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| {
            c["mapped"].as_bool() != Some(false)
                && c["workspace"].is_object()
                && (c["workspace"]["id"].as_i64().unwrap_or(0) > 0 || c["workspace"]["name"].as_str().is_some_and(|n| n.starts_with("special:")))
        })
        .map(|c| {
            let ws_name = c["workspace"]["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from)
                .unwrap_or_else(|| c["workspace"]["id"].as_i64().unwrap_or(0).to_string());
            let special = ws_name.starts_with("special:");
            let shown = special && shown_specials.contains(&ws_name.as_str());
            let app_class = c["class"].as_str().filter(|s| !s.is_empty()).or_else(|| c["initialClass"].as_str()).unwrap_or("").to_string();
            let history = c["focusHistoryID"].as_i64().unwrap_or(i64::MAX);
            (
                history,
                OpenWindow {
                    address: c["address"].as_str().unwrap_or("").to_string(),
                    app_class,
                    title: c["title"].as_str().unwrap_or("").to_string(),
                    workspace_name: ws_name,
                    special,
                    shown,
                },
            )
        })
        .collect();
    list.sort_by_key(|(history, _)| *history);
    list.into_iter().map(|(_, w)| w).collect()
}

/// Focuses `window`, revealing its special workspace first if hidden.
pub fn focus_window(window: &OpenWindow) {
    let addr = format!("address:{}", window.address);
    let special = (window.special && !window.shown).then(|| window.workspace_name.strip_prefix("special:").unwrap_or("").to_string());
    let _ = slint::spawn_local(async move {
        if let Some(name) = special {
            dispatch_one(&format!("hl.dsp.workspace.toggle_special({})", lua_quote(&name)), &format!("togglespecialworkspace {name}")).await;
        }
        dispatch_one(&format!("hl.dsp.focus({{ window = {} }})", lua_quote(&addr)), &format!("focuswindow {addr}")).await;
    });
}

/// Focuses the app's last used window, found by its class (any of `classes`, whatever their
/// case). Returns false when the app has none.
pub async fn focus_class(classes: &[String]) -> bool {
    let clients = json("clients").await;
    let window = clients
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["class"].as_str().is_some_and(|class| classes.iter().any(|w| w.eq_ignore_ascii_case(class))))
        .min_by_key(|c| c["focusHistoryID"].as_i64().unwrap_or(i64::MAX));
    let Some(address) = window.and_then(|c| c["address"].as_str()) else { return false };
    request(&format!("/dispatch hl.dsp.focus({{ window = \"address:{address}\" }})")).await.is_some()
}

/// Fills the Hyprland global and follows Hyprland's events.
pub fn start() {
    windows::publish("hyprland", |w| {
        let g = w.global::<crate::Hyprland>();
        g.on_workspaces(|monitor| ModelRc::from(model(&monitor)));
        g.on_focus_workspace(|id| dispatch(format!("hl.dsp.focus({{ workspace = {id} }})")));
    });
    if !running() {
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
        // Lines as bytes: a window title in one needn't be UTF-8.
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
}
