//! Dictation service, recording lifecycle and floating editor.

mod model;
mod parakeet;
mod transcript;
mod typing;
mod view;
mod whisper;

use model::Model;
pub(crate) use parakeet::worker;
use transcript::{Pass, StreamState, closest_language, speech_seconds, speech_threshold};
use view::{publish, publish_level};

use std::{
    cell::RefCell,
    io,
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime},
};

use crate::bar::activity::{ActivityAction, ActivityEntry};
use crate::core::{self, Listeners, Task, settings};
use crate::platform;
use async_process::Child;
use futures_lite::{AsyncReadExt, AsyncWriteExt};

const RATE: usize = 16_000;
const SECOND: usize = RATE * 2;
const FRAME: usize = 480; // 30 ms loudness frames
/// Asks `child` to stop with `sig`, and kills it if it hasn't within `grace`.
fn stop_child_async(child: Option<Child>, sig: libc::c_int, grace: Duration) {
    let Some(mut child) = child else { return };
    if child.try_status().ok().flatten().is_some() {
        return;
    }
    unsafe {
        libc::kill(child.id() as libc::pid_t, sig);
    }
    let _ = slint::spawn_local(async move {
        if core::within(grace, child.status()).await.is_none() {
            let _ = child.kill();
        }
    });
}

// ── Service & window state ───────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Idle,
    Listening,
    Finishing,
    Ready,
    Releasing,
    Typing,
}

impl Phase {
    fn wanted(self) -> bool {
        !matches!(self, Self::Idle | Self::Typing)
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Listening => "listening",
            Self::Finishing => "finishing",
            Self::Ready => "ready",
            Self::Releasing => "releasing",
            Self::Typing => "typing",
        }
    }
}

#[derive(Default)]
enum ServerState {
    #[default]
    Stopped,
    Downloading(f32),
    Starting,
    Ready(Engine),
}

impl ServerState {
    fn engine(&self) -> Option<&Engine> {
        if let Self::Ready(engine) = self { Some(engine) } else { None }
    }
}

#[derive(Clone)]
enum Engine {
    Whisper(u16),
    Parakeet(parakeet::Client),
}

impl Engine {
    async fn start(model: &Model) -> Result<(Child, Self), String> {
        match model {
            Model::Whisper(path) => whisper::start(path).await.map(|(c, port)| (c, Self::Whisper(port))),
            Model::Parakeet { dir, vocabulary } => parakeet::Client::start(dir, vocabulary).await.map(|(c, client)| (c, Self::Parakeet(client))),
        }
    }

    fn dead(&self) -> bool {
        matches!(self, Self::Parakeet(client) if client.is_closed())
    }

    async fn transcribe(&self, pcm: Vec<u8>, language: &str, prompt: &str, allowed: &[String]) -> Result<Pass, String> {
        match self {
            Self::Whisper(port) => {
                let result = whisper::transcribe(*port, &pcm, language, prompt).await?;
                if language == "auto" && !allowed.is_empty() && !allowed.iter().any(|l| l == result.language) {
                    whisper::transcribe(*port, &pcm, &closest_language(result.language, allowed), prompt).await
                } else {
                    Ok(result)
                }
            }
            Self::Parakeet(client) => Ok(Pass { language: "", words: client.transcribe(pcm).await? }),
        }
    }
}

pub(super) fn missing_dependency() -> Option<&'static str> {
    Model::selected().missing_dependency()
}

#[derive(Default)]
struct Server {
    state: ServerState,
    model: Option<Model>,
    child: Option<Child>,
    prepare_task: Option<Task>,
    exit_watch: Option<Task>,
    idle_timer: slint::Timer,
}

