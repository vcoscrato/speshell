//! The tools as the launcher lists them. Dictation and recording go through their motions; a page can't see
//! the screen for the others.
pub mod dictation;

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, SystemTime},
};

use slint::{ModelRc, VecModel};

use crate::ActivityChipData;
use crate::bar::panels;
use crate::clock::timers::format_clock;
use crate::core::{ipc, windows};
use crate::notifications;

#[derive(Clone, Copy, Default)]
pub(crate) struct ToolRow {
    pub id: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    pub icon: &'static str,
    pub primary: &'static str,
    pub secondary_icon: &'static str,
    pub secondary_label: &'static str,
    pub mode: &'static str,
    pub secondary_mode: &'static str,
    pub busy: bool,
    pub keywords: &'static str,
}

const fn tool(id: &'static str, icon: &'static str, title: &'static str, about: &'static str, primary: &'static str, keywords: &'static str) -> ToolRow {
    ToolRow { id, title, about, icon, primary, secondary_icon: "", secondary_label: "", mode: "", secondary_mode: "", busy: false, keywords }
}

const TOOLS: [ToolRow; 6] = [
    tool("dictate", "dictation", "Dictation", "Speak, then type the transcript into the focused app.", "Start dictation", "dictate voice speech stop"),
    tool("ocr", "text-scan", "Copy text from screen", "Select an area to read its text into the clipboard.", "Select area", "ocr recognize scan"),
    tool("screenshot", "screenshot", "Screenshot", "Save to Pictures and copy to the clipboard.", "Select area", "capture print screen snapshot snip"),
    tool("record", "record", "Record screen", "Record video with sound and save it to Videos.", "Select area", "capture video recording screencast stop"),
    tool("qr", "qrcode", "Scan code", "Select a QR code or barcode to copy its contents.", "Select area", "qr barcode scan"),
    tool("color", "color-picker", "Pick screen color", "Copy a pixel’s color to the clipboard.", "Pick color", "eyedropper colour hex"),
];

#[derive(Default)]
struct State {
    recording: bool,
    chips: Vec<(SystemTime, ActivityChipData)>,
    ticker: slint::Timer,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static CHIPS: Rc<VecModel<ActivityChipData>> = Rc::default();
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with_borrow_mut(f)
}

pub(crate) fn rows() -> Vec<ToolRow> {
    let recording = with(|s| s.recording);
    let dictating = dictation::status();
    TOOLS
        .into_iter()
        .map(|row| match (row.id, &dictating) {
            ("record", _) if recording => ToolRow { primary: "Stop and save", busy: true, about: "Recording the screen.", ..row },
            ("dictate", Some(s)) => {
                ToolRow { about: s.doing, primary: s.next, busy: true, secondary_label: "Cancel", secondary_icon: "close", secondary_mode: "cancel", ..row }
            }
            _ => row,
        })
        .collect()
}

fn publish_chips() {
    let mut chips = Vec::new();
    if with(|s| s.recording) {
        chips.push(ActivityChipData {
            id: "record".into(),
            label: "Recording".into(),
            icon: "screen-recording".into(),
            tone: "error".into(),
            tooltip: "Recording · Click to stop and save".into(),
            ..Default::default()
        });
    }
    if let Some(s) = dictation::status() {
        chips.push(ActivityChipData {
            id: "dictate".into(),
            label: "Dictation".into(),
            icon: s.icon.into(),
            busy: s.busy,
            tooltip: format!("{} · {}", s.doing, s.next).into(),
            ..Default::default()
        });
    }
    let now = SystemTime::now();
    let some = with(|s| {
        let was = std::mem::take(&mut s.chips);
        let since = |id: &str| was.iter().find(|(_, c)| c.id == id).map_or(now, |(at, _)| *at);
        s.chips = chips.into_iter().map(|c| (since(&c.id), c)).collect();
        !s.chips.is_empty()
    });
    show_chips();
    with(|s| if some { s.ticker.start(slint::TimerMode::Repeated, Duration::from_secs(1), show_chips) } else { s.ticker.stop() });
    crate::launcher::tools_changed();
}

fn show_chips() {
    let rows = with(|s| {
        let elapsed = |at: &SystemTime| at.elapsed().unwrap_or_default().as_secs();
        s.chips.iter().map(|(at, c)| ActivityChipData { elapsed: format_clock(elapsed(at) as _).into(), ..c.clone() }).collect()
    });
    CHIPS.with(|model| crate::components::sync_rows(model, rows));
}

pub fn run(id: &str, mode: &str, close_panels: bool) -> Result<(), String> {
    if close_panels {
        panels::close();
    }
    match id {
        "dictate" if mode == "cancel" => dictation::cancel(),
        "dictate" => dictation::toggle(),
        "record" => {
            let recording = with(|s| {
                s.recording = !s.recording;
                s.recording
            });
            publish_chips();
            if !recording {
                notifications::toast("Recording stopped", "On your computer, the video would now be in Videos.", &[], None);
            }
        }
        _ => {
            let tool = TOOLS.iter().find(|t| t.id == id).ok_or_else(|| format!("no tool {id}"))?;
            notifications::toast(tool.title, "A web page can’t see your screen. On your computer, you would now select an area.", &[], None);
        }
    }
    Ok(())
}

pub const COMMAND: ipc::Command = ipc::Command::new("tool", "[list | NAME [MODE]]", |args| {
    let (id, mode) = args.split_once(' ').unwrap_or((args, ""));
    if matches!(id, "" | "list") {
        return Some(TOOLS.iter().map(|t| format!("{}\t{}", t.id, t.title)).collect::<Vec<_>>().join("\n"));
    }
    Some(run(id, mode, true).map_or_else(|e| format!("error: {e}"), |()| "ok".into()))
})
.public("");

pub fn start() {
    let model = CHIPS.with(Clone::clone);
    windows::publish("tools", move |w| {
        crate::slint_set!(w.global::<crate::Activity>(),
            set_chips => ModelRc::from(model.clone()),
            on_act => |id, secondary| { let _ = run(&id, if secondary { "cancel" } else { "" }, false); },
        );
    });
    dictation::on_change(publish_chips);
    dictation::start();
}
