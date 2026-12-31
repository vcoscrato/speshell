//! Dictation: the microphone's words, shown as they are heard, then typed into the focused field.

mod audio;
mod gemini;
pub mod recent;
mod tinyasr;
mod view;
pub(crate) mod worker;

use std::cell::RefCell;

use async_process::{Child, ChildStdout};
use futures_lite::future;
use slint::SharedString;

use crate::core::{
    self, Listeners, Task, compositor,
    settings::{self, DictationModel},
};
use crate::notifications::{self, Weight};
use crate::{DictationPhase as Phase, DictationState, clipboard, platform};
use view::publish;

#[derive(Default)]
struct State {
    shown: DictationState,
    /// The final text, as edited.
    text: SharedString,
    /// From the microphone to the final text. Dropping it cancels whatever it waits for.
    session: Option<Task>,
    recorder: Option<Child>,
    /// The key came again while the last words were on their way: type them when they are here.
    type_request: bool,
    level: f32,
    output: String,
    view: view::View,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static LISTENERS: Listeners = Listeners::default();
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with_borrow_mut(f)
}

fn listening() -> bool {
    with(|s| s.shown.phase == Phase::Listening)
}

// ── Bar chip & launcher row ────────────────────────────────────────────────

/// While dictation runs: what it's doing, its glyph, whether it's busy, and what its key does next.
pub struct Status {
    pub doing: &'static str,
    pub icon: &'static str,
    pub busy: bool,
    pub next: &'static str,
}

pub fn status() -> Option<Status> {
    let (phase, downloading) = with(|s| (s.shown.phase, s.shown.downloading));
    let once_ready = |doing| if downloading { "Downloading the speech model…" } else { doing };
    let (doing, icon, busy, next) = match phase {
        Phase::Idle => return None,
        Phase::Listening => (once_ready("Listening…"), "audio-input", false, "Stop"),
        Phase::Finishing => (once_ready("Transcribing…"), "loader", true, "Type it out when ready"),
        Phase::Ready => ("Ready to type", "keyboard", false, "Type it out"),
        Phase::Typing => ("Typing…", "loader", true, ""),
    };
    Some(Status { doing, icon, busy, next })
}

pub fn on_change(f: impl Fn() + 'static) {
    LISTENERS.with(|l| l.push(f));
}

// ── A dictation ──────────────────────────────────────────────────────────────

pub fn toggle() {
    match with(|s| s.shown.phase) {
        Phase::Idle => begin(),
        Phase::Listening => stop(),
        Phase::Finishing => with(|s| s.type_request = true),
        Phase::Ready => type_out(),
        Phase::Typing => {}
    }
}

fn begin() {
    let tools = settings::get().tools.clone();
    let keyless = tools.dictation_api_key.trim().is_empty();
    let model = tools.dictation_model.unwrap_or(if keyless { DictationModel::TinyAsr } else { DictationModel::Gemini });
    let (recorder, microphone) = match audio::record() {
        Ok(started) => started,
        Err(error) => return fail(&error),
    };
    with(|s| {
        s.shown.phase = Phase::Listening;
        (s.recorder, s.output) = (Some(recorder), compositor::focused_output());
    });
    publish();
    let session = core::spawn(async move {
        match transcribe(model, &tools, microphone).await {
            Ok(text) if text.is_empty() => fail("It heard no words."),
            Ok(text) => finish(text),
            Err(error) => fail(&error),
        }
    });
    with(|s| s.session = Some(session));
}

/// Records until `stop`, showing the words as they come, and returns the final text.
async fn transcribe(model: DictationModel, tools: &settings::Tools, microphone: ChildStdout) -> Result<String, String> {
    let audio = RefCell::default();
    // `over` closes with the end of the recording.
    let (open, over) = async_channel::bounded(1);
    let words = async {
        match model {
            DictationModel::Gemini => gemini::transcribe(&audio, &over, tools).await,
            DictationModel::TinyAsr => tinyasr::transcribe(&audio, &over, tools).await,
        }
    };
    future::try_zip(audio::listen(microphone, &audio, open), words).await.map(|((), text)| text)
}

/// How much of the speech model has come, while it does.
fn downloading(progress: Option<f32>) {
    with(|s| (s.shown.downloading, s.shown.download_progress) = (progress.is_some(), progress.unwrap_or_default()));
    publish();
}

