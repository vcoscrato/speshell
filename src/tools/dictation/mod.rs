//! Dictation service, recording lifecycle and floating editor.

mod model;
mod transcript;
mod typing;
mod whisper;

use transcript::{StreamState, closest_language, language_code, speech_seconds, speech_threshold, text_of, words_of};
use whisper::{encode_wav, transcribe};

use std::{
    cell::RefCell,
    fs::{self, File},
    io,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use async_process::Child;
use futures_lite::{AsyncReadExt, AsyncWriteExt};
use serde_json::Value;
use slint::{ComponentHandle, SharedString};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::DictationWindow;
use crate::bar::activity::{ActivityAction, ActivityEntry};
use crate::core::{self, Task, files, hyprland, launch, paths, settings, windows};
use crate::platform::{self, LayerSpec, with_spec};

const RATE: usize = 16_000;
const SECOND: usize = RATE * 2;
const FRAME: usize = 480; // 30 ms loudness frames
const CARD_WIDTH: i32 = 400;
const DOCK_SNAP: i32 = 24;
const SPACING_SMALL: i32 = 8;

/// `cmd`, ended with the shell should it die first, awaited on the loop; its stdio goes on
/// what this returns.
fn with_pdeathsig(mut cmd: Command) -> async_process::Command {
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    core::adopt(cmd)
}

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

#[derive(Clone, Copy, PartialEq)]
enum Preparing {
    None,
    Downloading(f32),
    Loading,
}

#[derive(Clone, PartialEq, Default)]
enum Phase {
    #[default]
    Idle,
    Listening {
        preparing: Preparing,
        settled: String,
        pending: String,
        level: f32,
    },
    Finishing {
        settled: String,
        pending: String,
        type_request: Option<bool>,
    },
    Ready {
        text: String,
    },
    Releasing {
        text: String,
    },
    Typing {
        text: String,
    },
}

impl Phase {
    fn wanted(&self) -> bool {
        !matches!(self, Phase::Idle | Phase::Typing { .. })
    }
}

#[derive(Clone, PartialEq, Default)]
enum ServerState {
    #[default]
    Stopped,
    Downloading,
    Starting,
    Ready,
    Failed(String),
}

#[derive(Default)]
struct Server {
    state: ServerState,
    model: Option<PathBuf>,
    port: u16,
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
struct DragState {
    start_right: i32,
    start_top: i32,
    cur_right: i32,
    cur_top: i32,
}

#[derive(Default)]
struct State {
    phase: Phase,
    editing: bool,
    edit_epoch: i32,
    generation: u64,
    server: Server,
    session: Option<ActiveSession>,
    type_task: Option<Task>,
    quiet_timer: slint::Timer,
    held_timer: slint::Timer,
    type_timer: slint::Timer,
    window: Option<DictationWindow>,
    output: String,
    spot: Option<(i32, i32)>,
    spot_loaded: bool,
    drag: Option<DragState>,
    listeners: Vec<Rc<dyn Fn()>>,
}

thread_local! { static STATE: RefCell<State> = RefCell::default(); }
fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn debug_dir() -> PathBuf {
    let base = paths::own_runtime_dir();
    let dir = base.join("dictation");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn state_path() -> PathBuf {
    paths::data_dir().join("dictation.json")
}

fn load_spot() -> Option<(i32, i32)> {
    let v: Value = serde_json::from_str(&fs::read_to_string(state_path()).ok()?).ok()?;
    Some((v["right"].as_f64()?.round() as i32, v["top"].as_f64()?.round() as i32))
}

fn save_spot(spot: Option<(i32, i32)>) {
    let path = state_path();
    let json = spot.map_or_else(|| "{}".into(), |(r, t)| serde_json::json!({ "right": r, "top": t }).to_string());
    if let Err(e) = files::write_atomic(&path, json) {
        eprintln!("speshell: could not save {}: {e}", path.display());
    }
}

fn focused_screen() -> String {
    let s = hyprland::focused_monitor();
    if !s.is_empty() { s } else { platform::outputs().into_iter().next().map_or_default(|o| o.0) }
}

fn dock_coords(screen: &str) -> (i32, i32, bool) {
    let (sw, sh) = platform::screen_size((!screen.is_empty()).then_some(screen));
    let bar = &settings::get().bar;
    let dock_right = ((sw as f32) * (100 - bar.width) as f32 / 200.0).round().max(SPACING_SMALL as f32) as i32;
    let bar_at_top = bar.position != settings::BarPosition::Bottom;
    let dock_top = if bar_at_top { SPACING_SMALL } else { (sh - bar.height as i32 - 200 - SPACING_SMALL).max(SPACING_SMALL) };
    (dock_right, dock_top, bar_at_top)
}

fn layer_spec_for(screen: &str, spot: Option<(i32, i32)>, keyboard: KeyboardInteractivity) -> LayerSpec {
    let (sw, sh) = platform::screen_size((!screen.is_empty()).then_some(screen));
    let (dock_right, _, bar_at_top) = dock_coords(screen);
    let (anchor, margin) = match spot {
        Some((r, t)) => (Anchor::TOP | Anchor::RIGHT, (t.clamp(0, (sh - 120).max(0)), r.clamp(0, (sw - CARD_WIDTH).max(0)), 0, 0)),
        None if bar_at_top => (Anchor::TOP | Anchor::RIGHT, (SPACING_SMALL, dock_right, 0, 0)),
        None => (Anchor::BOTTOM | Anchor::RIGHT, (0, dock_right, SPACING_SMALL, 0)),
    };
    LayerSpec {
        namespace: "speshell-dictation".into(),
        layer: Layer::Overlay,
        anchor,
        margin,
        keyboard,
        output: (!screen.is_empty()).then_some(screen.to_string()),
        ..Default::default()
    }
}

fn wanted_keyboard(phase: &Phase, editing: bool) -> KeyboardInteractivity {
    match phase {
        Phase::Releasing { .. } => KeyboardInteractivity::Exclusive,
        Phase::Ready { .. } if editing => KeyboardInteractivity::Exclusive,
        _ => KeyboardInteractivity::None,
    }
}

fn ensure_window() -> DictationWindow {
    if let Some(w) = with(|s| s.window.as_ref().map(ComponentHandle::clone_strong)) {
        return w;
    }
    let (screen, spot, kb) = with(|s| {
        if !s.spot_loaded {
            s.spot = load_spot();
            s.spot_loaded = true;
        }
        (s.output.clone(), s.spot, wanted_keyboard(&s.phase, s.editing))
    });
    let made = with_spec(layer_spec_for(&screen, spot, kb), || DictationWindow::new().expect("dictation window"));
    windows::add("dictation", windows::Win::Dictation(made.clone_strong()));
    with(|s| s.window = Some(made.clone_strong()));
    made
}

fn sync_window() {
    let (wanted, releasing, editing, screen, spot, kb) =
        with(|s| (s.phase.wanted(), matches!(s.phase, Phase::Releasing { .. }), s.editing, s.output.clone(), s.spot, wanted_keyboard(&s.phase, s.editing)));
    if !wanted {
        if let Some(w) = with(|s| s.window.as_ref().map(ComponentHandle::clone_strong)) {
            w.set_shown(false);
            if let Some(a) = platform::adapter_of(w.window()) {
                a.update_spec(|spec| spec.keyboard = KeyboardInteractivity::None);
            }
            let _ = w.hide();
        }
        return;
    }
    let w = ensure_window();
    let spec = layer_spec_for(&screen, spot, kb);
    if let Some(a) = platform::adapter_of(w.window()) {
        a.update_spec(|s| {
            s.anchor = spec.anchor;
            s.margin = spec.margin;
            s.keyboard = spec.keyboard;
            s.output = spec.output;
        });
    }
    if !w.window().is_visible() {
        w.set_shown(false);
        let _ = w.show();
        slint::Timer::single_shot(Duration::from_millis(25), || {
            if with(|s| s.phase.wanted())
                && let Some(w) = with(|s| s.window.as_ref().map(ComponentHandle::clone_strong))
            {
                w.set_shown(true);
            }
        });
    } else {
        w.set_shown(true);
    }
    if releasing {
        w.invoke_focus_key_catcher();
    } else if editing {
        w.invoke_focus_editor();
    }
}

fn publish() {
    let (phase_str, prep_str, prog, settled, pending, text, level, editing, epoch, can_copy) = with(|s| {
        let can_copy = platform::data_control_supported() || launch::has_command("wl-copy");
        match &s.phase {
            Phase::Idle => ("idle", "", 0.0, String::new(), String::new(), String::new(), 0.0, false, s.edit_epoch, can_copy),
            Phase::Listening { preparing, settled, pending, level } => {
                let (ps, pr) = match *preparing {
                    Preparing::None => ("", 0.0),
                    Preparing::Downloading(p) => ("downloading", p),
                    Preparing::Loading => ("loading", 0.0),
                };
                ("listening", ps, pr, settled.clone(), pending.clone(), String::new(), *level, false, s.edit_epoch, can_copy)
            }
            Phase::Finishing { settled, pending, .. } => {
                ("finishing", "", 0.0, settled.clone(), pending.clone(), String::new(), 0.0, false, s.edit_epoch, can_copy)
            }
            Phase::Ready { text } => ("ready", "", 0.0, String::new(), String::new(), text.clone(), 0.0, s.editing, s.edit_epoch, can_copy),
            Phase::Releasing { text } => ("releasing", "", 0.0, String::new(), String::new(), text.clone(), 0.0, false, s.edit_epoch, can_copy),
            Phase::Typing { text } => ("typing", "", 0.0, String::new(), String::new(), text.clone(), 0.0, false, s.edit_epoch, can_copy),
        }
    });
    let (settled, pending, text): (SharedString, SharedString, SharedString) = (settled.into(), pending.into(), text.into());
    windows::publish("dictation.state", move |w| {
        let g = w.global::<crate::Dictation>();
        g.set_phase(phase_str.into());
        g.set_preparing(prep_str.into());
        g.set_download_progress(prog);
        g.set_settled(settled.clone());
        g.set_pending(pending.clone());
        g.set_text(text.clone());
        g.set_level(level);
        g.set_editing(editing);
        g.set_edit_epoch(epoch);
        g.set_can_copy(can_copy);
    });
    sync_window();
    for f in STATE.with(|s| s.borrow().listeners.clone()) {
        f();
    }
}

fn publish_level(level: f32) {
    let changed = with(|s| {
        if let Phase::Listening { level: c, .. } = &mut s.phase
            && (*c - level).abs() >= 0.005
        {
            *c = level;
            true
        } else {
            false
        }
    });
    if changed && let Some(w) = with(|s| s.window.as_ref().map(ComponentHandle::clone_strong)) {
        w.global::<crate::Dictation>().set_level(level);
    }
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
    with(|s| match &s.phase {
        Phase::Idle => None,
        Phase::Listening { preparing, .. } => Some(entry(
            "active",
            match preparing {
                Preparing::Downloading(_) => "Downloading the speech model…",
                Preparing::Loading => "Loading the speech model…",
                Preparing::None => "Listening…",
            },
            "audio-input",
            &[("finish", "Stop"), ("cancel", "Discard")],
        )),
        Phase::Finishing { .. } => Some(entry("busy", "Transcribing…", "loader", &[])),
        Phase::Ready { .. } => Some(entry("active", "Ready to type", "keyboard", &[("type", "Type it out"), ("cancel", "Discard")])),
        Phase::Releasing { .. } | Phase::Typing { .. } => Some(entry("busy", "Typing…", "loader", &[])),
    })
}

pub fn panel_detail() -> &'static str {
    with(|s| match s.phase {
        Phase::Listening { .. } => "Click to stop",
        Phase::Ready { .. } => "Click to type it out",
        _ => "",
    })
}

pub fn on_change(f: impl Fn() + 'static) {
    with(|s| s.listeners.push(Rc::new(f)));
}

// ── whisper-server lifecycle ─────────────────────────────────────────────────

fn read_server_failure(log_path: &Path) -> String {
    match fs::read_to_string(log_path).ok().and_then(|t| t.lines().rev().find(|l| !l.trim().is_empty()).map(|l| l.trim().to_string())) {
        Some(line) => format!("The speech server stopped: {line}"),
        None => "The speech server stopped.".into(),
    }
}

fn take_server() -> Option<Child> {
    with(|s| {
        s.server.idle_timer.stop();
        s.server.prepare_task = None;
        s.server.exit_watch = None;
        s.server.state = ServerState::Stopped;
        s.server.model = None;
        s.server.port = 0;
        s.server.child.take()
    })
}

fn stop_server_now() {
    stop_child_async(take_server(), libc::SIGTERM, Duration::from_secs(2));
}

fn schedule_idle_unload() {
    if !with(|s| s.server.state != ServerState::Stopped || s.server.child.is_some()) {
        return;
    }
    let mins = settings::get().tools.dictation_idle_minutes;
    if mins <= 0 {
        return stop_server_now();
    }
    with(|s| {
        s.server.idle_timer.start(slint::TimerMode::SingleShot, Duration::from_secs(mins as u64 * 60), || {
            if !with(|s| matches!(s.phase, Phase::Listening { .. } | Phase::Finishing { .. })) {
                stop_server_now();
            }
        })
    });
}

fn prepare_server(model: PathBuf) {
    let reuse = with(|s| {
        s.server.idle_timer.stop();
        let alive = s.server.child.as_mut().is_none_or(|c| c.try_status().ok().flatten().is_none());
        s.server.model.as_ref() == Some(&model) && alive && matches!(s.server.state, ServerState::Downloading | ServerState::Starting | ServerState::Ready)
    });
    if reuse {
        match with(|s| s.server.state.clone()) {
            ServerState::Ready => on_server_ready(),
            ServerState::Starting => set_preparing(Preparing::Loading),
            ServerState::Downloading => set_preparing(Preparing::Downloading(0.0)),
            _ => {}
        }
        return;
    }
    stop_server_now();
    let log_path = debug_dir().join("server.log");
    with(|s| s.server.model = Some(model.clone()));
    let task = core::spawn(async move {
        if !model.is_file() {
            with(|s| s.server.state = ServerState::Downloading);
            set_preparing(Preparing::Downloading(0.0));
            if let Err(err) = model::download(&model, |p| set_preparing(Preparing::Downloading(p))).await {
                return server_failed(err);
            }
        }
        with(|s| s.server.state = ServerState::Starting);
        set_preparing(Preparing::Loading);
        let Ok(probe) = std::net::TcpListener::bind("127.0.0.1:0") else {
            return server_failed("Couldn't pick a local port for whisper-server.".into());
        };
        let port = probe.local_addr().map_or(0, |a| a.port());
        drop(probe);
        let Ok(log_out) = File::create(&log_path) else {
            return server_failed("Couldn't open whisper-server log.".into());
        };
        let Ok(log_err) = log_out.try_clone() else {
            return server_failed("Couldn't open whisper-server log.".into());
        };
        let mut cmd = Command::new("whisper-server");
        cmd.args(["-m"]).arg(&model).args(["--host", "127.0.0.1", "--port", &port.to_string(), "-sns"]);
        let mut child = match with_pdeathsig(cmd).stdin(Stdio::null()).stdout(log_out).stderr(log_err).spawn() {
            Ok(c) => c,
            Err(e) => return server_failed(format!("Couldn't start whisper-server: {e}")),
        };
        let (pid, exit) = (child.id(), child.status());
        with(|s| {
            s.server.port = port;
            s.server.child = Some(child);
        });
        loop {
            if with(|s| s.server.child.as_mut().is_none_or(|c| c.try_status().ok().flatten().is_some())) {
                return server_failed(read_server_failure(&log_path));
            }
            if whisper::ready(port).await {
                with(|s| {
                    s.server.state = ServerState::Ready;
                    s.server.prepare_task = None;
                });
                watch_server_exit(exit, pid, log_path);
                return on_server_ready();
            }
            async_io::Timer::after(Duration::from_millis(100)).await;
        }
    });
    with(|s| s.server.prepare_task = Some(task));
}

/// Fails what waits on the server should it stop: `exit` resolves as server `pid` ends.
fn watch_server_exit(exit: impl std::future::Future<Output = io::Result<std::process::ExitStatus>> + 'static, pid: u32, log_path: PathBuf) {
    let task = core::spawn(async move {
        let _ = exit.await;
        if with(|s| s.server.child.as_ref().is_some_and(|c| c.id() == pid)) {
            drop(with(|s| s.server.child.take()));
            let msg = read_server_failure(&log_path);
            with(|s| {
                s.server.state = ServerState::Failed(msg.clone());
                s.server.model = None;
                s.server.port = 0;
                s.server.exit_watch = None;
            });
            if with(|s| matches!(s.phase, Phase::Listening { .. } | Phase::Finishing { .. })) {
                fail(msg);
            }
        }
    });
    with(|s| s.server.exit_watch = Some(task));
}

fn set_preparing(next: Preparing) {
    let changed = with(|s| {
        if let Phase::Listening { preparing, .. } = &mut s.phase
            && *preparing != next
        {
            *preparing = next;
            true
        } else {
            false
        }
    });
    if changed {
        publish();
    }
}

fn server_failed(msg: String) {
    if let Some(mut c) = take_server() {
        let _ = c.kill();
    }
    with(|s| s.server.state = ServerState::Failed(msg.clone()));
    if with(|s| matches!(s.phase, Phase::Listening { .. } | Phase::Finishing { .. })) {
        fail(msg);
    }
}

fn on_server_ready() {
    let (listening, finishing, generation, rec_done) = with(|s| {
        (
            matches!(s.phase, Phase::Listening { .. }),
            matches!(s.phase, Phase::Finishing { .. }),
            s.generation,
            s.session.as_ref().is_some_and(|ses| ses.recording.eof),
        )
    });
    if listening {
        set_preparing(Preparing::None);
        start_live_steps(generation);
    } else if finishing && rec_done {
        run_final_pass(generation);
    }
}

// ── Microphone capture via pw-record ─────────────────────────────────────────

fn start_recorder(generation: u64) -> Result<Recording, String> {
    let err = || "Couldn't record the microphone.".to_string();
    let mut cmd = Command::new("pw-record");
    cmd.args(["--raw", &format!("--rate={RATE}"), "--channels=1", "--format=s16", "-"]);
    let mut child = with_pdeathsig(cmd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_| err())?;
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
                        .map(|b| {
                            let v = i16::from_le_bytes([b[0], b[1]]) as f64;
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
            (
                matches!(s.phase, Phase::Listening { .. }) && ses.recording.pcm.is_empty(),
                matches!(s.phase, Phase::Finishing { .. }) && s.server.state == ServerState::Ready,
            )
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

fn start_live_steps(generation: u64) {
    if with(|s| s.session.as_ref().is_some_and(|ses| ses.generation == generation && ses.step_task.is_some())) {
        return;
    }
    let task = core::spawn(async move {
        loop {
            let job = with(|s| {
                if !matches!(s.phase, Phase::Listening { .. }) || s.server.state != ServerState::Ready {
                    return None;
                }
                let ses = s.session.as_mut().filter(|ses| ses.generation == generation)?;
                let (length, now) = (ses.recording.pcm.len() as f64 / SECOND as f64, Instant::now());
                if ses.stream.passed_at.is_some_and(|t| now.duration_since(t) < Duration::from_millis(600)) || length - ses.stream.heard < 0.4 {
                    return None;
                }
                let threshold = speech_threshold(&ses.recording.loudness);
                if ses.stream.pending.is_empty() && speech_seconds(&ses.recording.loudness, threshold, ses.stream.heard) < 0.1 {
                    ses.stream.trim(&ses.recording.loudness, threshold, length);
                    return None;
                }
                let heard_speech = speech_seconds(&ses.recording.loudness, threshold, ses.stream.offset);
                if heard_speech < 1.0 {
                    return None;
                }
                ses.stream.passed_at = Some(now);
                ses.stream.heard = length;
                let start_byte = ((ses.stream.offset * RATE as f64) as usize * 2).min(ses.recording.pcm.len());
                let lang = if ses.stream.language.is_empty() { "auto".into() } else { ses.stream.language.clone() };
                Some((s.server.port, ses.recording.pcm[start_byte..].to_vec(), lang, ses.stream.prompt(), heard_speech, length))
            });
            let Some((port, pcm_slice, lang, prompt, heard_speech, length)) = job else {
                if with(|s| !matches!(s.phase, Phase::Listening { .. }) || s.generation != generation) {
                    return;
                }
                async_io::Timer::after(Duration::from_millis(100)).await;
                continue;
            };
            match transcribe(port, &pcm_slice, &lang, &prompt).await {
                Ok(result) => {
                    let changed = with(|s| {
                        if !matches!(s.phase, Phase::Listening { .. }) || s.generation != generation {
                            return false;
                        }
                        let Some((st, pd)) = s.session.as_mut().and_then(|ses| ses.stream.apply_pass(&result, heard_speech, length)) else { return false };
                        if let Phase::Listening { settled, pending, .. } = &mut s.phase {
                            *settled = st;
                            *pending = pd;
                        }
                        true
                    });
                    if changed {
                        publish();
                    }
                }
                Err(err) => {
                    if with(|s| matches!(s.phase, Phase::Listening { .. }) && s.generation == generation) {
                        fail(err);
                    }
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
        if !matches!(s.phase, Phase::Finishing { .. }) || s.generation != generation || s.server.state != ServerState::Ready {
            return None;
        }
        let ses = s.session.as_mut().filter(|ses| ses.step_task.is_none())?;
        Some((
            s.server.port,
            ses.recording.pcm.clone(),
            ses.recording.loudness.clone(),
            ses.stream.language.clone(),
            ses.stream.languages.clone(),
            ses.stream.vocabulary.clone(),
        ))
    });
    let Some((port, pcm, loudness, language, languages, vocabulary)) = job else { return };
    let task = core::spawn(async move {
        if speech_seconds(&loudness, speech_threshold(&loudness), 0.0) < 0.3 {
            return finish_with_text(generation, String::new());
        }
        let mut lang = if language.is_empty() { "auto".to_string() } else { language };
        let mut result = match transcribe(port, &pcm, &lang, &vocabulary).await {
            Ok(v) => v,
            Err(err) => {
                if with(|s| s.generation == generation) {
                    fail(err);
                }
                return;
            }
        };
        let code = language_code(result["language"].as_str().unwrap_or(""));
        if lang == "auto" && !languages.is_empty() && !languages.iter().any(|l| l == code) {
            lang = closest_language(code, &languages);
            result = match transcribe(port, &pcm, &lang, &vocabulary).await {
                Ok(v) => v,
                Err(err) => {
                    if with(|s| s.generation == generation) {
                        fail(err);
                    }
                    return;
                }
            };
        }
        let text = text_of(&words_of(&result, 0.0));
        write_debug_log(&pcm, &lang, code, &text);
        finish_with_text(generation, text);
    });
    with(|s| {
        if let Some(ses) = s.session.as_mut().filter(|ses| ses.generation == generation) {
            ses.step_task = Some(task);
        }
    });
}

fn write_debug_log(pcm: &[u8], language: &str, detected: &str, text: &str) {
    let dir = debug_dir();
    let _ = fs::write(dir.join("last.wav"), encode_wav(pcm));
    let history = dir.join("log");
    let mut lines: Vec<String> = fs::read_to_string(&history).ok().map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default();
    if lines.len() >= 50 {
        lines.drain(..lines.len() - 49);
    }
    lines.push(format!(
        "{} lang={language} detected={} text={text}",
        chrono::Local::now().format("%H:%M:%S"),
        if detected.is_empty() { "-" } else { detected }
    ));
    let _ = fs::write(history, format!("{}\n", lines.join("\n")));
}

fn finish_with_text(generation: u64, text: String) {
    let request = with(|s| {
        let Phase::Finishing { type_request, .. } = s.phase else { return None };
        if s.generation != generation {
            return None;
        }
        s.session = None;
        Some(type_request)
    });
    let Some(request) = request else { return };
    if text.is_empty() {
        return end();
    }
    with(|s| {
        s.editing = false;
        s.edit_epoch = s.edit_epoch.wrapping_add(1);
        s.phase = Phase::Ready { text };
    });
    publish();
    if let Some(wait_for_keys) = request {
        type_out(wait_for_keys);
    }
}

// ── Public actions ───────────────────────────────────────────────────────────

pub fn toggle(wait_for_keys: bool) {
    match with(|s| match &mut s.phase {
        Phase::Idle => 1,
        Phase::Listening { .. } => 2,
        Phase::Finishing { type_request, .. } => {
            *type_request = Some(wait_for_keys);
            0
        }
        Phase::Ready { .. } => 3,
        _ => 0,
    }) {
        1 => start_dictation(),
        2 => stop(),
        3 => type_out(wait_for_keys),
        _ => {}
    }
}

fn start_dictation() {
    if !with(|s| matches!(s.phase, Phase::Idle)) {
        return;
    }
    let cfg = settings::get().tools.clone();
    let model = model::resolve(&cfg.dictation_model);
    let languages: Vec<String> = cfg.dictation_languages.split(',').filter(|c| !c.is_empty()).map(str::to_string).collect();
    let generation = with(|s| {
        s.generation = s.generation.wrapping_add(1);
        s.output = focused_screen();
        s.editing = false;
        s.generation
    });
    let recording = match start_recorder(generation) {
        Ok(r) => r,
        Err(err) => return fail(err),
    };
    with(|s| {
        s.session = Some(ActiveSession { generation, recording, stream: StreamState::new(languages, cfg.dictation_vocabulary), step_task: None });
        s.phase = Phase::Listening { preparing: Preparing::None, settled: String::new(), pending: String::new(), level: 0.0 };
    });
    publish();
    prepare_server(model);
}

pub fn stop() {
    let (generation, rec_child, rec_eof, server_ready) = with(|s| {
        let Phase::Listening { settled, pending, .. } = &s.phase else { return (0, None, false, false) };
        s.phase = Phase::Finishing { settled: settled.clone(), pending: pending.clone(), type_request: None };
        let (child, eof) = match s.session.as_mut() {
            Some(ses) => {
                ses.step_task = None;
                (ses.recording.child.take(), ses.recording.eof)
            }
            None => (None, true),
        };
        (s.generation, child, eof, s.server.state == ServerState::Ready)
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

pub fn cancel() {
    if with(|s| matches!(s.phase, Phase::Idle)) {
        return;
    }
    let (rec_child, cancel_dl) = with(|s| (s.session.take().and_then(|mut ses| ses.recording.child.take()), s.server.state == ServerState::Downloading));
    stop_child_async(rec_child, libc::SIGINT, Duration::from_secs(1));
    if cancel_dl {
        stop_server_now();
    }
    end();
}

pub fn type_out(wait_for_keys: bool) {
    if !with(|s| matches!(&s.phase, Phase::Ready { text } if !text.trim().is_empty())) {
        return;
    }
    if !wait_for_keys {
        return type_now();
    }
    with(|s| {
        if let Phase::Ready { text } = &s.phase {
            s.editing = false;
            s.phase = Phase::Releasing { text: text.clone() };
            s.quiet_timer.start(slint::TimerMode::SingleShot, Duration::from_millis(500), type_now);
            s.held_timer.start(slint::TimerMode::SingleShot, Duration::from_secs(10), keep_text);
        }
    });
    publish();
}

fn keys_down() {
    with(|s| {
        if matches!(s.phase, Phase::Releasing { .. }) {
            s.quiet_timer.stop();
        }
    });
}
fn keys_up() {
    if with(|s| matches!(s.phase, Phase::Releasing { .. })) {
        type_now();
    }
}

fn keep_text() {
    if with(|s| {
        let Phase::Releasing { text } = &s.phase else { return false };
        s.quiet_timer.stop();
        s.held_timer.stop();
        s.phase = Phase::Ready { text: text.clone() };
        true
    }) {
        publish();
    }
}

fn type_now() {
    let text = with(|s| {
        let text = match &s.phase {
            Phase::Ready { text } | Phase::Releasing { text } => text.clone(),
            _ => return None,
        };
        s.quiet_timer.stop();
        s.held_timer.stop();
        s.editing = false;
        s.phase = Phase::Typing { text: text.clone() };
        Some(text)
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
            cmd.arg("-").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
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
            s.generation == generation && matches!(s.phase, Phase::Typing { .. })
        }) {
            return;
        }
        if ok {
            return end();
        }
        with(|s| {
            if let Phase::Typing { text } = &s.phase {
                s.phase = Phase::Ready { text: text.clone() };
            }
        });
        crate::notifications::notice("dictation", "Dictation failed", "Couldn't type the text; copy it from the card.", false, false);
        publish();
    });
    with(|s| s.type_task = Some(task));
}

fn copy_text() {
    let Some(text) = with(|s| match &s.phase {
        Phase::Ready { text } => Some(text.clone()),
        _ => None,
    }) else {
        return;
    };
    if !crate::clipboard::copy_text(&text)
        && launch::has_command("wl-copy")
        && let Ok(mut child) = core::command("wl-copy").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
    {
        let _ = slint::spawn_local(async move {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes()).await;
            }
            let _ = child.status().await;
        });
    }
    end();
}

fn set_text(text: String) {
    with(|s| {
        if let Phase::Ready { text: cur } = &mut s.phase {
            *cur = text;
        }
    });
}

fn set_editing(editing: bool) {
    if with(|s| {
        let n = editing && matches!(s.phase, Phase::Ready { .. });
        let ch = s.editing != n;
        s.editing = n;
        ch
    }) {
        publish();
    }
}

fn drag_start() {
    with(|s| {
        let (dock_r, dock_t, _) = dock_coords(&s.output);
        let (r, t) = s.spot.unwrap_or((dock_r, dock_t));
        s.drag = Some(DragState { start_right: r, start_top: t, cur_right: r, cur_top: t });
    });
}

fn drag_move(dx: f32, dy: f32) {
    let updated = with(|s| {
        let drag = s.drag.as_mut()?;
        let (sw, sh) = platform::screen_size((!s.output.is_empty()).then_some(s.output.as_str()));
        let right = (drag.start_right - dx.round() as i32).clamp(0, (sw - CARD_WIDTH).max(0));
        let top = (drag.start_top + dy.round() as i32).clamp(0, (sh - 120).max(0));
        if (right, top) == (drag.cur_right, drag.cur_top) {
            return None;
        }
        drag.cur_right = right;
        drag.cur_top = top;
        s.spot = Some((right, top));
        Some((s.output.clone(), s.spot, wanted_keyboard(&s.phase, s.editing)))
    });
    if let Some((screen, spot, kb)) = updated
        && let Some(w) = with(|s| s.window.as_ref().map(ComponentHandle::clone_strong))
        && let Some(a) = platform::adapter_of(w.window())
    {
        let spec = layer_spec_for(&screen, spot, kb);
        a.update_spec(|s| {
            s.anchor = spec.anchor;
            s.margin = spec.margin;
        });
    }
}

fn drag_end() {
    let (screen, spot, kb) = with(|s| {
        let Some(drag) = s.drag.take() else { return (String::new(), None, KeyboardInteractivity::None) };
        let (dock_r, dock_t, _) = dock_coords(&s.output);
        let near = (drag.cur_right - dock_r).abs() < DOCK_SNAP && (drag.cur_top - dock_t).abs() < DOCK_SNAP;
        s.spot = if near { None } else { Some((drag.cur_right, drag.cur_top)) };
        save_spot(s.spot);
        (s.output.clone(), s.spot, wanted_keyboard(&s.phase, s.editing))
    });
    if let Some(w) = with(|s| s.window.as_ref().map(ComponentHandle::clone_strong))
        && let Some(a) = platform::adapter_of(w.window())
    {
        let spec = layer_spec_for(&screen, spot, kb);
        a.update_spec(|s| {
            s.anchor = spec.anchor;
            s.margin = spec.margin;
        });
    }
}

fn fail(message: String) {
    stop_child_async(with(|s| s.session.take().and_then(|mut ses| ses.recording.child.take())), libc::SIGINT, Duration::from_secs(1));
    crate::notifications::notice("dictation", "Dictation failed", &message, false, false);
    end();
}

fn end() {
    with(|s| {
        s.quiet_timer.stop();
        s.held_timer.stop();
        s.type_timer.stop();
        s.type_task = None;
        s.session = None;
        s.editing = false;
        s.phase = Phase::Idle;
    });
    publish();
    schedule_idle_unload();
}

pub fn start() {
    windows::publish("dictation.actions", |w| {
        let g = w.global::<crate::Dictation>();
        g.on_stop(stop);
        g.on_cancel(cancel);
        g.on_copy(copy_text);
        g.on_type_out(type_out);
        g.on_set_text(|t| set_text(t.into()));
        g.on_set_editing(set_editing);
        g.on_keys_down(keys_down);
        g.on_keys_up(keys_up);
        g.on_keep_text(keep_text);
        g.on_drag_start(drag_start);
        g.on_drag_move(drag_move);
        g.on_drag_end(drag_end);
    });
    publish();
    platform::on_closed(|closed| {
        if with(|s| s.window.as_ref().is_some_and(|w| std::ptr::eq(w.window(), closed)) && s.phase.wanted()) {
            with(|s| s.output.clear());
            sync_window();
        }
    });
    platform::on_exit(|| {
        for mut c in [with(|s| s.session.take().and_then(|mut ses| ses.recording.child.take())), take_server()].into_iter().flatten() {
            let _ = c.kill();
        }
    });
}
