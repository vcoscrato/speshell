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
use slint::{Color, Model, ModelRc, VecModel};

use crate::bar::panels;
use crate::clock::timers::format_clock;
use crate::core::{self, Task, ipc, launch, paths, pipewire, windows};
use crate::{ActivityChipData, ActivityKind, Tone, launcher::apps, notifications};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Dictate,
    Ocr,
    Screenshot,
    Record,
    Qr,
    Color,
}

/// How a tool is run.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Its usual way: an area of the screen, a pixel, or the next step of a dictation.
    Usual,
    Screen,
    Stop,
    Cancel,
}

struct ToolSpec {
    /// Its name in `msg tool`.
    id: &'static str,
    /// Its short name, for toasts and the list of `msg tool`.
    label: &'static str,
    icon: &'static str,
    requires: &'static [&'static str],
    screen_mode: bool,
    /// The launcher's row: its title, what it does, what Enter does and more words that find it.
    title: &'static str,
    about: &'static str,
    primary: &'static str,
    keywords: &'static str,
}

impl Tool {
    const ALL: [Tool; 6] = [Tool::Dictate, Tool::Ocr, Tool::Screenshot, Tool::Record, Tool::Qr, Tool::Color];

    fn named(id: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.spec().id == id)
    }

    /// The mode of that name, if this tool has it.
    fn mode(self, name: &str) -> Option<Mode> {
        match (self, name) {
            (_, "") | (Tool::Screenshot | Tool::Record, "region") => Some(Mode::Usual),
            (Tool::Screenshot | Tool::Record, "screen") => Some(Mode::Screen),
            (Tool::Record, "stop") => Some(Mode::Stop),
            (Tool::Dictate, "cancel") => Some(Mode::Cancel),
            _ => None,
        }
    }

    fn installed(self) -> bool {
        self.missing().is_empty()
    }

    /// What has to be installed for it.
    fn missing(self) -> Vec<&'static str> {
        let own = if self == Tool::Dictate { dictation::missing_dependency() } else { None };
        self.spec().requires.iter().copied().filter(|c| !launch::has_command(c)).chain(own).collect()
    }

    const fn spec(self) -> ToolSpec {
        match self {
            Tool::Dictate => ToolSpec {
                id: "dictate",
                label: "Dictation",
                icon: "dictation",
                requires: &["pw-record"],
                screen_mode: false,
                title: "Dictation",
                about: "Speak, then type the transcript into the focused app.",
                primary: "Start dictation",
                keywords: "dictate voice speech stop",
            },
            Tool::Ocr => ToolSpec {
                id: "ocr",
                label: "Copy text",
                icon: "text-scan",
                requires: &["grim", "slurp", "tesseract"],
                screen_mode: false,
                title: "Copy text from screen",
                about: "Select an area to read its text into the clipboard.",
                primary: "Select area",
                keywords: "ocr recognize scan",
            },
            Tool::Screenshot => ToolSpec {
                id: "screenshot",
                label: "Screenshot",
                icon: "screenshot",
                requires: &["grim", "slurp"],
                screen_mode: true,
                title: "Screenshot",
                about: "Save to Pictures and copy to the clipboard.",
                primary: "Select area",
                keywords: "capture print screen snapshot snip",
            },
            Tool::Record => ToolSpec {
                id: "record",
                label: "Record",
                icon: "record",
                requires: &["wf-recorder", "slurp"],
                screen_mode: true,
                title: "Record screen",
                about: "Record video with sound and save it to Videos.",
                primary: "Select area",
                keywords: "capture video recording screencast stop",
            },
            Tool::Qr => ToolSpec {
                id: "qr",
                label: "Scan code",
                icon: "qrcode",
                requires: &["grim", "slurp", "zbarimg"],
                screen_mode: false,
                title: "Scan code",
                about: "Select a QR code or barcode to copy its contents.",
                primary: "Select area",
                keywords: "qr barcode scan",
            },
            Tool::Color => ToolSpec {
                id: "color",
                label: "Pick color",
                icon: "color-picker",
                requires: &["hyprpicker"],
                screen_mode: false,
                title: "Pick screen color",
                about: "Copy a pixel’s color to the clipboard.",
                primary: "Pick color",
                keywords: "eyedropper colour hex",
            },
        }
    }
}

