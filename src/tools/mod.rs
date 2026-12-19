//! Capture and input tools (`screenshot`, `record`, `ocr`, `qr`, `color`) and dictation:
//! launcher actions, `msg tool` IPC, themed `slurp` selection and in-process toasts with
//! actions; and the chips beside the clock while one works or a screen is shared with an app.
//! Zero timers, children, or threads run at idle.

mod capture;
pub mod dictation;

use std::{
    cell::RefCell,
    fs,
    os::unix::process::ExitStatusExt,
    path::Path,
    rc::Rc,
    time::{Duration, SystemTime},
};

use async_process::Child;
use slint::{Color, ModelRc, SharedString, VecModel};

use crate::ActivityChipData;
use crate::bar::panels;
use crate::clock::timers::format_clock;
use crate::core::{self, Task, ipc, launch, paths, pipewire, windows};
use crate::{launcher::apps, notifications};

struct ToolSpec {
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    requires: &'static [&'static str],
    screen_mode: bool,
}

const CATALOG: &[ToolSpec] = &[
    ToolSpec { id: "dictate", label: "Dictation", icon: "dictation", requires: &["pw-record"], screen_mode: false },
    ToolSpec { id: "ocr", label: "Copy text", icon: "text-scan", requires: &["grim", "slurp", "tesseract"], screen_mode: false },
    ToolSpec { id: "screenshot", label: "Screenshot", icon: "screenshot", requires: &["grim", "slurp"], screen_mode: true },
    ToolSpec { id: "record", label: "Record", icon: "record", requires: &["wf-recorder", "slurp"], screen_mode: true },
    ToolSpec { id: "qr", label: "Scan code", icon: "qrcode", requires: &["grim", "slurp", "zbarimg"], screen_mode: false },
    ToolSpec { id: "color", label: "Pick color", icon: "color-picker", requires: &["hyprpicker"], screen_mode: false },
];

struct ActiveRecording {
    pid: libc::pid_t,
    started_at: SystemTime,
    _watch: Option<Task>,
}