struct Recording {
    pcm: Vec<u8>,
    loudness: Vec<f64>,
    child: Option<Child>,
    eof: bool,
    _reader_task: Option<Task>,
}
struct ActiveSession {
    generation: u64,
    recording: Recording,
    stream: StreamState,
    step_task: Option<Task>,
}
#[derive(Default)]
struct State {
    phase: Phase,
    settled: String,
    pending: String,
    text: String,
    level: f32,
    type_request: Option<bool>,
    editing: bool,
    edit_epoch: i32,
    generation: u64,
    server: Server,
    session: Option<ActiveSession>,
    type_task: Option<Task>,
    quiet_timer: slint::Timer,
    held_timer: slint::Timer,
    type_timer: slint::Timer,
    view: view::View,
    output: String,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static LISTENERS: Listeners = Listeners::default();
}
fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

// ── Activity chip & Tools panel integration ──────────────────────────────────

pub fn activity() -> Option<ActivityEntry> {
    let entry = |state: &str, detail: &str, icon: &str, actions: &[(&str, &str)]| ActivityEntry {
        id: "dictation".into(),
        state: state.into(),
        label: "Dictation".into(),
        detail: detail.into(),
        icon_name: icon.into(),
        tone: "accent".into(),
        started_at: SystemTime::now(),
        actions: actions.iter().map(|(id, l)| ActivityAction { id: (*id).into(), label: (*l).into() }).collect(),
    };
    with(|s| {
        let prep = |idle: &'static str| match s.server.state {
            ServerState::Downloading(_) => "Downloading the speech model…",
            ServerState::Starting => "Loading the speech model…",
            _ => idle,
        };
        match s.phase {
            Phase::Idle => None,
            Phase::Listening => Some(entry("active", prep("Listening…"), "audio-input", &[("finish", "Stop"), ("cancel", "Discard")])),
            Phase::Finishing => Some(entry("busy", prep("Transcribing…"), "loader", &[("cancel", "Discard")])),
            Phase::Ready => Some(entry("active", "Ready to type", "keyboard", &[("type", "Type it out"), ("cancel", "Discard")])),
            Phase::Releasing | Phase::Typing => Some(entry("busy", "Typing…", "loader", &[])),
        }
    })
}

pub fn panel_detail() -> &'static str {
    with(|s| match s.phase {
        Phase::Listening => "Click to stop",
        Phase::Ready => "Click to type it out",
        _ => "",
    })
}

pub fn on_change(f: impl Fn() + 'static) {
    LISTENERS.with(|l| l.push(f));
}

// ── Speech model lifecycle ─────────────────────────────────────────────────

fn take_server() -> Option<Child> {
    with(|s| {
        s.server.idle_timer.stop();
        (s.server.prepare_task, s.server.exit_watch, s.server.state, s.server.model) = (None, None, ServerState::Stopped, None);
        s.server.child.take()
    })
}

fn stop_server_now() {
    stop_child_async(take_server(), libc::SIGTERM, Duration::from_secs(2));
}

fn schedule_idle_unload() {
    if with(|s| matches!(s.server.state, ServerState::Stopped) || s.server.idle_timer.running()) {
        return;
    }
    let mins = settings::get().tools.dictation_idle_minutes;
    if mins <= 0 {
        return stop_server_now();
    }
    with(|s| {
        s.server.idle_timer.start(slint::TimerMode::SingleShot, Duration::from_secs(mins as u64 * 60), || {
            if !with(|s| matches!(s.phase, Phase::Listening | Phase::Finishing)) {
                stop_server_now();
            }
        })
    });
}

fn prepare_server(model: Model) {
    let reuse = with(|s| {
        s.server.idle_timer.stop();
        s.server.model.as_ref() == Some(&model)
            && s.server.state.engine().is_some_and(|e| !e.dead())
            && s.server.child.as_mut().is_some_and(|c| c.try_status().is_ok_and(|exit| exit.is_none()))
    });
    if reuse {
        return on_server_ready();
    }
    stop_server_now();
    with(|s| s.server.model = Some(model.clone()));
    let task = core::spawn(async move {
        let progress = |p| {
            with(|s| s.server.state = ServerState::Downloading(p));
            publish();
        };
        if let Err(err) = model.ensure(progress).await {
            return server_failed(err);
        }
        with(|s| s.server.state = ServerState::Starting);
        publish();
        let (mut child, engine) = match core::within(Duration::from_secs(120), Engine::start(&model)).await {
            Some(Ok(pair)) => pair,
            Some(Err(err)) => return server_failed(err),
            None => return server_failed("Loading the speech model timed out.".into()),
        };
        let (pid, exit) = (child.id(), child.status());
        with(|s| (s.server.child, s.server.state, s.server.prepare_task) = (Some(child), ServerState::Ready(engine), None));
        watch_server_exit(exit, pid);
        on_server_ready();
    });
    with(|s| s.server.prepare_task = Some(task));
}

