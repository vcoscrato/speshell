//! Capture and input tools (`screenshot`, `record`, `clip`, `ocr`, `qr`, `color`) and dictation:
//! launcher actions, `msg tool` IPC, picking from a still of the screens and in-process toasts with
//! actions; and the chips beside the clock while one works or a screen is shared with an app (activity.rs).
//! Zero timers, children, or threads run at idle.

pub mod activity;
mod annotate;
mod capture;
pub mod dictation;
mod pipewire;
pub mod recorder;
mod select;

use std::{path::Path, time::Duration};

use crate::bar::panels;
use crate::core::{ipc, launch};
use crate::notifications;
use crate::platform::{self, LockEvent};
use recorder::Take;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Dictate,
    Ocr,
    Screenshot,
    Record,
    Clip,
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

pub(crate) struct ToolSpec {
    /// Its name in `msg tool`.
    pub id: &'static str,
    /// Its short name, for toasts and the list of `msg tool`.
    label: &'static str,
    icon: &'static str,
    requires: &'static [&'static str],
    /// The launcher's row: its title, what it does, what Enter does and more words that find it.
    title: &'static str,
    about: &'static str,
    primary: &'static str,
    pub keywords: &'static str,
}

impl Tool {
    const ALL: [Tool; 7] = [Tool::Dictate, Tool::Ocr, Tool::Screenshot, Tool::Record, Tool::Clip, Tool::Qr, Tool::Color];

