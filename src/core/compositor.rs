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
    io::{Read, Write},
    os::unix::net::{SocketAddr, UnixStream},
    path::PathBuf,
    process::Stdio,
    rc::Rc,
    time::Duration,
};

use async_io::Async;
use futures_lite::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, io::BufReader};
use serde::{Deserialize, de::DeserializeOwned};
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

async fn json<T: DeserializeOwned>(what: &str) -> Option<T> {
    let text = request(&format!("j/{what}")).await?;
    serde_json::from_str(&text).ok()
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct WorkspaceRef {
    id: i32,
    name: String,
}

impl WorkspaceRef {
    /// What tells it from the others: a number stays as a workspace is renamed.
    fn key(&self) -> String {
        if self.id > 0 { self.id.to_string() } else { self.name.clone() }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawWorkspaceRule {
    workspace_string: String,
    #[serde(default)]
    enabled: bool,
    gaps_out: Option<[i32; 4]>,
}

#[derive(Deserialize)]
struct RawGaps {
    css: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawMonitor {
    id: Option<i64>,
    name: Option<String>,
    model: String,
    disabled: bool,
    focused: bool,
    width: i64,
    height: i64,
    refresh_rate: f64,
    available_modes: Vec<String>,
    scale: f64,
    transform: i64,
    x: i64,
    y: i64,
    mirror_of: String,
    active_workspace: WorkspaceRef,
    special_workspace: WorkspaceRef,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawWorkspace {
    id: i32,
    name: String,
    monitor: String,
    windows: i64,
    lastwindowtitle: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawClient {
    address: Option<String>,
    mapped: Option<bool>,
    workspace: WorkspaceRef,
    class: Option<String>,
    pid: Option<i64>,
    #[serde(rename = "initialClass")]
    initial_class: String,
    title: String,
    #[serde(rename = "focusHistoryID")]
    focus_history_id: Option<i64>,
    at: [f32; 2],
    size: [f32; 2],
    monitor: Option<i64>,
    floating: bool,
    fullscreen: i64,
}

#[derive(Deserialize)]
struct RawLayers {
    levels: HashMap<String, Vec<RawLayer>>,
}

#[derive(Deserialize)]
struct RawLayer {
    namespace: String,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawMouse {
    name: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawKeyboard {
    main: bool,
    layout: String,
    variant: String,
    active_layout_index: i64,
    active_keymap: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawDevices {
    mice: Vec<RawMouse>,
    keyboards: Vec<RawKeyboard>,
}

/// Runs a dispatcher, written in Lua as Hyprland's Lua config takes it.
async fn dispatch_one(lua: &str) -> bool {
    request(&format!("/dispatch {lua}")).await.is_some_and(|r| r.trim() == "ok")
}

fn dispatch(lua: String) {
    let _ = slint::spawn_local(async move {
        dispatch_one(&lua).await;
    });
}

/// Changes a setting with a line of Lua, as the Lua config would.
async fn configure(lua: &str) -> Result<(), String> {
    let answer = request(&format!("/eval {lua}")).await.ok_or_else(|| "Hyprland did not answer.".to_string())?;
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
    /// The workspace in front on each screen, by its key.
    static FRONT: RefCell<HashMap<String, String>> = RefCell::default();
    static FRONT_LISTENERS: Listeners = const { Listeners::new() };
    /// The workspace that keeps room at its left, and how much.
    static ROOM: RefCell<Option<(String, i32)>> = const { RefCell::new(None) };
    static ROOM_SYNC: Coalesce = Coalesce::default();
    /// None until it is said, as a shell that crashed may have left it on.
    static LEAVES_OUT: Cell<Option<bool>> = const { Cell::new(None) };
    static OUTPUT_LISTENERS: Listeners = const { Listeners::new() };
    static RELOAD_LISTENERS: Listeners = const { Listeners::new() };
    static FOCUS_LISTENERS: Listeners = const { Listeners::new() };
    static DEVICE_LISTENERS: Listeners = const { Listeners::new() };
    static TRACKS_WORKSPACES: Cell<bool> = const { Cell::new(false) };
    static WORKSPACES_SHOWN: Cell<bool> = const { Cell::new(false) };
}

/// Displays came or went.
pub fn on_outputs_changed(f: impl Fn() + 'static) {
    OUTPUT_LISTENERS.with(|l| l.push(f));
}

/// The compositor read its config again, which drops what `arrange` set.
pub fn on_reloaded(f: impl Fn() + 'static) {
    RELOAD_LISTENERS.with(|l| l.push(f));
}

/// Another screen took the focus.
pub fn on_focus_changed(f: impl Fn() + 'static) {
    FOCUS_LISTENERS.with(|l| l.push(f));
}

/// Another workspace came to the front of a screen.
pub fn on_front_changed(f: impl Fn() + 'static) {
    FRONT_LISTENERS.with(|l| l.push(f));
}

/// The keyboard layout or the input devices changed.
pub fn on_devices_changed(f: impl Fn() + 'static) {
    DEVICE_LISTENERS.with(|l| l.push(f));
}

/// The screen with the focus, or the first screen while the compositor hasn't said.
pub fn focused_output() -> String {
    let focused = FOCUSED.with(|f| f.borrow().clone());
    if !focused.is_empty() { focused } else { crate::platform::outputs().into_iter().next().unwrap_or_default() }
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

fn workspaces(monitors: &[RawMonitor], all: &[RawWorkspace]) -> HashMap<String, Vec<Workspace>> {
    let mut out = HashMap::new();
    for m in monitors {
        let Some(monitor) = &m.name else { continue };
        let mut list: Vec<Workspace> = all
            .iter()
            .filter(|w| w.monitor == *monitor && w.id > 0)
            .map(|w| Workspace {
                id: w.id,
                name: w.name.as_str().into(),
                active: w.id == m.active_workspace.id,
                occupied: w.windows > 0,
                title: w.lastwindowtitle.as_str().into(),
            })
            .filter(|w| w.occupied || w.active)
            .collect();
        list.sort_by_key(|w| w.id);
        out.insert(monitor.clone(), list);
    }
    out
}

fn workspaces_changed() {
    if TRACKS_WORKSPACES.get() {
        WORKSPACES_SYNC.with(|c| c.run(read_workspaces));
    }
}

async fn read_workspaces() {
    let (Some(monitors), Some(all)) = futures_lite::future::zip(json::<Vec<RawMonitor>>("monitors"), json::<Vec<RawWorkspace>>("workspaces")).await else {
        return;
    };
    for (monitor, list) in workspaces(&monitors, &all) {
        crate::components::sync_rows(&model(&monitor), list);
    }
    focus_from(&monitors);
    let front = fronts(&monitors);
    if FRONT.replace(front.clone()) != front {
        FRONT_LISTENERS.with(Listeners::notify);
    }
}

/// The workspace in front on a screen, where a scratchpad is before the one it covers. It is "" where the compositor
/// doesn't tell them apart, and None until it has.
pub fn front(screen: &str) -> Option<String> {
    if available() { FRONT.with_borrow(|front| front.get(screen).cloned()) } else { Some(String::new()) }
}

fn fronts(monitors: &[RawMonitor]) -> HashMap<String, String> {
    let front = |m: &RawMonitor| if m.special_workspace.name.is_empty() { m.active_workspace.key() } else { m.special_workspace.key() };
    monitors.iter().filter_map(|m| Some((m.name.clone()?, front(m)))).filter(|(_, front)| !front.is_empty()).collect()
}

/// Has the windows of a workspace leave room at the left of its screen, those of no other. None has them take it back.
pub fn keep_room(room: Option<(String, i32)>) {
    if available() && ROOM.replace(room.clone()) != room {
        apply_room();
    }
}

fn apply_room() {
    ROOM_SYNC.with(|c| {
        c.run(async || {
            if let Err(e) = configure(&room_rule().await).await {
                eprintln!("speshell: {NAME}: {e}");
            }
        })
    });
}

/// What floats moves and grows by itself. Animated by Hyprland too, it would trail behind the pointer that drags it,
/// and stretch with each new line. The rule's name has one take the place of the last.
fn keep_floating_still() {
    let _ = slint::spawn_local(async {
        let rule = "hl.layer_rule({ name = 'speshell-floating', match = { namespace = 'speshell-(dictation|activity)' }, no_anim = true })";
        if let Err(e) = configure(rule).await {
            eprintln!("speshell: {NAME}: {e}");
        }
    });
}

/// What of the shell a recording is not to have: all that comes over the windows, not the wallpaper, the bar or the lock.
const LEFT_OUT: [&str; 12] = ["panel", "notes", "launcher", "activity", "tooltip", "toasts", "osd", "dictation", "select", "annotate", "auth", "config-error"];

pub fn leaves_out(namespace: &str) -> bool {
    namespace.strip_prefix("speshell-").is_some_and(|name| LEFT_OUT.contains(&name))
}

/// Whether it leaves them out now. To others who look at the screen, they are black.
pub fn leaving_out() -> bool {
    available() && LEAVES_OUT.get() == Some(true)
}

/// Has the compositor leave those out of what it draws for the recorder's plugin, or no longer.
pub fn leave_out(on: bool) {
    if LEAVES_OUT.replace(Some(on)) != Some(on) && available() {
        let _ = slint::spawn_local(left_out(on));
    }
}

/// The same, done once this is.
pub async fn left_out(on: bool) {
    let rule = format!("hl.layer_rule({{ name = 'speshell-unseen', match = {{ namespace = 'speshell-({})' }}, no_screen_share = {on} }})", LEFT_OUT.join("|"));
    if let Err(e) = configure(&rule).await {
        eprintln!("speshell: {NAME}: {e}");
    }
}

/// Where those on a screen are, among all the screens.
pub async fn left_out_on(screen: &str) -> Option<Vec<crate::platform::Rect>> {
    let mut screens: HashMap<String, RawLayers> = json("layers").await?;
    let layers = screens.remove(screen)?.levels.into_values().flatten();
    Some(layers.filter(|l| leaves_out(&l.namespace)).map(|l| (l.x, l.y, l.w, l.h)).collect())
}

/// The config's Lua holds on to the rule, for this shell to take it back, or the next after a crash. One that is tried out
/// beside it has its own.
fn no_room() -> String {
    let name = lua_quote(&format!("speshell_room {}", super::ipc::socket_path().display()));
    format!("local name = {name} if _G[name] then _G[name]:set_enabled(false) end _G[name] = nil")
}

/// A rule of its own beside the user's for that workspace, which it goes by for the other sides.
async fn room_rule() -> String {
    let Some((workspace, room)) = ROOM.with_borrow(Clone::clone) else { return no_room() };
    let (rules, gaps) = futures_lite::future::zip(json::<Vec<RawWorkspaceRule>>("workspacerules"), json::<RawGaps>("getoption general:gaps_out")).await;
    let own = rules.unwrap_or_default().into_iter().filter(|r| r.enabled && r.workspace_string == workspace).filter_map(|r| r.gaps_out).next_back();
    let sides = || gaps?.css.split(' ').map(|side| side.parse().ok()).collect::<Option<Vec<i32>>>()?.try_into().ok();
    let [top, right, bottom, left] = own.or_else(sides).unwrap_or_default();
    let of = match workspace.parse::<i32>() {
        Ok(id) => format!("r[{id}-{id}]"),
        Err(_) => format!("n[s:{workspace}] n[e:{workspace}]"),
    };
    format!(
        "{} _G[name] = hl.workspace_rule({{ workspace = {}, gaps_out = {{ top = {top}, right = {right}, bottom = {bottom}, left = {} }} }})",
        no_room(),
        lua_quote(&of),
        left + room
    )
}

fn focus_from(monitors: &[RawMonitor]) {
    if let Some(name) = monitors.iter().find(|m| m.focused).and_then(|m| m.name.as_deref()) {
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
        | "movewindow" | "movewindowv2" | "moveworkspace" | "moveworkspacev2" | "renameworkspace" | "activespecial" => workspaces_changed(),
        "windowtitle" | "windowtitlev2" if WORKSPACES_SHOWN.get() => workspaces_changed(),
        "activelayout" => DEVICE_LISTENERS.with(Listeners::notify),
        "configreloaded" => {
            DEVICE_LISTENERS.with(Listeners::notify);
            apply_room();
            keep_floating_still();
            if LEAVES_OUT.get() == Some(true) {
                let _ = slint::spawn_local(left_out(true));
            }
            RELOAD_LISTENERS.with(Listeners::notify);
        }
        "monitoradded" | "monitoraddedv2" | "monitorremoved" | "monitorremovedv2" => {
            workspaces_changed();
            OUTPUT_LISTENERS.with(Listeners::notify);
        }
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

fn parse_windows(monitors: &[RawMonitor], clients: &[RawClient]) -> Vec<Window> {
    let shown_specials: Vec<&str> = monitors.iter().map(|m| m.special_workspace.name.as_str()).filter(|s| !s.is_empty()).collect();
    let mut list: Vec<(i64, Window)> = clients
        .iter()
        .filter(|c| c.mapped != Some(false) && (c.workspace.id > 0 || c.workspace.name.starts_with("special:")))
        .map(|c| {
            let name = if c.workspace.name.is_empty() { c.workspace.id.to_string() } else { c.workspace.name.clone() };
            let scratchpad = name.starts_with("special:");
            let shown = scratchpad && shown_specials.contains(&name.as_str());
            let app_id = c.class.as_deref().filter(|s| !s.is_empty()).unwrap_or(&c.initial_class).to_string();
            (
                c.focus_history_id.unwrap_or(i64::MAX),
                Window { id: c.address.clone().unwrap_or_default(), app_id, title: c.title.clone(), workspace: name, scratchpad, shown },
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
    let (monitors, clients) = futures_lite::future::zip(json::<Vec<RawMonitor>>("monitors"), json::<Vec<RawClient>>("clients")).await;
    parse_windows(&monitors.unwrap_or_default(), &clients.unwrap_or_default())
}

/// The windows in sight, by screen, the one in front first: left, top, width and height on it, in points.
pub async fn window_areas() -> Vec<(String, [f32; 4])> {
    if !available() {
        return Vec::new();
    }
    let (monitors, clients) = futures_lite::future::zip(json::<Vec<RawMonitor>>("monitors"), json::<Vec<RawClient>>("clients")).await;
    let monitors = monitors.unwrap_or_default();
    let mut found: Vec<_> = clients
        .unwrap_or_default()
        .iter()
        .filter(|c| c.mapped != Some(false))
        .filter_map(|c| {
            let m = monitors.iter().find(|m| m.id == c.monitor)?;
            let special = c.workspace.id == m.special_workspace.id && m.special_workspace.id != 0;
            if !special && c.workspace.id != m.active_workspace.id {
                return None;
            }
            // Over the others: a scratchpad, what fills the screen, what floats, what had the focus last.
            let depth = (!special, c.fullscreen == 0, !c.floating, c.focus_history_id.unwrap_or(i64::MAX));
            let area = [c.at[0] - m.x as f32, c.at[1] - m.y as f32, c.size[0], c.size[1]];
            Some((depth, (m.name.clone()?, area)))
        })
        .collect();
    found.sort_by_key(|(depth, _)| *depth);
    found.into_iter().map(|(_, area)| area).collect()
}

/// Presses a key in the focused app, with these modifiers and no other, whatever the hands hold.
pub async fn press(mods: &str, key: &str) -> bool {
    dispatch_one(&format!("hl.dsp.send_shortcut({{ mods = {}, key = {} }})", lua_quote(mods), lua_quote(key))).await
}

/// Brings a window forward, showing its scratchpad or leaving an open one.
pub fn focus_window(window: &Window) {
    let id = window.id.clone();
    let special = (window.scratchpad && !window.shown).then(|| window.workspace.strip_prefix("special:").unwrap_or("").to_string());
    let _ = slint::spawn_local(async move {
        if let Some(name) = special {
            dispatch_one(&format!("hl.dsp.workspace.toggle_special({})", lua_quote(&name))).await;
        }
        focus(&id).await;
    });
}

async fn focus(address: &str) -> bool {
    dispatch_one(&format!("hl.dsp.focus({{ window = {} }})", lua_quote(&format!("address:{address}")))).await
}

/// Focuses the most recent window of any of these app ids; false when none is open.
pub async fn focus_app(app_ids: &[String]) -> bool {
    focus_latest(|c| c.class.as_deref().is_some_and(|class| app_ids.iter().any(|w| w.eq_ignore_ascii_case(class)))).await
}

/// Focuses the most recent window of a process; false when it has none.
pub async fn focus_process(pid: u32) -> bool {
    focus_latest(|c| c.pid == Some(pid.into())).await
}

async fn focus_latest(wanted: impl Fn(&RawClient) -> bool) -> bool {
    if !available() {
        return false;
    }
    let clients = json::<Vec<RawClient>>("clients").await.unwrap_or_default();
    let window = clients.iter().filter(|c| wanted(c)).min_by_key(|c| c.focus_history_id.unwrap_or(i64::MAX));
    let Some(address) = window.and_then(|c| c.address.as_deref()) else { return false };
    focus(address).await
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

fn parse_monitor(m: &RawMonitor, names: &HashMap<i64, String>) -> Option<Monitor> {
    let name = m.name.clone()?;
    let current = (m.width > 0 && m.height > 0 && m.refresh_rate > 0.0).then_some((m.width, m.height, m.refresh_rate));
    let mut modes: Vec<_> = m.available_modes.iter().filter_map(|v| parse_mode(v)).chain(current).collect();
    modes.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(b.2.total_cmp(&a.2)));
    let mut keys: Vec<String> = modes.into_iter().map(mode_key).collect();
    keys.dedup();
    Some(Monitor {
        name,
        model: m.model.clone(),
        on: !m.disabled,
        focused: m.focused,
        width: m.width.max(1),
        height: m.height.max(1),
        mode: current.map_or_else(|| "preferred".into(), mode_key),
        modes: keys,
        scale: if m.scale > 0.0 { m.scale } else { 1.0 },
        transform: m.transform.clamp(0, 7),
        x: m.x,
        y: m.y,
        mirror_of: m.mirror_of.parse().ok().and_then(|id| names.get(&id).cloned()).unwrap_or_default(),
    })
}

fn parse_monitors(all: &[RawMonitor]) -> Vec<Monitor> {
    let names: HashMap<i64, String> = all.iter().filter_map(|m| Some((m.id?, m.name.clone()?))).collect();
    all.iter().filter_map(|m| parse_monitor(m, &names)).collect()
}

/// Every display, those turned off included; None when the compositor didn't answer. The one
/// Hyprland makes up when none is on isn't a display.
pub async fn monitors() -> Option<Vec<Monitor>> {
    let raw: Vec<RawMonitor> = json("monitors all").await?;
    Some(parse_monitors(&raw).into_iter().filter(|m| m.name != "FALLBACK").collect())
}

fn monitor_rule(m: &Monitor) -> String {
    let q = lua_quote;
    if !m.on {
        return format!("hl.monitor({{ output = {}, disabled = true }})", q(&m.name));
    }
    let position = if m.mirror_of.is_empty() { format!("{}x{}", m.x, m.y) } else { "0x0".into() };
    format!(
        "hl.monitor({{ output = {}, mode = {}, position = {}, scale = {}, transform = {}, mirror = {}, disabled = false }})",
        q(&m.name),
        q(&m.mode),
        q(&position),
        m.scale,
        m.transform,
        q(&m.mirror_of)
    )
}

/// Sets these displays as given, all at once, as they would overlap on the way; the others keep theirs.
pub async fn arrange(monitors: &[Monitor]) -> Result<(), String> {
    configure(&monitors.iter().map(monitor_rule).collect::<Vec<_>>().join(" ")).await
}

/// Turns every display's picture off or back on, leaving the arrangement alone.
pub fn set_displays_powered(on: bool) {
    if available() {
        let action = if on { "on" } else { "off" };
        dispatch(format!("hl.dsp.dpms({{ action = \"{action}\" }})"));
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

fn parse_devices(parsed: &RawDevices) -> Devices {
    let touchpads: Vec<String> = parsed.mice.iter().filter(|m| m.name.to_ascii_lowercase().contains("touchpad")).map(|m| m.name.clone()).collect();
    let Some(kb) = parsed.keyboards.iter().find(|k| k.main).or(parsed.keyboards.first()) else {
        return Devices { touchpads, ..Default::default() };
    };
    if kb.layout.trim().is_empty() {
        return Devices { touchpads, ..Default::default() };
    }
    let variants: Vec<&str> = kb.variant.split(',').map(str::trim).collect();
    let layouts: Vec<(String, String)> =
        kb.layout.split(',').map(str::trim).enumerate().map(|(i, layout)| (layout.to_string(), variants.get(i).copied().unwrap_or("").to_string())).collect();
    let active = usize::try_from(kb.active_layout_index).unwrap_or(0).min(layouts.len().saturating_sub(1));
    Devices { touchpads, active, active_name: kb.active_keymap.clone(), layouts }
}

/// The keyboard layouts and touchpads; None when the compositor didn't answer.
pub async fn devices() -> Option<Devices> {
    json::<RawDevices>("devices").await.map(|raw| parse_devices(&raw))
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
    configure(&format!("hl.device({{ name = {}, enabled = {on} }})", lua_quote(name))).await
}

// ── Session ──

/// Ends the session, closing apps gracefully where hyprshutdown is installed. None when the
/// compositor isn't there to end it.
pub async fn end_session() -> Option<Result<(), String>> {
    if !available() {
        return None;
    }
    if !launch::has_command("hyprshutdown") {
        return Some(if dispatch_one("hl.dsp.exit()").await { Ok(()) } else { Err(String::new()) });
    }
    let Ok(out) = command("hyprshutdown").stdout(Stdio::null()).output().await else { return Some(Err(String::new())) };
    Some(if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("").trim().to_string()) })
}

/// Follows the compositor for the shell: workspaces, and what `follow` follows.
pub fn start() {
    windows::publish("workspaces", |w| {
        crate::slint_set!(w.global::<crate::Workspaces>(),
            on_list => |m| {
                if !WORKSPACES_SHOWN.replace(true) {
                    workspaces_changed();
                }
                ModelRc::from(model(&m))
            },
            on_focus => |id| dispatch(format!("hl.dsp.focus({{ workspace = {id} }})")),
        );
    });
    if !available() {
        return;
    }
    TRACKS_WORKSPACES.set(true);
    // No loop runs a request by then.
    crate::platform::on_exit(|| {
        if let Some(mut stream) = socket(".socket.sock").and_then(|path| UnixStream::connect(path).ok()) {
            // It answers only one that waits.
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let _ = stream.write_all(format!("/eval {}", no_room()).as_bytes()).and_then(|()| stream.read(&mut [0; 64]));
        }
    });
    apply_room();
    keep_floating_still();
    listen();
}

/// Follows only the focused screen, displays and keyboard layouts, as a login prompt needs.
pub fn follow() {
    if !available() {
        return;
    }
    listen();
}

/// Reads the state each time it connects to the compositor's events, then follows them.
fn listen() {
    let Some(path) = socket(".socket2.sock") else { return };
    let _ = slint::spawn_local(async move {
        let mut retry = 1;
        loop {
            match Async::<UnixStream>::connect(&path).await {
                Ok(stream) => {
                    retry = 1;
                    if TRACKS_WORKSPACES.get() {
                        workspaces_changed();
                    } else if let Some(monitors) = json::<Vec<RawMonitor>>("monitors").await {
                        focus_from(&monitors);
                    }
                    let mut events = BufReader::new(stream);
                    let mut line = Vec::new();
                    while events.read_until(b'\n', &mut line).await.is_ok_and(|n| n > 0) {
                        on_event(&line);
                        line.clear();
                    }
                }
                Err(e) if retry == 1 => eprintln!("speshell: Hyprland events: {e}"),
                Err(_) => {}
            }
            async_io::Timer::after(Duration::from_secs(retry)).await;
            retry = (retry * 2).min(30);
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
        let raw: Vec<RawMonitor> = serde_json::from_str(
            r#"[{"id": 0, "name": "eDP-1", "width": 1920, "height": 1200, "refreshRate": 60.00200, "x": 0, "y": 0, "scale": 1.25,
                 "transform": 1, "disabled": false, "mirrorOf": "none", "availableModes": ["1920x1200@60.00Hz", "1280x800@59.81Hz"]},
                {"id": 1, "name": "DP-2", "width": 2560, "height": 1440, "refreshRate": 143.99800, "x": 960, "y": 0, "scale": 1.00,
                 "disabled": false, "mirrorOf": "0"},
                {"id": 2, "name": "HDMI-A-1", "width": 0, "height": 0, "refreshRate": 0, "x": 0, "y": 0, "scale": 1, "disabled": true}]"#,
        )
        .unwrap();
        let m = parse_monitors(&raw);
        assert_eq!(m.iter().map(|m| (m.name.as_str(), m.on)).collect::<Vec<_>>(), [("eDP-1", true), ("DP-2", true), ("HDMI-A-1", false)]);
        assert_eq!((m[0].mode.as_str(), m[0].scale, m[0].transform, m[1].x, m[2].mode.as_str()), ("1920x1200@60.00", 1.25, 1, 960, "preferred"));
        assert_eq!((m[0].modes.clone(), m[1].mode.as_str()), (vec!["1920x1200@60.00".to_string(), "1280x800@59.81".into()], "2560x1440@144.00"));
        assert_eq!((m[0].mirror_of.as_str(), m[1].mirror_of.as_str()), ("", "eDP-1"));
        assert!(serde_json::from_str::<Vec<RawMonitor>>("null").is_err());
    }

    #[test]
    fn reads_devices() {
        let raw: RawDevices = serde_json::from_str(r#"{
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
        assert!(parse_devices(&RawDevices::default()).layouts.is_empty());
    }
}