/// Fails what waits on the server should it stop: `exit` resolves as server `pid` ends.
fn watch_server_exit(exit: impl std::future::Future<Output = io::Result<std::process::ExitStatus>> + 'static, pid: u32) {
    let task = core::spawn(async move {
        let _ = exit.await;
        if with(|s| s.server.child.as_ref().is_some_and(|c| c.id() == pid)) {
            server_failed("The speech engine stopped.".into());
        }
    });
    with(|s| s.server.exit_watch = Some(task));
}

fn server_failed(msg: String) {
    if let Some(mut c) = take_server() {
        let _ = c.kill();
    }
    if with(|s| matches!(s.phase, Phase::Listening | Phase::Finishing)) {
        fail(msg);
    }
}

fn on_server_ready() {
    let (phase, generation, rec_done) = with(|s| (s.phase, s.generation, s.session.as_ref().is_some_and(|ses| ses.recording.eof)));
    publish();
    if phase == Phase::Listening {
        start_live_steps(generation);
    } else if phase == Phase::Finishing && rec_done {
        run_final_pass(generation);
    }
}

// ── Microphone capture via pw-record ─────────────────────────────────────────

fn start_recorder(generation: u64) -> Result<Recording, String> {
    let err = || "Couldn't record the microphone.".to_string();
    let mut cmd = Command::new("pw-record");
    cmd.args(["--raw", &format!("--rate={RATE}"), "--channels=1", "--format=s16", "-"]);
    let mut child = core::with_pdeathsig(cmd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_| err())?;
    let mut stdout = child.stdout.take().ok_or_else(err)?;
    let reader_task = core::spawn(async move {
        let (mut buf, mut last_level) = ([0u8; 1600], Instant::now() - Duration::from_secs(1));
        while let Ok(n) = stdout.read(&mut buf).await {
            if n == 0 {
                break;
            }
            let lv = with(|s| {
                let ses = s.session.as_mut().filter(|ses| ses.generation == generation)?;
                ses.recording.pcm.extend_from_slice(&buf[..n]);
                while (ses.recording.loudness.len() + 1) * FRAME * 2 <= ses.recording.pcm.len() {
                    let start = ses.recording.loudness.len() * FRAME * 2;
                    let sum: f64 = ses.recording.pcm[start..start + FRAME * 2]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|&b| {
                            let v = i16::from_le_bytes(b) as f64;
                            v * v
                        })
                        .sum();
                    ses.recording.loudness.push((sum / FRAME as f64).sqrt());
                }
                if last_level.elapsed() >= Duration::from_millis(80) {
                    last_level = Instant::now();
                    let recent = ses.recording.loudness.iter().rev().take(3).copied().fold(0.0f64, f64::max);
                    Some((((recent / 3000.0).min(1.0).sqrt() * 100.0).round() / 100.0) as f32)
                } else {
                    None
                }
            });
            if let Some(lv) = lv {
                publish_level(lv);
            }
        }
        let (empty, finish_now) = with(|s| {
            let Some(ses) = s.session.as_mut().filter(|ses| ses.generation == generation) else { return (false, false) };
            ses.recording.eof = true;
            ses.recording._reader_task = None;
            (s.phase == Phase::Listening && ses.recording.pcm.is_empty(), s.phase == Phase::Finishing && s.server.state.engine().is_some())
        });
        if empty {
            fail("Couldn't record the microphone.".into());
        } else if finish_now {
            run_final_pass(generation);
        }
    });
    Ok(Recording { pcm: Vec::new(), loudness: Vec::new(), child: Some(child), eof: false, _reader_task: Some(reader_task) })
}

