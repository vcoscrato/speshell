//! Capture and input tools (`screenshot`, `record`, `ocr`, `qr`, `color`) and dictation:
//! the Tools panel, `msg tool` IPC, activity chips in the bar, themed `slurp` selection,
//! and in-process toasts with actions. Zero timers, children, or threads run at idle.

pub mod dictation;

use std::{
    cell::RefCell,
    fs,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    rc::Rc,
    time::{Duration, SystemTime},
};

use async_process::{Child, ChildStdout};
use futures_lite::{AsyncBufReadExt, AsyncReadExt, io::BufReader};
use slint::{Color, ModelRc, VecModel};

use crate::ToolRow;
use crate::bar::activity::{self, ActivityAction, ActivityEntry};
use crate::bar::panels;
use crate::core::{self, Task, hyprland, ipc, launch, paths, settings, windows};
use crate::{notifications, platform, themes};

struct ToolSpec {
    id: &'static str,
    label: &'static str,
    detail: &'static str,
    icon: &'static str,
    requires: &'static [&'static str],
    screen_mode: bool,
}

const CATALOG: &[ToolSpec] = &[
    ToolSpec { id: "dictate", label: "Dictation", detail: "Speak, then type it out", icon: "dictation", requires: &["pw-record", "wtype"], screen_mode: false },
    ToolSpec {
        id: "ocr",
        label: "Copy text",
        detail: "Read the text in an area",
        icon: "text-scan",
        requires: &["grim", "slurp", "tesseract", "wl-copy"],
        screen_mode: false,
    },
    ToolSpec {
        id: "screenshot",
        label: "Screenshot",
        detail: "Save and copy an area",
        icon: "screenshot",
        requires: &["grim", "slurp", "wl-copy"],
        screen_mode: true,
    },
    ToolSpec { id: "record", label: "Record", detail: "Record an area with sound", icon: "record", requires: &["wf-recorder", "slurp"], screen_mode: true },
    ToolSpec {
        id: "qr",
        label: "Scan code",
        detail: "Copy a QR code or barcode",
        icon: "qrcode",
        requires: &["grim", "slurp", "zbarimg", "wl-copy"],
        screen_mode: false,
    },
    ToolSpec {
        id: "color",
        label: "Pick color",
        detail: "Copy a pixel's color",
        icon: "color-picker",
        requires: &["hyprpicker", "wl-copy"],
        screen_mode: false,
    },
];

struct ActiveRecording {
    pid: libc::pid_t,
    started_at: SystemTime,
    _watch: Option<Task>,
}

