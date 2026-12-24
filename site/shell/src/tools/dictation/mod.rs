//! Dictation as it goes, with a sentence in place of the microphone.
mod view;

use std::{cell::RefCell, time::Duration};

use crate::core::{self, Listeners, Task, compositor};
use crate::{DictationPhase as Phase, DictationState, clipboard, platform};
use view::{publish, publish_level};

const SAID: &str = "Hi Ana, the train gets in at ten past six, so I’ll go straight to the restaurant. Could you ask them for a table by the window?";

#[derive(Default)]
struct State {
    shown: DictationState,
    session: Option<Task>,
    type_request: bool,
    stopping: bool,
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

pub struct Status {
    pub doing: &'static str,
    pub icon: &'static str,
    pub busy: bool,
    pub next: &'static str,
}

pub fn status() -> Option<Status> {
    let (doing, icon, busy, next) = match with(|s| s.shown.phase) {
        Phase::Idle => return None,
        Phase::Listening => ("Listening…", "audio-input", false, "Stop"),
        Phase::Finishing => ("Transcribing…", "loader", true, "Type it out when ready"),
        Phase::Ready => ("Ready to type", "keyboard", false, "Type it out"),
        Phase::Typing => ("Typing…", "loader", true, ""),
    };
    Some(Status { doing, icon, busy, next })
}

pub fn on_change(f: impl Fn() + 'static) {
    LISTENERS.with(|l| l.push(f));
}

pub fn toggle() {
    match with(|s| s.shown.phase) {
        Phase::Idle => begin(),
        Phase::Listening => stop(),
        Phase::Finishing => with(|s| s.type_request = true),
        Phase::Ready => type_out(),
        Phase::Typing => {}
    }
}

async fn wait(ms: u64) {
    async_io::Timer::after(Duration::from_millis(ms)).await;
}

fn begin() {
    with(|s| (s.shown.phase, s.output, s.stopping) = (Phase::Listening, compositor::focused_output(), false));
    publish();
    let session = core::spawn(async {
        wait(500).await;
        let words: Vec<&str> = SAID.split(' ').collect();
        let mut heard = 0;
        // Six looks at the voice a word, so the level moves as one does.
        for tick in 0.. {
            if with(|s| s.stopping) || heard == words.len() {
                break;
            }
            let phase = tick as f32;
            publish_level((0.42 + 0.30 * (phase * 0.9).sin() + 0.2 * (phase * 2.3).sin()).clamp(0.04, 1.0));
            if tick % 6 == 5 {
                heard += 1;
                // The last few words are still being made out.
                let sure = heard.saturating_sub(3);
                let (settled, pending) = (words[..sure].join(" "), words[sure..heard].join(" "));
                with(|s| (s.shown.settled, s.shown.pending) = (settled.into(), pending.into()));
                publish();
            }
            wait(45).await;
        }
        with(|s| s.shown.phase = Phase::Finishing);
        publish();
        wait(600).await;
        finish(words[..heard.max(1)].join(" "));
    });
    with(|s| s.session = Some(session));
}

pub fn stop() {
    with(|s| s.stopping = true);
}

fn finish(text: String) {
    let type_now = with(|s| {
        reset(s);
        (s.shown.phase, s.shown.text, s.shown.edit_epoch) = (Phase::Ready, text.into(), s.shown.edit_epoch.wrapping_add(1));
        std::mem::take(&mut s.type_request)
    });
    publish();
    if type_now {
        type_out();
    }
}

fn type_out() {
    let text = with(|s| s.shown.text.to_string());
    if text.trim().is_empty() {
        return;
    }
    let output = with(|s| std::mem::take(&mut s.output));
    end();
    platform::host().paste(&output, &text);
}

fn copy_text() {
    let text = with(|s| s.shown.text.clone());
    clipboard::copy_text(&text);
    end();
}

pub fn cancel() {
    if with(|s| s.shown.phase != Phase::Idle) {
        end();
    }
}

fn end() {
    with(|s| {
        reset(s);
        s.type_request = false;
    });
    publish();
}

fn reset(s: &mut State) {
    s.shown = DictationState { edit_epoch: s.shown.edit_epoch, ..Default::default() };
    // Its own task may be what ends it, so it goes on the next turn.
    if let Some(session) = s.session.take() {
        slint::Timer::single_shot(Duration::ZERO, move || drop(session));
    }
}

pub fn start() {
    view::start();
}