// ── Live streaming passes & final pass ───────────────────────────────────────

fn handle_transcribe_err(engine: &Engine, generation: u64, phase: Phase, err: String) {
    if engine.dead() && with(|s| s.server.state.engine().is_some_and(Engine::dead)) {
        server_failed(err);
    } else if with(|s| s.phase == phase && s.generation == generation) {
        fail(err);
    }
}

fn start_live_steps(generation: u64) {
    if with(|s| s.session.as_ref().is_some_and(|ses| ses.generation == generation && ses.step_task.is_some())) {
        return;
    }
    let task = core::spawn(async move {
        loop {
            let job = with(|s| {
                if s.phase != Phase::Listening {
                    return None;
                }
                let ses = s.session.as_mut().filter(|ses| ses.generation == generation)?;
                let engine = s.server.state.engine()?;
                let native = matches!(engine, Engine::Parakeet(_));
                let interval = Duration::from_millis(if native { 400 } else { 600 });
                let (length, now) = (ses.recording.pcm.len() as f64 / SECOND as f64, Instant::now());
                if ses.stream.passed_at.is_some_and(|t| now.duration_since(t) < interval) || length - ses.stream.heard < 0.4 {
                    return None;
                }
                let threshold = speech_threshold(&ses.recording.loudness);
                if ses.stream.pending.is_empty() && speech_seconds(&ses.recording.loudness, threshold, ses.stream.heard) < 0.1 {
                    ses.stream.trim(&ses.recording.loudness, threshold, length);
                    return None;
                }
                let heard_speech = speech_seconds(&ses.recording.loudness, threshold, ses.stream.offset);
                if heard_speech < if native { 0.5 } else { 1.0 } {
                    return None;
                }
                ses.stream.passed_at = Some(now);
                ses.stream.heard = length;
                let end = ses.recording.pcm.len() & !1;
                let start_byte = ((ses.stream.offset * RATE as f64) as usize * 2).min(end);
                let lang = if ses.stream.language.is_empty() { "auto".into() } else { ses.stream.language.clone() };
                Some((engine.clone(), ses.recording.pcm[start_byte..end].to_vec(), lang, ses.stream.prompt(), heard_speech, length))
            });
            let Some((engine, pcm_slice, lang, prompt, heard_speech, length)) = job else {
                if with(|s| s.phase != Phase::Listening || s.generation != generation) {
                    return;
                }
                async_io::Timer::after(Duration::from_millis(100)).await;
                continue;
            };
            match engine.transcribe(pcm_slice, &lang, &prompt, &[]).await {
                Ok(result) => {
                    let changed = with(|s| {
                        if s.phase != Phase::Listening || s.generation != generation {
                            return false;
                        }
                        let Some((st, pd)) = s.session.as_mut().and_then(|ses| ses.stream.apply_pass(result, heard_speech, length)) else { return false };
                        s.settled = st;
                        s.pending = pd;
                        true
                    });
                    if changed {
                        publish();
                    }
                }
                Err(err) => {
                    handle_transcribe_err(&engine, generation, Phase::Listening, err);
                    return;
                }
            }
        }
    });
    with(|s| {
        if let Some(ses) = s.session.as_mut().filter(|ses| ses.generation == generation) {
            ses.step_task = Some(task);
        }
    });
}

