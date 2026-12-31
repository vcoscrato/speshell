//! Capture and input tools (`screenshot`, `record`, `clip`, `ocr`, `qr`, `color`) and dictation:
//! launcher actions, `msg tool` IPC, picking from a still of the screens and in-process toasts with
//! actions; and the chips beside the clock while one works or a screen is shared with an app.
//! Zero timers, children, or threads run at idle.

mod annotate;
mod capture;
pub mod dictation;
mod recorder;
mod select;

use std::{
    cell::RefCell,
    path::Path,
    rc::Rc,
    time::{Duration, SystemTime},
};

use slint::{Model, ModelRc, VecModel};

use crate::bar::panels;
use crate::clock::timers::format_clock;
use crate::core::{ipc, launch, pipewire, settings, windows};
use crate::platform::{self, LockEvent};
use crate::{ActivityChipData, ActivityKind, Tone, launcher::apps, notifications};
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

    fn installed(self) -> bool {
        self.missing().is_empty()
    }

    /// What has to be installed for it.
    fn missing(self) -> Vec<&'static str> {
        self.spec().requires.iter().copied().filter(|c| !launch::has_command(c)).collect()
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
                requires: &["tesseract"],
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
                requires: &[],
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
                requires: &[recorder::PROGRAM],
                screen_mode: true,
                title: "Record screen",
                about: "Record video with sound and save it to Videos.",
                primary: "Select area",
                keywords: "capture video recording screencast stop",
            },
            Tool::Clip => ToolSpec {
                id: "clip",
                label: "Clip",
                icon: "video",
                requires: &[recorder::PROGRAM],
                screen_mode: false,
                title: "Clips",
                about: "Keep the last 30 seconds of the screen at hand, to save when something good happens.",
                primary: "Turn on",
                keywords: "clip replay game highlight record video save last seconds",
            },
            Tool::Qr => ToolSpec {
                id: "qr",
                label: "Scan code",
                icon: "qrcode",
                requires: &[],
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
                requires: &[],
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

#[derive(Default)]
struct State {
    recorders: Vec<recorder::Active>,
    /// While a screen is shared: the apps watching it as PipeWire names them, and as people do.
    sharing: Option<(Vec<String>, String)>,
    /// The chips shown, each with when it appeared, and the ticker that counts their time.
    chips: Vec<(SystemTime, ActivityChipData)>,
    /// Those put away until they end, where there is no bar.
    put_away: Vec<ActivityKind>,
    ticker: slint::Timer,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static CHIPS: Rc<VecModel<ActivityChipData>> = Rc::new(VecModel::default());
    static LASTING: Rc<VecModel<ActivityChipData>> = Rc::new(VecModel::default());
}

/// Whether the shell keeps itself out of recordings and clips.
fn stays_out() -> bool {
    !settings::get().tools.show_in_recordings
}

/// Whether the pill would be in a recording that is not to have it.
pub(crate) fn pill_stays_out() -> bool {
    stays_out() && Take::Recording.since().is_some()
}

pub(crate) use recorder::tend as tend_recording;

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

pub(crate) fn preview(text: &str) -> String {
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.chars().count() <= 120 { compact } else { format!("{}…", compact.chars().take(120).collect::<String>()) }
}

fn basename(path: &str) -> &str {
    Path::new(path).file_name().and_then(|s| s.to_str()).unwrap_or(path)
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
    let sharing = with(|s| s.sharing.as_ref().map(|(_, names)| names.clone()));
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
    if let Some(started) = Take::Recording.since() {
        let (icon, about) =
            if Take::Recording.paused() { ("media-pause", "Paused while this is open, click to stop and save") } else { ("record", "Click to stop and save") };
        chips.push((started, chip(ActivityKind::Recording, "Recording", icon, Tone::Error, false, &[about])));
    }
    if let Some(started) = Take::Clips.since() {
        chips.push((
            started,
            chip(ActivityKind::Clips, "Clips", "video", Tone::Neutral, false, &["Click to save the last 30 seconds, right-click to turn off"]),
        ));
    }
    if let Some(names) = sharing {
        chips.push((now, chip(ActivityKind::Sharing, "Sharing", "screen-share", Tone::Warning, false, &[&names])));
    }
    if let Some(d) = dictation::status() {
        let hint = if d.next.is_empty() { String::new() } else { format!("Click to {}, right-click to discard", d.next.to_lowercase()) };
        chips.push((now, chip(ActivityKind::Dictation, "Dictation", d.icon, Tone::Neutral, d.busy, &[d.doing, &hint])));
    }
    let changed = with(|s| {
        s.put_away.retain(|kind| chips.iter().any(|(_, c)| c.kind == *kind));
        // The recorders say since when themselves.
        for (started, chip) in chips.iter_mut().filter(|(started, _)| *started == now) {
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
    // It stands still through a pause.
    let recording = Take::Recording.since();
    let rows = with(|s| {
        for (started, _) in s.chips.iter_mut().filter(|(_, c)| c.kind == ActivityKind::Recording) {
            *started = recording.unwrap_or(*started);
        }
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
    let recorded = |kind| matches!(kind, ActivityKind::Recording | ActivityKind::Clips);
    let lasting = with(|s| {
        let alone = |kind| kind != ActivityKind::Dictation && !(recorded(kind) && stays_out()) && !s.put_away.contains(&kind);
        rows.iter().filter(|c| alone(c.kind)).cloned().collect()
    });
    LASTING.with(|m| crate::components::sync_rows(m, lasting));
    CHIPS.with(|m| crate::components::sync_rows(m, rows));
}

/// Has what is under way show in the dashboard alone.
pub(crate) fn put_away() {
    with(|s| s.put_away = s.chips.iter().map(|(_, chip)| chip.kind).collect());
    tick_chips();
}

/// A click on a chip does what the tool's key does; a right click discards a dictation or turns clips off.
fn chip_clicked(kind: ActivityKind, right: bool) {
    let _ = match (kind, right) {
        (ActivityKind::Recording, false) => run(Tool::Record, Mode::Stop, false),
        (ActivityKind::Clips, false) => run(Tool::Clip, Mode::Usual, false),
        (ActivityKind::Clips, true) => run(Tool::Clip, Mode::Stop, false),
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
    let (recording, clips) = (Take::Recording.since().is_some(), Take::Clips.since().is_some());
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
                (Tool::Clip, _) if clips => ToolRow {
                    title: "Save a clip",
                    about: "Save the last 30 seconds to Videos.",
                    primary: "Save clip",
                    secondary_icon: "close",
                    secondary_label: "Turn off",
                    secondary_mode: Some(Mode::Stop),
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
    crate::bar::activity::follow();
    crate::launcher::tools_changed();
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
                    notifications::toast(&format!("{} failed", spec.label), &error.to_string(), &[], None);
                }
            });
        }
    };
    let begins = tool == Tool::Record && !at_once && stays_out();
    let covered = (close_panels || begins || tool == Tool::Dictate) && panels::is_open();
    if covered {
        panels::close();
    }
    // The panel is to be off the screen before a capture of it.
    if covered && tool != Tool::Dictate && !at_once {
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
    select::start();
    annotate::start();
    platform::on_lock(|event| {
        if matches!(event, LockEvent::Locked) {
            select::cancel();
        }
    });
    recorder::find();
    settings::on_change(|_| {
        tick_chips();
        crate::bar::activity::follow();
        recorder::tend();
    });
    follow_shares();
    sync_all();
}