#[derive(Default)]
struct State {
    recording: Option<ActiveRecording>,
    panel_open: bool,
    panel_timer: slint::Timer,
    launch_timer: slint::Timer,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static ITEMS: Rc<VecModel<ToolRow>> = Rc::new(VecModel::default());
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

fn format_clock(s: u64) -> String {
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn preview(text: &str) -> String {
    let compact: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.chars().count() <= 120 { compact } else { format!("{}…", compact.chars().take(120).collect::<String>()) }
}

fn focused_output() -> String {
    let s = hyprland::focused_monitor();
    if !s.is_empty() { s } else { platform::outputs().into_iter().next().map_or_default(|o| o.0) }
}

/// Tool `script`, what it prints piped back, awaited on the loop.
fn build_command(script: &Path, mode: &str, detach_session: bool) -> async_process::Command {
    let palette = &themes::active().palette;
    let (crust, accent) = (palette.get("crust"), palette.get("accent"));
    let mut cmd = Command::new(script);
    if !mode.is_empty() {
        cmd.arg(mode);
    }
    if let Some(env) = launch::start_env() {
        cmd.env_clear().envs(env.iter().cloned());
    }
    cmd.envs([
        ("SPESHELL_OUTPUT", focused_output()),
        ("SPESHELL_SELECT_SHADE", selection_color(crust, 0.45)),
        ("SPESHELL_SELECT_BORDER", selection_color(accent, 1.0)),
        ("SPESHELL_SELECT_FILL", selection_color(accent, 0.12)),
        ("SPESHELL_SELECT_BOXES", selection_color(accent, 0.20)),
        ("SPESHELL_OCR_LANGUAGES", settings::get().tools.ocr_languages.clone()),
    ]);
    if detach_session {
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    let mut cmd = core::adopt(cmd);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    cmd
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

fn parse_result(raw: &str) -> (&str, &str) {
    raw.split_once('\n').map_or((raw.trim(), ""), |(t, r)| (t.trim(), r))
}

// ── Activity & panel rows ────────────────────────────────────────────────────

fn publish_activities() {
    let mut list = Vec::new();
    if let Some(started_at) = with(|s| s.recording.as_ref().map(|r| r.started_at)) {
        list.push(ActivityEntry {
            id: "screen-recording".into(),
            state: "active".into(),
            label: "Recording".into(),
            detail: String::new(),
            icon_name: "screen-recording".into(),
            tone: "error".into(),
            actions: vec![ActivityAction { id: "stop".into(), label: "Stop and save".into() }],
            started_at,
        });
    }
    if let Some(dict) = dictation::activity() {
        list.push(dict);
    }
    activity::set_tools(list);
}

fn publish_panel() {
    let now = SystemTime::now();
    let rec_secs = with(|s| s.recording.as_ref().map(|r| now.duration_since(r.started_at).map_or(0, |d| d.as_secs())));
    let (dict_act, dict_detail) = (dictation::activity(), dictation::panel_detail());
    let rows: Vec<ToolRow> = CATALOG
        .iter()
        .filter(|s| is_installed(s))
        .map(|spec| {
            if spec.id == "record"
                && let Some(secs) = rec_secs
            {
                return ToolRow {
                    id: spec.id.into(),
                    label: format!("Recording · {}", format_clock(secs)).into(),
                    detail: "Click to stop and save".into(),
                    icon: "record-stop".into(),
                    tone: "error".into(),
                    active: true,
                    busy: false,
                    secondary_icon: "".into(),
                    secondary_label: "".into(),
                    mode: "stop".into(),
                    secondary_mode: "".into(),
                };
            }
            if spec.id == "dictate"
                && let Some(act) = &dict_act
            {
                return ToolRow {
                    id: spec.id.into(),
                    label: act.detail.as_str().into(),
                    detail: dict_detail.into(),
                    icon: act.icon_name.as_str().into(),
                    tone: "accent".into(),
                    active: true,
                    busy: act.state == "busy",
                    secondary_icon: "close".into(),
                    secondary_label: "Discard".into(),
                    mode: "".into(),
                    secondary_mode: "cancel".into(),
                };
            }
            ToolRow {
                id: spec.id.into(),
                label: spec.label.into(),
                detail: spec.detail.into(),
                icon: spec.icon.into(),
                tone: "accent".into(),
                active: false,
                busy: false,
                secondary_icon: if spec.screen_mode { "display" } else { "" }.into(),
                secondary_label: if spec.screen_mode { "Whole screen" } else { "" }.into(),
                mode: "".into(),
                secondary_mode: if spec.screen_mode { "screen" } else { "" }.into(),
            }
        })
        .collect();
    ITEMS.with(|m| m.set_vec(rows));
    sync_panel_timer();
}

fn sync_panel_timer() {
    with(|s| {
        if s.panel_open && s.recording.is_some() {
            if !s.panel_timer.running() {
                s.panel_timer.start(slint::TimerMode::Repeated, Duration::from_secs(1), publish_panel);
            }
        } else {
            s.panel_timer.stop();
        }
    });
}

fn sync_all() {
    publish_activities();
    publish_panel();
}

// ── Recording detection (survives Relaunch) ──────────────────────────────────

fn record_runtime_dir() -> PathBuf {
    paths::own_runtime_dir()
}

fn is_wf_recorder(pid: libc::pid_t) -> bool {
    pid > 0 && fs::read_to_string(format!("/proc/{pid}/comm")).ok().is_some_and(|c| c.trim() == "wf-recorder")
}

fn read_running_recorder_pid() -> Option<(libc::pid_t, SystemTime, Option<String>)> {
    let dir = record_runtime_dir();
    let pid_path = dir.join("record.pid");
    let pid: libc::pid_t = fs::read_to_string(&pid_path).ok()?.trim().parse().ok()?;
    if !is_wf_recorder(pid) {
        return None;
    }
    let started_at = fs::metadata(&pid_path).and_then(|m| m.modified()).unwrap_or_else(|_| SystemTime::now());
    let file = fs::read_to_string(dir.join("record.file")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    Some((pid, started_at, file))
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
    if with(|s| s.recording.as_ref().is_some_and(|r| r.pid == pid)) {
        return;
    }
    let watch = Some(core::spawn(async move {
        core::exited(pid).await;
        if with(|s| {
            s.recording.as_ref().is_some_and(|r| r.pid == pid) && {
                s.recording = None;
                true
            }
        }) {
            sync_all();
            if let Some(path) = file {
                if fs::metadata(&path).is_ok_and(|m| m.len() > 0) {
                    toast_open("Recording saved", basename(&path), &path);
                } else {
                    let log = fs::read_to_string(record_runtime_dir().join("record.log")).unwrap_or_default();
                    let last = log.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("Couldn't save the recording.");
                    notifications::toast("Recording failed", &preview(last), &[], None);
                }
            }
        }
    }));
    with(|s| s.recording = Some(ActiveRecording { pid, started_at, _watch: watch }));
    sync_all();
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

// ── Running capture scripts ──────────────────────────────────────────────────

fn run_oneshot(id: &'static str, mode: String) {
    let Ok(mut child) = build_command(&paths::tool_script(id), &mode, false).spawn() else {
        return notifications::toast(&format!("{id} failed"), "Couldn't run the tool script.", &[], None);
    };
    let Some(mut stdout) = child.stdout.take() else { return };
    let _ = slint::spawn_local(async move {
        let mut out = String::new();
        let _ = stdout.read_to_string(&mut out).await;
        let ok = child.status().await.is_ok_and(|s| s.success());
        handle_oneshot_output(id, ok, &out);
    });
}

fn handle_oneshot_output(id: &str, ok: bool, out: &str) {
    let (tag, rest) = parse_result(out);
    if tag.is_empty() && ok {
        return;
    }
    match (id, tag) {
        ("screenshot", "ok") => {
            let file = rest.trim().to_string();
            let saved = format!("Saved as {}", basename(&file));
            if launch::has_command("swappy") {
                let target = file.clone();
                notifications::toast(
                    "Screenshot copied",
                    &saved,
                    &[("edit", "Annotate")],
                    Some(Rc::new(move |act| {
                        if act == "edit" {
                            launch::run("swappy", &["swappy".into(), "-f".into(), target.clone(), "-o".into(), target.clone()], None);
                        }
                    })),
                );
            } else {
                toast_open("Screenshot copied", &saved, &file);
            }
        }
        ("screenshot", _) => {
            notifications::toast("Screenshot failed", if rest.trim().is_empty() { "Couldn't capture the screen." } else { rest.trim() }, &[], None)
        }
        ("ocr", "ok") => notifications::toast("Text copied", &preview(rest), &[], None),
        ("ocr", "empty") => notifications::toast("No text found", "Try a larger area or sharper text.", &[], None),
        ("ocr", _) => notifications::toast("Couldn't read the text", &preview(rest), &[], None),
        ("qr", "ok") => {
            let text = rest.trim();
            if text.starts_with("http://") || text.starts_with("https://") {
                toast_open("Link copied", &preview(text), text);
            } else {
                notifications::toast("Code copied", &preview(text), &[], None);
            }
        }
        ("qr", "empty") => notifications::toast("No code found", "Drag around the whole QR code or barcode.", &[], None),
        ("color", "ok") => notifications::toast("Color copied", rest.trim(), &[], None),
        _ => {}
    }
}

fn run_record(mode: String) {
    if stop_recording() || mode == "stop" {
        return;
    }
    let Ok(mut child) = build_command(&paths::tool_script("record"), &mode, true).spawn() else {
        return notifications::toast("Recording failed", "Couldn't run record.sh.", &[], None);
    };
    let Some(stdout) = child.stdout.take() else { return };
    let _ = slint::spawn_local(run_record_reader(child, stdout));
}

async fn run_record_reader(mut child: Child, stdout: ChildStdout) {
    let (mut reader, mut line, mut started_pid, mut rest) = (BufReader::new(stdout), String::new(), None, String::new());
    while let Ok(n) = reader.read_line(&mut line).await {
        if n == 0 {
            break;
        }
        if started_pid.is_none()
            && let Some(info) = line.strip_prefix("started\t")
        {
            if let Some(pid) = info.split('\t').next().and_then(|p| p.trim().parse::<libc::pid_t>().ok()) {
                started_pid = Some(pid);
                with(|s| s.recording = Some(ActiveRecording { pid, started_at: SystemTime::now(), _watch: None }));
                sync_all();
            }
            line.clear();
            continue;
        }
        rest.push_str(&line);
        line.clear();
    }
    let _ = child.status().await;
    if let Some(pid) = started_pid
        && with(|s| {
            s.recording.as_ref().is_some_and(|r| r.pid == pid) && {
                s.recording = None;
                true
            }
        })
    {
        sync_all();
    }
    match parse_result(&rest) {
        ("ok", payload) if !payload.trim().is_empty() => toast_open("Recording saved", basename(payload.trim()), payload.trim()),
        ("err", payload) => notifications::toast("Recording failed", &preview(payload), &[], None),
        _ => {}
    }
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
    if !is_installed(spec) && !(id == "dictate" && dictation::activity().is_some()) {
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
        "dictate" => {
            if mode_owned == "cancel" {
                dictation::cancel();
            } else {
                dictation::toggle(!close_panels);
            }
        }
        "record" => run_record(mode_owned),
        other => run_oneshot(other, mode_owned),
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
    let items = ITEMS.with(Rc::clone);
    windows::publish("tools", move |w| {
        let items = items.clone();
        let g = w.global::<crate::Tools>();
        g.set_items(ModelRc::from(items));
        g.on_new_timer(crate::clock::timers::create_and_open);
        g.on_run(|id, mode| {
            let _ = run(&id, &mode, true);
        });
    });
    dictation::on_change(sync_all);
    dictation::start();
    activity::on_action(|activity_id, action_id| match (activity_id, action_id) {
        ("screen-recording", "stop") => {
            let _ = run("record", "stop", false);
        }
        ("dictation", "finish") => dictation::stop(),
        ("dictation", "type") => dictation::type_out(false),
        ("dictation", "cancel") => dictation::cancel(),
        _ => {}
    });
    activity::on_refresh(detect_recording);
    panels::register("tools", |shown| {
        with(|s| s.panel_open = shown);
        if shown {
            detect_recording();
            publish_panel();
        } else {
            sync_panel_timer();
        }
    });
    ipc::register("tool", "[list|NAME [MODE]]", handle_ipc);
    detect_recording();
    sync_all();
}