fn run_final_pass(generation: u64) {
    let job = with(|s| {
        if s.phase != Phase::Finishing || s.generation != generation {
            return None;
        }
        let ses = s.session.as_mut().filter(|ses| ses.step_task.is_none())?;
        let engine = s.server.state.engine()?.clone();
        let stream = &ses.stream;
        let start = ((stream.offset * RATE as f64) as usize * 2).min(ses.recording.pcm.len());
        let mut pcm = std::mem::take(&mut ses.recording.pcm);
        pcm.drain(..start);
        pcm.truncate(pcm.len() & !1);
        let loudness = &ses.recording.loudness;
        let spoken = speech_seconds(loudness, speech_threshold(loudness), stream.offset);
        let language = if stream.language.is_empty() { "auto".into() } else { stream.language.clone() };
        Some((engine, pcm, spoken, language, stream.languages.clone(), stream.prompt(), stream.committed().to_owned()))
    });
    let Some((engine, pcm, spoken, language, languages, prompt, prefix)) = job else { return };
    let task = core::spawn(async move {
        if spoken < 0.3 {
            return finish_with_text(generation, transcript::text_of(&prefix));
        }
        match engine.transcribe(pcm, &language, &prompt, &languages).await {
            Ok(pass) => finish_with_text(generation, transcript::finish(prefix, &pass.words)),
            Err(err) => handle_transcribe_err(&engine, generation, Phase::Finishing, err),
        }
    });
    with(|s| {
        if let Some(ses) = s.session.as_mut().filter(|ses| ses.generation == generation) {
            ses.step_task = Some(task);
        }
    });
}

fn finish_with_text(generation: u64, text: String) {
    let request = with(|s| {
        if s.phase != Phase::Finishing || s.generation != generation {
            return None;
        }
        s.session = None;
        Some(s.type_request.take())
    });
    let Some(request) = request else { return };
    if text.is_empty() {
        return end();
    }
    with(|s| (s.editing, s.edit_epoch, s.text, s.phase) = (false, s.edit_epoch.wrapping_add(1), text, Phase::Ready));
    publish();
    schedule_idle_unload();
    if let Some(wait_for_keys) = request {
        type_out(wait_for_keys);
    }
}

// ── Public actions ───────────────────────────────────────────────────────────

pub fn toggle(wait_for_keys: bool) {
    match with(|s| {
        if s.phase == Phase::Finishing {
            s.type_request = Some(wait_for_keys);
        }
        s.phase
    }) {
        Phase::Idle => start_dictation(),
        Phase::Listening => stop(),
        Phase::Ready => type_out(wait_for_keys),
        _ => {}
    }
}

fn start_dictation() {
    if with(|s| s.phase != Phase::Idle) {
        return;
    }
    let cfg = settings::get().tools.clone();
    let model = Model::selected();
    if matches!(model, Model::Parakeet { .. }) && !cfg.dictation_languages.is_empty() {
        return fail("Parakeet detects the language automatically. Clear dictationLanguages or select whisper.".into());
    }
    let languages: Vec<String> = cfg.dictation_languages.split(',').filter(|c| !c.is_empty()).map(str::to_string).collect();
    let generation = with(|s| {
        (s.generation, s.output, s.editing) = (s.generation.wrapping_add(1), super::focused_output(), false);
        s.generation
    });
    let recording = match start_recorder(generation) {
        Ok(r) => r,
        Err(err) => return fail(err),
    };
    with(|s| {
        [&mut s.settled, &mut s.pending, &mut s.text].into_iter().for_each(String::clear);
        (s.session, s.level, s.type_request, s.phase) = (
            Some(ActiveSession { generation, recording, stream: StreamState::new(languages, cfg.dictation_vocabulary), step_task: None }),
            0.0,
            None,
            Phase::Listening,
        );
    });
    publish();
    prepare_server(model);
}

pub fn stop() {
    let (generation, rec_child, rec_eof, server_ready) = with(|s| {
        if s.phase != Phase::Listening {
            return (0, None, false, false);
        }
        (s.phase, s.type_request) = (Phase::Finishing, None);
        let (child, eof) = match s.session.as_mut() {
            Some(ses) => {
                ses.step_task = None;
                (ses.recording.child.take(), ses.recording.eof)
            }
            None => (None, true),
        };
        (s.generation, child, eof, s.server.state.engine().is_some())
    });
    if generation == 0 {
        return;
    }
    publish();
    stop_child_async(rec_child, libc::SIGINT, Duration::from_secs(1));
    if rec_eof && server_ready {
        run_final_pass(generation);
    }
}