/// How long a window of the shell takes to be off the screen once it closes.
pub(crate) const UNMAPPED: Duration = Duration::from_millis(180);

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
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static CHIPS: Rc<VecModel<ActivityChipData>> = Rc::new(VecModel::default());
    static LASTING: Rc<VecModel<ActivityChipData>> = Rc::new(VecModel::default());
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn basename(path: &str) -> &str {
    Path::new(path).file_name().and_then(|s| s.to_str()).unwrap_or(path)
}
fn selection_color(c: Color, alpha: f32) -> String {
    format!("#{:02x}{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue(), (alpha * 255.0).round() as u8)
}

pub(crate) fn preview(text: &str) -> String {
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
                    launch::open(&target);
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
    let chip = |kind, label: &str, icon: &str, tone, busy, about: &[&str]| ActivityChipData {
        kind,
        label: label.into(),
        icon: icon.into(),
        tone,
        busy,
        tooltip: [label].iter().chain(about).filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ").into(),
        ..Default::default()
    };
    let mut chips = Vec::new();
    if let Some(started) = recording {
        chips.push((started, chip(ActivityKind::Recording, "Recording", "record", Tone::Error, false, &["Click to stop and save"])));
    }
    if let Some(names) = sharing {
        chips.push((now, chip(ActivityKind::Sharing, "Sharing", "screen-share", Tone::Warning, false, &[&names])));
    }
    if let Some(d) = dictation::status() {
        let hint = if d.next.is_empty() { String::new() } else { format!("Click to {}, right-click to discard", d.next.to_lowercase()) };
        chips.push((now, chip(ActivityKind::Dictation, "Dictation", d.icon, Tone::Neutral, d.busy, &[d.doing, &hint])));
    }
    let changed = with(|s| {
        for (started, chip) in &mut chips {
            if let Some((was, _)) = s.chips.iter().find(|(_, c)| c.kind == chip.kind) {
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
        s.chips.iter().map(|(started, chip)| ActivityChipData { elapsed: elapsed(started), ..chip.clone() }).collect::<Vec<_>>()
    });
    if CHIPS.with(|m| m.row_count()) > rows.len() {
        // It may name the one that goes.
        crate::bar::tooltip::hide();
    }
    LASTING.with(|m| crate::components::sync_rows(m, rows.iter().filter(|c| c.kind != ActivityKind::Dictation).cloned().collect()));
    CHIPS.with(|m| crate::components::sync_rows(m, rows));
}

/// A click on a chip does what the tool's key does; a right click discards a dictation.
fn chip_clicked(kind: ActivityKind, right: bool) {
    let _ = match (kind, right) {
        (ActivityKind::Recording, false) => run(Tool::Record, Mode::Stop, false),
        (ActivityKind::Dictation, false) => run(Tool::Dictate, Mode::Usual, false),
        (ActivityKind::Dictation, true) => run(Tool::Dictate, Mode::Cancel, false),
        (ActivityKind::Recording, true) | (ActivityKind::Sharing, _) => Ok(()),
    };
}

/// A tool as the launcher shows it now.
pub(crate) struct ToolRow {
    pub tool: Tool,
    pub id: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    pub icon: &'static str,
    pub primary: &'static str,
    pub secondary_icon: &'static str,
    pub secondary_label: &'static str,
    pub mode: Mode,
    pub secondary_mode: Option<Mode>,
    pub busy: bool,
    pub keywords: &'static str,
}

pub(crate) fn rows() -> Vec<ToolRow> {
    let recording = with(|s| s.recording.is_some());
    let dictating = dictation::status();
    Tool::ALL
        .into_iter()
        .filter(|t| t.installed())
        .map(|tool| {
            let spec = tool.spec();
            let row = ToolRow {
                tool,
                id: spec.id,
                title: spec.title,
                about: spec.about,
                icon: spec.icon,
                primary: spec.primary,
                keywords: spec.keywords,
                secondary_icon: "",
                secondary_label: "",
                mode: Mode::Usual,
                secondary_mode: None,
                busy: false,
            };
            match (tool, &dictating) {
                (Tool::Record, _) if recording => ToolRow {
                    title: "Stop recording",
                    about: "Save the screen recording to Videos.",
                    icon: "record-stop",
                    primary: "Stop and save",
                    mode: Mode::Stop,
                    ..row
                },
                (Tool::Dictate, Some(d)) => ToolRow {
                    about: d.doing,
                    icon: d.icon,
                    primary: if d.busy { "Working…" } else { d.next },
                    secondary_icon: "close",
                    secondary_label: "Discard",
                    secondary_mode: Some(Mode::Cancel),
                    busy: d.busy,
                    ..row
                },
                _ if spec.screen_mode => ToolRow { secondary_icon: "display", secondary_label: "Entire screen", secondary_mode: Some(Mode::Screen), ..row },
                _ => row,
            }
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
        with(|s| s.sharing = watchers.clone().map(|raw| (raw, String::new())));
        publish_chips();
        let Some(raw) = watchers.filter(|raw| !raw.is_empty()) else { return };
        let _ = slint::spawn_local(async move {
            let apps = apps::current().await;
            let mut names: Vec<&str> = raw.iter().map(|app| apps::match_entry(&apps, app).map_or(app.as_str(), |i| &apps[i].name)).collect();
            names.sort_unstable();
            names.dedup();
            let named = with(|s| s.sharing.as_mut().filter(|(watching, _)| *watching == raw).map(|(_, shown)| *shown = names.join(", ")));
            if named.is_some() {
                publish_chips();
            }
        });
    });
}

// ── Dispatch & IPC ───────────────────────────────────────────────────────────

pub fn run(tool: Tool, mode: Mode, close_panels: bool) -> Result<(), String> {
    let spec = tool.spec();
    let missing = tool.missing();
    if !missing.is_empty() && !(tool == Tool::Dictate && dictation::status().is_some()) {
        notifications::notice(
            &format!("tool-{}", spec.id),
            &format!("{} unavailable", spec.label),
            &format!("Install {} to use it.", missing.join(", ")),
            true,
            false,
        );
        return Err(format!("{} is not installed (see speshell tool list)", spec.id));
    }
    let stopping = tool == Tool::Record && (mode == Mode::Stop || with(|s| s.recording.is_some()));
    let exec = move || match tool {
        Tool::Dictate if mode == Mode::Cancel => dictation::cancel(),
        Tool::Dictate => dictation::toggle(),
        Tool::Record if stop_recording() || mode == Mode::Stop => {}
        _ => {
            let _ = slint::spawn_local(async move {
                if let Err(error) = capture::run(tool, mode == Mode::Screen).await {
                    notifications::toast(&format!("{} failed", spec.label), &error.to_string(), &[], None);
                }
            });
        }
    };
    let covered = (close_panels || tool == Tool::Dictate) && panels::is_open();
    if covered {
        panels::close();
    }
    // The panel is to be off the screen before a capture of it.
    if covered && tool != Tool::Dictate && !stopping {
        slint::Timer::single_shot(UNMAPPED, exec)
    } else {
        exec()
    }
    Ok(())
}

fn handle_ipc(args: &str) -> Option<String> {
    let (name, mode) = args.split_once(' ').unwrap_or((args, ""));
    if matches!(name, "" | "list") {
        let installed = Tool::ALL.into_iter().filter(|t| t.installed()).map(Tool::spec);
        return Some(installed.map(|s| format!("{}\t{}", s.id, s.label)).collect::<Vec<_>>().join("\n"));
    }
    let asked = Tool::named(name).ok_or_else(|| format!("no tool {name} (see speshell tool list)"));
    let asked = asked.and_then(|tool| Ok((tool, tool.mode(mode).ok_or_else(|| format!("invalid mode for {name}: {mode}"))?)));
    Some(asked.and_then(|(tool, mode)| run(tool, mode, false)).map_or_else(|e| format!("error: {e}"), |()| "ok".into()))
}

pub const COMMAND: ipc::Command = ipc::Command::new("tool", "[list | NAME [MODE]]", handle_ipc).public("");

pub fn start() {
    let (chips, lasting) = (CHIPS.with(Rc::clone), LASTING.with(Rc::clone));
    windows::publish("activity", move |w| {
        crate::slint_set!(
            w.global::<crate::Activity>(),
            set_chips => ModelRc::from(chips.clone()), set_lasting => ModelRc::from(lasting.clone()), on_act => chip_clicked,
        );
    });
    dictation::on_change(sync_all);
    dictation::start();
    if let Some((pid, started_at, file)) = read_running_recorder_pid() {
        track_recording(pid, started_at, file, None);
    }
    follow_shares();
    sync_all();
}