#[derive(Default)]
struct State {
    recording: Option<ActiveRecording>,
    /// While a screen is shared: the apps watching it as PipeWire names them, and as people do.
    sharing: Option<(Vec<String>, String)>,
    /// The chips shown, each with when it appeared, and the ticker that counts their time.
    chips: Vec<(SystemTime, ActivityChipData)>,
    ticker: slint::Timer,
    launch_timer: slint::Timer,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static CHIPS: Rc<VecModel<ActivityChipData>> = Rc::new(VecModel::default());
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}
fn find_tool(id: &str) -> Option<&'static ToolSpec> {
    CATALOG.iter().find(|t| t.id == id)
}
fn is_installed(spec: &ToolSpec) -> bool {
    spec.requires.iter().all(|c| launch::has_command(c)) && (spec.id != "dictate" || dictation::missing_dependency().is_none())
}
fn basename(path: &str) -> &str {
    Path::new(path).file_name().and_then(|s| s.to_str()).unwrap_or(path)
}
fn selection_color(c: Color, alpha: f32) -> String {
    format!("#{:02x}{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue(), (alpha * 255.0).round() as u8)
}

fn preview(text: &str) -> String {
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.chars().count() <= 120 { compact } else { format!("{}…", compact.chars().take(120).collect::<String>()) }
}

fn toast_open(summary: &str, body: &str, target: &str) {
    if launch::has_command("xdg-open") {
        let target = target.to_string();
        notifications::toast(
            summary,
            body,
            &[("open", "Open")],
            Some(Rc::new(move |id| {
                if id == "open" {
                    launch::run("xdg-open", &["xdg-open".into(), target.clone()], None);
                }
            })),
        );
    } else {
        notifications::toast(summary, body, &[], None);
    }
}

// ── Bar chips & launcher rows ───────────────────────────────────────────────

/// Shows a chip beside the clock for each tool at work, timed from when it appeared.
fn publish_chips() {
    let now = SystemTime::now();
    let (recording, sharing) = with(|s| (s.recording.as_ref().map(|r| r.started_at), s.sharing.as_ref().map(|(_, names)| names.clone())));
    let chip = |id: &str, label: &str, icon: &str, tone: &str, busy, about: &[&str]| ActivityChipData {
        id: id.into(),
        label: label.into(),
        icon: icon.into(),
        tone: tone.into(),
        busy,
        tooltip: [label].iter().chain(about).filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ").into(),
        ..Default::default()
    };
    let mut chips = Vec::new();
    if let Some(started) = recording {
        chips.push((started, chip("record", "Recording", "screen-recording", "error", false, &["Click to stop and save"])));
    }
    if let Some(names) = sharing {
        chips.push((now, chip("share", "Sharing", "screen-share", "warning", false, &[&names])));
    }
    if let Some(d) = dictation::status() {
        let hint = if d.next.is_empty() { String::new() } else { format!("Click to {}, right-click to discard", d.next.to_lowercase()) };
        chips.push((now, chip("dictate", "Dictation", d.icon, "accent", d.busy, &[d.doing, &hint])));
    }
    let changed = with(|s| {
        for (started, chip) in &mut chips {
            if let Some((was, _)) = s.chips.iter().find(|(_, c)| c.id == chip.id) {
                *started = *was;
            }
        }
        s.chips != chips && {
            s.chips = chips;
            true
        }
    });
    if changed {
        tick_chips();
    }
}

/// Counts each chip's time, once a second while any shows.
fn tick_chips() {
    let now = SystemTime::now();
    let rows = with(|s| {
        if s.chips.is_empty() {
            s.ticker.stop();
        } else if !s.ticker.running() {
            s.ticker.start(slint::TimerMode::Repeated, Duration::from_secs(1), tick_chips);
        }
        let elapsed = |started: &SystemTime| format_clock(now.duration_since(*started).map_or(0, |d| d.as_secs())).into();
        s.chips.iter().map(|(started, chip)| ActivityChipData { elapsed: elapsed(started), ..chip.clone() }).collect()
    });
    CHIPS.with(|m| crate::components::sync_rows(m, rows));
}

/// A click on a chip does what the tool's key does; a right click discards a dictation.
fn chip_clicked(id: &str, right: bool) {
    let _ = match (id, right) {
        ("record", false) => run(id, "stop", false),
        ("dictate", false) => run(id, "", false),
        ("dictate", true) => run(id, "cancel", false),
        _ => Ok(()),
    };
}

#[derive(Default)]
pub(crate) struct ToolRow {
    pub id: &'static str,
    pub label: SharedString,
    pub primary_label: SharedString,
    pub icon: SharedString,
    pub active: bool,
    pub busy: bool,
    pub secondary_icon: SharedString,
    pub secondary_label: SharedString,
    pub mode: &'static str,
    pub secondary_mode: &'static str,
}

pub(crate) fn rows() -> Vec<ToolRow> {
    let recording = with(|s| s.recording.is_some());
    let dictating = dictation::status();
    CATALOG
        .iter()
        .filter(|s| is_installed(s))
        .map(|spec| match (spec.id, &dictating) {
            ("record", _) if recording => ToolRow { id: spec.id, icon: "record-stop".into(), active: true, mode: "stop", ..Default::default() },
            ("dictate", Some(d)) => ToolRow {
                id: spec.id,
                label: d.doing.into(),
                primary_label: d.next.into(),
                icon: d.icon.into(),
                active: true,
                busy: d.busy,
                secondary_icon: "close".into(),
                secondary_label: "Discard".into(),
                secondary_mode: "cancel",
                ..Default::default()
            },
            _ => ToolRow {
                id: spec.id,
                label: spec.label.into(),
                icon: spec.icon.into(),
                secondary_icon: if spec.screen_mode { "display" } else { "" }.into(),
                secondary_label: if spec.screen_mode { "Whole screen" } else { "" }.into(),
                secondary_mode: if spec.screen_mode { "screen" } else { "" },
                ..Default::default()
            },
        })
        .collect()
}

fn sync_all() {
    publish_chips();
    crate::launcher::tools_changed();
}

// ── Recording detection (survives Relaunch) ──────────────────────────────────

fn is_wf_recorder(pid: libc::pid_t) -> bool {
    pid > 0 && fs::read_to_string(format!("/proc/{pid}/comm")).ok().is_some_and(|c| c.trim() == "wf-recorder")
}

fn read_running_recorder_pid() -> Option<(libc::pid_t, SystemTime, Option<String>)> {
    let dir = paths::own_runtime_dir();
    let pid_path = dir.join("record.pid");
    let pid: libc::pid_t = fs::read_to_string(&pid_path).ok()?.trim().parse().ok()?;
    if !is_wf_recorder(pid) {
        return None;
    }
    let started_at = fs::metadata(&pid_path).and_then(|m| m.modified()).unwrap_or_else(|_| SystemTime::now());
    let file = fs::read_to_string(dir.join("record.file")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    Some((pid, started_at, file))
}

pub(super) fn track_recording(pid: libc::pid_t, started_at: SystemTime, file: Option<String>, child: Option<Child>) {
    if with(|s| s.recording.as_ref().is_some_and(|r| r.pid == pid)) {
        return;
    }
    let watch = Some(core::spawn(async move {
        let ok = match child {
            Some(mut c) => c.status().await.is_ok_and(|s| s.success() || s.signal() == Some(libc::SIGINT)),
            None => {
                core::exited(pid).await;
                true
            }
        };
        let dir = paths::own_runtime_dir();
        if fs::read_to_string(dir.join("record.pid")).ok().and_then(|s| s.trim().parse::<libc::pid_t>().ok()) == Some(pid) {
            let _ = fs::remove_file(dir.join("record.pid"));
            let _ = fs::remove_file(dir.join("record.file"));
        }
        if with(|s| {
            s.recording.as_ref().is_some_and(|r| r.pid == pid) && {
                s.recording = None;
                true
            }
        }) {
            sync_all();
            if let Some(path) = file {
                if ok && fs::metadata(&path).is_ok_and(|m| m.len() > 0) {
                    toast_open("Recording saved", basename(&path), &path);
                } else {
                    let log = fs::read_to_string(dir.join("record.log")).unwrap_or_default();
                    let last = log.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("Couldn't save the recording.");
                    notifications::toast("Recording failed", &preview(last), &[], None);
                }
            }
        }
    }));
    with(|s| s.recording = Some(ActiveRecording { pid, started_at, _watch: watch }));
    sync_all();
}

fn detect_recording() {
    let Some((pid, started_at, file)) = read_running_recorder_pid() else {
        if with(|s| {
            s.recording.as_ref().is_some_and(|r| !is_wf_recorder(r.pid)) && {
                s.recording = None;
                true
            }
        }) {
            sync_all();
        }
        return;
    };
    track_recording(pid, started_at, file, None);
}

fn stop_recording() -> bool {
    let pid = with(|s| s.recording.as_ref().map(|r| r.pid)).or_else(|| read_running_recorder_pid().map(|(p, ..)| p));
    if let Some(pid) = pid
        && is_wf_recorder(pid)
    {
        unsafe {
            libc::kill(pid, libc::SIGINT);
        }
        return true;
    }
    false
}

// ── Screen shares ───────────────────────────────────────────────────────────

/// The apps watching a screen or window shared through the portal, None while none is shared.
/// A share is a video source of its own, where a camera's belongs to a device.
fn screen_watchers(graph: &pipewire::Graph) -> Option<Vec<String>> {
    let shares: Vec<u32> = graph
        .iter()
        .filter(|(_, g)| g.kind == "Node" && g.get("media.class") == Some("Video/Source") && g.get("device.id").is_none())
        .map(|(&id, _)| id)
        .collect();
    if shares.is_empty() {
        return None;
    }
    let object = |g: &pipewire::Global, key| graph.get(&g.id(key)?);
    let mut watchers: Vec<String> = graph
        .values()
        .filter(|g| g.kind == "Link" && g.id("link.output.node").is_some_and(|id| shares.contains(&id)))
        .filter_map(|link| object(link, "link.input.node"))
        .filter_map(|node| node.get("application.name").or_else(|| object(node, "client.id")?.get("application.name")))
        .map(String::from)
        .collect();
    watchers.sort();
    watchers.dedup();
    Some(watchers)
}

fn follow_shares() {
    pipewire::follow(|graph| {
        let watchers = screen_watchers(graph);
        if with(|s| s.sharing.as_ref().map(|(raw, _)| raw) == watchers.as_ref()) {
            return;
        }
        let named = watchers.map(|raw| {
            let mut names: Vec<String> = raw.iter().map(|app| apps::entry_for(app).map_or_else(|| app.clone(), |entry| entry.name)).collect();
            names.sort();
            names.dedup();
            (raw, names.join(", "))
        });
        with(|s| s.sharing = named);
        publish_chips();
    });
}

// ── Dispatch & IPC ───────────────────────────────────────────────────────────

fn valid_mode(id: &str, mode: &str) -> bool {
    match id {
        "screenshot" => matches!(mode, "" | "region" | "screen"),
        "record" => matches!(mode, "" | "region" | "screen" | "stop"),
        "dictate" => matches!(mode, "" | "cancel"),
        _ => mode.is_empty(),
    }
}

pub fn run(id: &str, mode: &str, close_panels: bool) -> Result<(), String> {
    let Some(spec) = find_tool(id) else {
        return Err(format!("no tool {id} (see speshell tool list)"));
    };
    if !valid_mode(id, mode) {
        return Err(format!("invalid mode for {id}: {mode}"));
    }
    if !is_installed(spec) && !(id == "dictate" && dictation::status().is_some()) {
        let mut missing: Vec<&str> = spec.requires.iter().copied().filter(|c| !launch::has_command(c)).collect();
        if id == "dictate" {
            missing.extend(dictation::missing_dependency());
        }
        notifications::notice(
            &format!("tool-{id}"),
            &format!("{} unavailable", spec.label),
            &format!("Install {} to use it.", missing.join(", ")),
            true,
            false,
        );
        return Err(format!("{id} is not installed (see speshell tool list)"));
    }
    let mode_owned = mode.to_string();
    let exec = move || match spec.id {
        "dictate" if mode_owned == "cancel" => dictation::cancel(),
        "dictate" => dictation::toggle(),
        "record" if stop_recording() || mode_owned == "stop" => {}
        other => {
            let _ = slint::spawn_local(async move {
                if let Err(error) = capture::run(other, &mode_owned).await {
                    notifications::toast(&format!("{} failed", spec.label), &error.to_string(), &[], None);
                }
            });
        }
    };
    let stopping_record = spec.id == "record" && (mode == "stop" || with(|s| s.recording.is_some()));
    if (close_panels || spec.id == "dictate") && !panels::showing().is_empty() {
        panels::close();
        if stopping_record {
            exec();
        } else {
            let mut exec = Some(exec);
            with(|s| {
                s.launch_timer.start(slint::TimerMode::SingleShot, Duration::from_millis(180), move || {
                    if let Some(f) = exec.take() {
                        f();
                    }
                })
            });
        }
    } else {
        exec();
    }
    Ok(())
}

fn handle_ipc(args: &str) -> String {
    let mut parts = args.split_whitespace();
    match (parts.next(), parts.next()) {
        (None | Some("list"), None) => CATALOG.iter().filter(|s| is_installed(s)).map(|s| format!("{}\t{}", s.id, s.label)).collect::<Vec<_>>().join("\n"),
        (Some("list"), Some(extra)) => format!("error: unexpected argument for tool list: {extra}"),
        (Some(name), mode) => match run(name, mode.unwrap_or(""), false) {
            Ok(()) => "ok".into(),
            Err(e) => format!("error: {e}"),
        },
        (None, Some(_)) => unreachable!(),
    }
}

pub fn start() {
    let chips = CHIPS.with(Rc::clone);
    windows::publish("activity", move |w| {
        crate::slint_set!(w.global::<crate::Activity>(), set_chips => ModelRc::from(chips.clone()), on_act => |id, right| chip_clicked(&id, right));
    });
    dictation::on_change(sync_all);
    dictation::start();
    ipc::register("tool", "[list|NAME [MODE]]", handle_ipc);
    detect_recording();
    follow_shares();
    sync_all();
}