fn abort(error: Option<&str>) {
    let (rec_child, cancel_prepare) = with(|s| {
        (s.session.take().and_then(|mut ses| ses.recording.child.take()), matches!(s.server.state, ServerState::Downloading(_) | ServerState::Starting))
    });
    stop_child_async(rec_child, libc::SIGINT, Duration::from_secs(1));
    if cancel_prepare {
        stop_server_now();
    }
    if let Some(msg) = error {
        crate::notifications::notice("dictation", "Dictation failed", msg, false, false);
    }
    end();
}

pub fn cancel() {
    if with(|s| s.phase != Phase::Idle) {
        abort(None);
    }
}

pub fn type_out(wait_for_keys: bool) {
    if with(|s| s.phase != Phase::Ready || s.text.trim().is_empty()) {
        return;
    }
    if !wait_for_keys {
        return type_now();
    }
    with(|s| {
        (s.editing, s.phase) = (false, Phase::Releasing);
        s.quiet_timer.start(slint::TimerMode::SingleShot, Duration::from_millis(500), type_now);
        s.held_timer.start(slint::TimerMode::SingleShot, Duration::from_secs(10), keep_text);
    });
    publish();
}

fn keep_text() {
    if with(|s| {
        if s.phase != Phase::Releasing {
            return false;
        }
        [&s.quiet_timer, &s.held_timer].into_iter().for_each(slint::Timer::stop);
        s.phase = Phase::Ready;
        true
    }) {
        publish();
    }
}

fn type_now() {
    let text = with(|s| {
        if !matches!(s.phase, Phase::Ready | Phase::Releasing) {
            return None;
        }
        [&s.quiet_timer, &s.held_timer].into_iter().for_each(slint::Timer::stop);
        (s.editing, s.phase) = (false, Phase::Typing);
        Some(s.text.clone())
    });
    let Some(text) = text else { return };
    publish();
    with(|s| s.type_timer.start(slint::TimerMode::SingleShot, Duration::from_millis(150), move || run_wtype(text.clone())));
}

fn run_wtype(text: String) {
    let (runs, generation) = (typing::wtype_runs(&text), with(|s| s.generation));
    let task = core::spawn(async move {
        let mut ok = true;
        for run in runs {
            let mut cmd = core::command("wtype");
            cmd.arg("-").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
            let Ok(mut child) = cmd.spawn() else {
                ok = false;
                break;
            };
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(run.as_bytes()).await;
            }
            if !child.status().await.is_ok_and(|s| s.success()) {
                ok = false;
                break;
            }
        }
        if !with(|s| {
            s.type_task = None;
            s.generation == generation && s.phase == Phase::Typing
        }) {
            return;
        }
        if ok {
            return end();
        }
        with(|s| s.phase = Phase::Ready);
        crate::notifications::notice("dictation", "Dictation failed", "Couldn't type the text; copy it from the card.", false, false);
        publish();
    });
    with(|s| s.type_task = Some(task));
}

fn copy_text() {
    let Some(text) = with(|s| (s.phase == Phase::Ready).then(|| s.text.clone())) else { return };
    let _ = slint::spawn_local(async move {
        let _ = super::capture::copy(text.as_bytes(), false).await;
    });
    end();
}

fn fail(message: String) {
    abort(Some(&message));
}

fn end() {
    with(|s| {
        [&s.quiet_timer, &s.held_timer, &s.type_timer].into_iter().for_each(slint::Timer::stop);
        [&mut s.settled, &mut s.pending, &mut s.text].into_iter().for_each(String::clear);
        (s.type_task, s.session, s.editing, s.type_request, s.level, s.phase) = (None, None, false, None, 0.0, Phase::Idle);
    });
    publish();
    schedule_idle_unload();
}

pub fn start() {
    view::start();
    platform::on_exit(|| {
        for mut c in [with(|s| s.session.take().and_then(|mut ses| ses.recording.child.take())), take_server()].into_iter().flatten() {
            let _ = c.kill();
        }
    });
}