/// Shows the words so far: those that will stay, and those still being heard.
fn show_words(settled: &str, pending: &str) {
    let words = with(|s| {
        (s.shown.settled, s.shown.pending) = (settled.into(), pending.into());
        words(s)
    });
    publish();
    recent::draft(&words);
}

/// The final text, or what there is of it so far.
fn words(s: &State) -> String {
    if s.text.is_empty() { [&s.shown.settled, &s.shown.pending].map(|part| part.trim()).join(" ").trim().into() } else { s.text.to_string() }
}

/// Ends the recording. The session goes on to the last words.
pub fn stop() {
    if !listening() {
        return;
    }
    let recorder = with(|s| {
        s.shown.phase = Phase::Finishing;
        s.recorder.take()
    });
    publish();
    if let Some(recorder) = recorder {
        let _ = slint::spawn_local(audio::end(recorder));
    }
}

/// The recorder ended by itself. The session goes on with what it heard.
fn cut_off() {
    notifications::notice("dictation", "The recording stopped", "The microphone went away. What it heard until then is kept.", Weight::Usual);
    stop();
}

fn finish(text: String) {
    if text.is_empty() {
        return end();
    }
    recent::draft(&text);
    let type_now = with(|s| {
        reset(s);
        (s.shown.phase, s.text) = (Phase::Ready, text.into());
        std::mem::take(&mut s.type_request)
    });
    publish();
    if type_now {
        type_out();
    }
}

/// Writes `text` into the focused field; false when it surely didn't get there.
async fn write(text: &str) -> bool {
    // An app that takes a paste reads it. What an input method types, an app can drop without a sign:
    // terminals built on xterm.js, such as Orca's, do so with line breaks, and at times with all of it.
    if clipboard::available() && clipboard::can_paste() { clipboard::paste_text(text).await } else { platform::input_method::insert(text) }
}

/// Puts the text into the focused field, once the card lets go of the keyboard.
fn type_out() {
    let Some(text) = with(|s| {
        if s.shown.phase != Phase::Ready || s.text.trim().is_empty() {
            return None;
        }
        (s.shown.editing, s.shown.phase) = (false, Phase::Typing);
        Some(s.text.to_string())
    }) else {
        return;
    };
    publish();
    platform::input_method::on_field(move |field| {
        if with(|s| s.shown.phase != Phase::Typing) {
            return;
        }
        if field {
            let typing = core::spawn(async move { if write(&text).await { end() } else { not_typed("The app didn't take it. Try again, or copy it.") } });
            return with(|s| s.session = Some(typing));
        }
        let why = if platform::input_method::supported() {
            "No text field has focus. Click one, then try again."
        } else {
            "This compositor doesn't let Speshell type into apps."
        };
        not_typed(why);
    });
}

/// Back to the card, which still has the text.
fn not_typed(why: &str) {
    with(|s| s.shown.phase = Phase::Ready);
    notifications::notice("dictation", "Couldn't type the text", why, Weight::Usual);
    publish();
}

fn copy_text() {
    let Some(text) = with(|s| (s.shown.phase == Phase::Ready).then(|| s.text.clone())) else { return };
    if clipboard::copy_text(&text) {
        end();
    } else {
        notifications::notice("dictation", "Couldn't copy the text", "It is still in the card.", Weight::Usual);
    }
}

pub fn cancel() {
    if with(|s| s.shown.phase != Phase::Idle) {
        end();
    }
}

/// Opens the card on an earlier dictation, to type or copy it again.
pub fn reopen(text: String) {
    if with(|s| s.shown.phase != Phase::Idle) {
        return;
    }
    with(|s| {
        (s.shown.phase, s.text) = (Phase::Ready, text.into());
        s.output = compositor::focused_output();
    });
    publish();
}

/// Tells what went wrong. What was heard until then stays in the card.
fn fail(error: &str) {
    notifications::notice("dictation", "Dictation failed", error, Weight::Usual);
    finish(with(|s| {
        s.type_request = false;
        words(s)
    }));
}

fn end() {
    recent::keep(with(|s| words(s)));
    with(|s| {
        reset(s);
        s.type_request = false;
    });
    platform::input_method::release();
    publish();
}

fn reset(s: &mut State) {
    (s.shown, s.text) = Default::default();
    (s.session, s.recorder) = (None, None);
}

pub fn start() {
    recent::recover();
    view::start();
}