    fn named(id: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.spec().id == id)
    }

    /// The mode of that name, if this tool has it.
    fn mode(self, name: &str) -> Option<Mode> {
        match (self, name) {
            (_, "") | (Tool::Screenshot | Tool::Record, "region") => Some(Mode::Usual),
            (Tool::Screenshot | Tool::Record, "screen") => Some(Mode::Screen),
            (Tool::Record | Tool::Clip, "stop") => Some(Mode::Stop),
            (Tool::Dictate, "cancel") => Some(Mode::Cancel),
            _ => None,
        }
    }

    /// Whether it can take a whole screen, rather than an area of one.
    fn takes_screen(self) -> bool {
        self.mode("screen").is_some()
    }

    fn available(self) -> bool {
        self.missing().is_empty() && (!matches!(self, Tool::Record | Tool::Clip) || platform::film_supported())
    }

    /// What has to be installed for it.
    fn missing(self) -> Vec<&'static str> {
        self.spec().requires.iter().copied().filter(|c| !launch::has_command(c)).collect()
    }

    fn spec(self) -> &'static ToolSpec {
        match self {
            Tool::Dictate => &ToolSpec {
                id: "dictate",
                label: "Dictation",
                icon: "dictation",
                requires: &["pw-record"],
                title: "Dictation",
                about: "Speak, then type the transcript into the focused app.",
                primary: "Start dictation",
                keywords: "dictate voice speech stop",
            },
            Tool::Ocr => &ToolSpec {
                id: "ocr",
                label: "Copy text",
                icon: "text-scan",
                requires: &["tesseract"],
                title: "Copy text from screen",
                about: "Select an area to read its text into the clipboard.",
                primary: "Select area",
                keywords: "ocr recognize scan",
            },
            Tool::Screenshot => &ToolSpec {
                id: "screenshot",
                label: "Screenshot",
                icon: "screenshot",
                requires: &[],
                title: "Screenshot",
                about: "Save to Pictures and copy to the clipboard.",
                primary: "Select area",
                keywords: "capture print screen snapshot snip",
            },
            Tool::Record => &ToolSpec {
                id: "record",
                label: "Record",
                icon: "record",
                requires: &[],
                title: "Record screen",
                about: "Record video with sound and save it to Videos.",
                primary: "Select area",
                keywords: "capture video recording screencast stop",
            },
            Tool::Clip => &ToolSpec {
                id: "clip",
                label: "Clip",
                icon: "video",
                requires: &[],
                title: "Clips",
                about: "Keep the last 30 seconds of the screen at hand, to save when something good happens.",
                primary: "Turn on",
                keywords: "clip replay game highlight record video save last seconds",
            },
            Tool::Qr => &ToolSpec {
                id: "qr",
                label: "Scan code",
                icon: "qrcode",
                requires: &[],
                title: "Scan code",
                about: "Select a QR code or barcode to copy its contents.",
                primary: "Select area",
                keywords: "qr barcode scan",
            },
            Tool::Color => &ToolSpec {
                id: "color",
                label: "Pick color",
                icon: "color-picker",
                requires: &[],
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

pub(crate) fn preview(text: &str) -> String {
    let compact = notifications::text::compact(text);
    if compact.chars().count() <= 120 { compact } else { format!("{}…", compact.chars().take(120).collect::<String>()) }
}

fn basename(path: &str) -> &str {
    Path::new(path).file_name().and_then(|s| s.to_str()).unwrap_or(path)
}

fn toast_open(summary: &str, body: &str, target: &str) {
    if launch::has_command("xdg-open") {
        let target = target.to_string();
        notifications::toast_with(summary, body, &[("open", "Open")], move |id| {
            if id == "open" {
                launch::open(&target);
            }
        });
    } else {
        notifications::toast(summary, body);
    }
}

// ── Launcher rows ───────────────────────────────────────────────────────────

/// A tool as the launcher shows it now.
pub(crate) struct ToolRow {
    pub tool: Tool,
    pub spec: &'static ToolSpec,
    pub title: &'static str,
    pub about: &'static str,
    pub icon: &'static str,
    pub primary: &'static str,
    pub mode: Mode,
    /// Another mode it offers, with that button's icon and label.
    pub secondary: Option<(Mode, &'static str, &'static str)>,
    pub busy: bool,
}

pub(crate) fn rows() -> Vec<ToolRow> {
    let (recording, clips) = (Take::Recording.since().is_some(), Take::Clips.since().is_some());
    let dictating = dictation::status();
    Tool::ALL
        .into_iter()
        .filter(|t| t.available())
        .map(|tool| {
            let spec = tool.spec();
            let secondary = tool.takes_screen().then_some((Mode::Screen, "display", "Entire screen"));
            let row =
                ToolRow { tool, spec, title: spec.title, about: spec.about, icon: spec.icon, primary: spec.primary, mode: Mode::Usual, secondary, busy: false };
            match (tool, &dictating) {
                (Tool::Record, _) if recording => ToolRow {
                    title: "Stop recording",
                    about: "Save the screen recording to Videos.",
                    icon: "record-stop",
                    primary: "Stop and save",
                    mode: Mode::Stop,
                    secondary: None,
                    ..row
                },
                (Tool::Clip, _) if clips => ToolRow {
                    title: "Save a clip",
                    about: "Save the last 30 seconds to Videos.",
                    primary: "Save clip",
                    secondary: Some((Mode::Stop, "close", "Turn off")),
                    ..row
                },
                (Tool::Dictate, Some(d)) => ToolRow {
                    about: d.doing,
                    icon: d.icon,
                    primary: if d.busy { "Working…" } else { d.next },
                    secondary: Some((Mode::Cancel, "close", "Discard")),
                    busy: d.busy,
                    ..row
                },
                _ => row,
            }
        })
        .collect()
}

fn sync_all() {
    activity::publish();
    crate::launcher::tools_changed();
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
            notifications::Weight::Always,
        );
        return Err(format!("{} is not installed (see speshell tool list)", spec.id));
    }
    // Nothing is to be picked for these.
    let at_once = mode == Mode::Stop || tool == Tool::Clip || tool == Tool::Record && Take::Recording.since().is_some();
    // They would capture the lock.
    if crate::lock::engaged() && !at_once && tool != Tool::Dictate {
        return Err("the screen is locked".into());
    }
    let exec = move || match tool {
        Tool::Dictate if mode == Mode::Cancel => dictation::cancel(),
        Tool::Dictate => dictation::toggle(),
        Tool::Record if recorder::stop(Take::Recording) || mode == Mode::Stop => {}
        Tool::Clip if mode == Mode::Stop => _ = recorder::stop(Take::Clips),
        _ => {
            let _ = slint::spawn_local(async move {
                if let Err(error) = capture::run(tool, mode == Mode::Screen).await {
                    notifications::toast(&format!("{} failed", spec.label), &error.to_string());
                }
            });
        }
    };
    let covered = (close_panels || tool == Tool::Dictate) && panels::is_open();
    if covered {
        panels::close();
    }
    // The panel is to be off the screen before a capture of it.
    if covered && tool != Tool::Dictate && !at_once {
        slint::Timer::single_shot(UNMAPPED, exec);
    } else {
        exec();
    }
    Ok(())
}

fn handle_ipc(args: &str) -> Option<String> {
    let (name, mode) = ipc::verb(args);
    if matches!(name, "" | "list") {
        let installed = Tool::ALL.into_iter().filter(|t| t.available()).map(Tool::spec);
        return Some(installed.map(|s| format!("{}\t{}", s.id, s.label)).collect::<Vec<_>>().join("\n"));
    }
    let asked = Tool::named(name).ok_or_else(|| format!("no tool {name} (see speshell tool list)"));
    let asked = asked.and_then(|tool| Ok((tool, tool.mode(mode).ok_or_else(|| format!("invalid mode for {name}: {mode}"))?)));
    Some(asked.and_then(|(tool, mode)| run(tool, mode, false)).map_or_else(|e| format!("error: {e}"), |()| "ok".into()))
}

pub const COMMAND: ipc::Command = ipc::Command::new("tool", "[list | NAME [MODE]]", handle_ipc).public("");

pub fn start() {
    activity::start();
    dictation::on_change(sync_all);
    dictation::start();
    select::start();
    annotate::start();
    platform::on_lock(|event| {
        if matches!(event, LockEvent::Locked) {
            select::cancel();
        }
    });
    recorder::start();
    activity::follow_shares();
    sync_all();
}
