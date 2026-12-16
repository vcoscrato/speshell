//! The greetd login screen running in a private Wayland session.

mod greetd;

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use serde_json::{Value, json};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::core::{desktop, files, hyprland, windows};
use crate::lock::{
    pam::{self, Secret},
    screen,
};
use crate::platform;
use crate::themes::{self, fx, palette};
use greetd::{Client, Request, Response};

const STATE_DIR: &str = "/var/lib/speshell";
const SESSIONS: &str = "/usr/share/wayland-sessions";
const REST_AFTER_MS: u32 = 30_000;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Phase {
    #[default]
    Idle,
    Checking,
    Prompt,
    Starting,
    Launching,
}

struct User {
    name: String,
    label: String,
}

#[derive(Clone)]
struct Session {
    id: String,
    name: String,
    command: Vec<String>,
    desktop: String,
}

enum Step {
    Begin { serial: u64, user: String, password: Option<Secret> },
    Answer { serial: u64, answer: Secret },
    Cancel,
    Start { serial: u64, cmd: Vec<String>, env: Vec<String> },
}

#[derive(Default)]
struct State {
    users: Vec<User>,
    sessions: Vec<Session>,
    user: usize,
    session: usize,
    phase: Phase,
    serial: u64,
    prompt: String,
    prompt_visible: bool,
    message: String,
    message_is_error: bool,
    failures: i32,
    steps: Option<async_channel::Sender<Step>>,
    leave: slint::Timer,
    minute: slint::Timer,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}
fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn read_users() -> Vec<User> {
    let text = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            let uid: u32 = fields.get(2)?.parse().ok()?;
            let shell = fields.get(6)?.trim();
            if !(1000..60000).contains(&uid) || shell.ends_with("nologin") || shell.ends_with("false") {
                return None;
            }
            let full = fields[4].split(',').next().unwrap_or("").trim();
            Some(User { name: fields[0].to_string(), label: if full.is_empty() { fields[0] } else { full }.to_string() })
        })
        .collect()
}

fn read_sessions() -> Vec<Session> {
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(SESSIONS).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "desktop")).collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|path| {
            let id = path.file_stem()?.to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&path).ok()?;
            let f = desktop::fields(&text);
            if f.get("NoDisplay") == Some(&"true") || f.get("Hidden") == Some(&"true") {
                return None;
            }
            let command = desktop::exec_argv(f.get("Exec").copied()?);
            (!command.is_empty()).then(|| Session {
                name: f.get("Name").copied().filter(|s| !s.is_empty()).unwrap_or(&id).to_string(),
                desktop: f.get("DesktopNames").copied().unwrap_or("").trim_end_matches(';').replace(';', ":"),
                id,
                command,
            })
        })
        .collect()
}

fn read_json(path: &Path) -> Value {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

fn remembered() -> (String, String) {
    let v = read_json(&Path::new(STATE_DIR).join("greeter/state.json"));
    let text = |key: &str| v[key].as_str().unwrap_or_default().to_string();
    (text("user"), text("session"))
}

fn remember(user: &str, session: &str) {
    let path = Path::new(STATE_DIR).join("greeter/state.json");
    if let Err(e) = files::write_atomic(&path, json!({ "user": user, "session": session }).to_string()) {
        eprintln!("speshell-greeter: {}: {e}", path.display());
    }
}

fn user_theme(user: &str) -> themes::Active {
    let v = if user.is_empty() || user.contains('/') { Value::Null } else { read_json(&Path::new(STATE_DIR).join("theme").join(user).join("theme.json")) };
    let colors = v["colors"].as_object().into_iter().flatten().filter_map(|(k, c)| Some((k.as_str(), c.as_str()?)));
    let palette = palette::from_colors(colors);
    let id = v["theme"].as_str().filter(|t| !t.is_empty()).unwrap_or("cosmos");
    let effects = match v.get("effects") {
        Some(named) => named.as_str(),
        None => Some(id),
    };
    themes::Active {
        id: id.to_string(),
        fx_palette: fx::palette::Palette::from(&palette),
        palette,
        effects: effects
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
            .and_then(fx::Theme::named)
            .filter(|_| themes::effects_can_draw()),
        wallpaper: v["wallpaper"]
            .as_str()
            .filter(|w| !w.is_empty())
            .map(PathBuf::from)
            .filter(|w| w.is_file())
            .or_else(|| themes::library::Library::scan().wallpaper_for(id, &themes::library::Saved::default())),
    }
}

fn send(step: Step) {
    with(|s| {
        if let Some(steps) = &s.steps {
            let _ = steps.try_send(step);
        }
    });
}

fn current(serial: u64) -> bool {
    with(|s| s.serial == serial)
}

fn unavailable(s: &State) -> &'static str {
    if s.users.is_empty() {
        "No account here can log in."
    } else if s.sessions.is_empty() {
        "No Wayland session is installed."
    } else {
        ""
    }
}

fn submit(output: &str, text: SharedString) {
    let step = with(|s| {
        if !unavailable(s).is_empty() {
            return None;
        }
        let step = match s.phase {
            Phase::Idle => {
                s.serial += 1;
                Step::Begin { serial: s.serial, user: s.users[s.user].name.clone(), password: (!text.is_empty()).then(|| Secret::new(&text)) }
            }
            Phase::Prompt if !text.is_empty() => Step::Answer { serial: s.serial, answer: Secret::new(&text) },
            _ => return None,
        };
        s.message.clear();
        (s.phase, s.message_is_error) = (Phase::Checking, false);
        Some(step)
    });
    drop(text);
    if let Some(step) = step {
        screen::clear_draft(output);
        publish();
        send(step);
    }
}

fn reset() {
    let open = with(|s| {
        s.leave.stop();
        s.prompt.clear();
        s.message.clear();
        (s.serial, s.message_is_error) = (s.serial + 1, false);
        std::mem::replace(&mut s.phase, Phase::Idle) != Phase::Idle
    });
    if open {
        send(Step::Cancel);
    }
    publish();
}

fn cancel(output: &str) {
    screen::clear_draft(output);
    if matches!(with(|s| s.phase), Phase::Checking | Phase::Prompt) {
        reset();
    }
}

fn said(serial: u64, text: &str, error: bool) {
    if !current(serial) || text.trim().is_empty() {
        return;
    }
    with(|s| {
        pam::append_line(&mut s.message, text);
        s.message_is_error |= error;
    });
    publish();
}

fn asks(serial: u64, prompt: &str, visible: bool) {
    if !current(serial) {
        return;
    }
    with(|s| (s.phase, s.prompt, s.prompt_visible) = (Phase::Prompt, pam::clean_prompt(prompt), visible));
    publish();
    screen::focus_card();
}

fn refused(serial: u64, auth: bool, description: &str) {
    if !current(serial) {
        return;
    }
    with(|s| {
        s.prompt.clear();
        (s.phase, s.serial, s.failures, s.message_is_error) = (Phase::Idle, s.serial + 1, s.failures + 1, true);
        if !auth {
            s.message = format!("Could not log in: {description}");
        } else if s.message.is_empty() {
            s.message = "Wrong password".to_string();
        }
    });
    screen::clear_draft("");
    publish();
}

fn ready(serial: u64) {
    if !current(serial) {
        return;
    }
    with(|s| {
        s.prompt.clear();
        s.message.clear();
        (s.phase, s.message_is_error) = (Phase::Starting, false);
    });
    publish();
    let fade = if fx::host::frame_rate().is_some() { Duration::from_millis(320) } else { Duration::ZERO };
    with(|s| s.leave.start(slint::TimerMode::SingleShot, fade, move || launch(serial)));
}

fn launch(serial: u64) {
    let picked = with(|s| {
        if s.serial != serial || s.phase != Phase::Starting {
            return None;
        }
        s.phase = Phase::Launching;
        Some((s.users[s.user].name.clone(), s.sessions[s.session].clone()))
    });
    let Some((user, session)) = picked else { return };
    publish();
    remember(&user, &session.id);
    let env = vec![
        "XDG_SESSION_TYPE=wayland".to_string(),
        format!("XDG_SESSION_DESKTOP={}", session.id),
        format!("XDG_CURRENT_DESKTOP={}", if session.desktop.is_empty() { &session.id } else { &session.desktop }),
    ];
    let mut cmd = session.command;
    if cmd.first().and_then(|arg| Path::new(arg).file_name()).is_some_and(|name| name == "start-hyprland" || name == "Hyprland")
        && Path::new("/run/systemd/journal/stdout").exists()
        && crate::core::launch::has_command("systemd-cat")
    {
        cmd.splice(..0, ["systemd-cat", "-t", "speshell-session", "--"].map(String::from));
    }
    send(Step::Start { serial, cmd, env });
}

async fn converse(steps: async_channel::Receiver<Step>) {
    let mut greetd = Client::default();
    let mut open = false;
    while let Ok(step) = steps.recv().await {
        match step {
            Step::Begin { serial, user, password } => {
                if open {
                    let _ = greetd.send(Request::CancelSession).await;
                }
                if !current(serial) {
                    open = false;
                    continue;
                }
                let reply = greetd.send(Request::CreateSession { username: user }).await;
                open = follow(&mut greetd, serial, password, reply).await;
            }
            Step::Answer { serial, answer } if open && current(serial) => {
                let reply = greetd.send(Request::Answer(Some(answer))).await;
                open = follow(&mut greetd, serial, None, reply).await;
            }
            Step::Cancel if open => {
                let _ = greetd.send(Request::CancelSession).await;
                open = false;
            }
            Step::Start { serial, cmd, env } if open && current(serial) => match greetd.send(Request::StartSession { cmd, env }).await {
                Ok(Response::Success) => {
                    screen::release_all();
                    let _ = slint::quit_event_loop();
                    return;
                }
                Ok(Response::Error { description, .. }) => {
                    let _ = greetd.send(Request::CancelSession).await;
                    open = false;
                    refused(serial, false, &description);
                }
                Ok(_) => {
                    let _ = greetd.send(Request::CancelSession).await;
                    open = false;
                    refused(serial, false, "greetd asked something more");
                }
                Err(e) => {
                    open = false;
                    refused(serial, false, &e);
                }
            },
            _ => {}
        }
    }
}

async fn follow(greetd: &mut Client, serial: u64, mut password: Option<Secret>, mut reply: Result<Response, String>) -> bool {
    loop {
        if !current(serial) {
            let _ = greetd.send(Request::CancelSession).await;
            return false;
        }
        match reply {
            Ok(Response::Success) => {
                ready(serial);
                return true;
            }
            Ok(Response::Auth { question: false, error, message, .. }) => {
                said(serial, &message, error);
                reply = greetd.send(Request::Answer(None)).await;
            }
            Ok(Response::Auth { visible, message, .. }) => match password.take() {
                Some(password) => reply = greetd.send(Request::Answer(Some(password))).await,
                None => {
                    asks(serial, &message, visible);
                    return true;
                }
            },
            Ok(Response::Error { auth, description }) => {
                let _ = greetd.send(Request::CancelSession).await;
                refused(serial, auth, &description);
                return false;
            }
            Err(e) => {
                refused(serial, false, &e);
                return false;
            }
        }
    }
}

fn pick_user(index: i32) {
    let picked = with(|s| {
        if matches!(s.phase, Phase::Starting | Phase::Launching) {
            return None;
        }
        let i = usize::try_from(index).ok().filter(|&i| i < s.users.len() && i != s.user)?;
        s.user = i;
        Some(s.users[i].name.clone())
    });
    if let Some(user) = picked {
        themes::put_on(user_theme(&user));
        reset();
    }
}

fn pick_session(index: i32) {
    with(|s| {
        if !matches!(s.phase, Phase::Starting | Phase::Launching)
            && let Some(i) = usize::try_from(index).ok().filter(|&i| i < s.sessions.len())
        {
            s.session = i;
        }
    });
    publish();
}

fn power(action: &str) {
    if matches!(with(|s| s.phase), Phase::Starting | Phase::Launching) {
        return;
    }
    let (method, failure) = match action {
        "sleep" => ("Suspend", "Could not suspend the system."),
        "restart" => ("Reboot", "Could not restart the system."),
        "poweroff" => ("PowerOff", "Could not power off the system."),
        _ => return,
    };
    let _ = slint::spawn_local(async move {
        if let Err(e) = crate::power::session::manager(method).await {
            with(|s| (s.message, s.message_is_error) = (if e.is_empty() { failure.to_string() } else { e }, true));
            publish();
        }
    });
}

fn publish() {
    let (user, session, phase, prompt, visible, message, error, failures, leaving) = with(|s| {
        let why = unavailable(s);
        (
            if s.users.is_empty() { -1 } else { s.user as i32 },
            if s.sessions.is_empty() { -1 } else { s.session as i32 },
            SharedString::from(match s.phase {
                Phase::Idle => "idle",
                Phase::Checking => "checking",
                Phase::Prompt => "prompt",
                Phase::Starting | Phase::Launching => "unlocking",
            }),
            SharedString::from(s.prompt.as_str()),
            s.prompt_visible,
            SharedString::from(if why.is_empty() { s.message.as_str() } else { why }),
            !why.is_empty() || s.message_is_error,
            s.failures,
            matches!(s.phase, Phase::Starting | Phase::Launching),
        )
    });
    windows::publish("greeter", move |w| {
        if let windows::Win::Gate(w) = w {
            crate::slint_set!(w.global::<crate::GateState>(),
                set_user => user, set_session => session, set_phase => phase.clone(), set_prompt => prompt.clone(),
                set_prompt_visible => visible, set_message => message.clone(), set_message_is_error => error,
                set_failures => failures, set_leaving => leaving,
            );
        }
    });
}

fn tick() {
    let (hour_turn, minute_turn, date, next) = screen::clock();
    windows::publish("greeter.time", move |w| {
        if let windows::Win::Gate(w) = w {
            crate::slint_set!(w.global::<crate::GateState>(), set_hour_turn => hour_turn, set_minute_turn => minute_turn, set_date => date.clone());
        }
    });
    with(|s| s.minute.start(slint::TimerMode::SingleShot, next, tick));
}

pub fn start() {
    crate::components::icons::start();
    hyprland::start();
    crate::input::start();
    let (users, sessions, (last_user, last_session)) = (read_users(), read_sessions(), remembered());
    let user = users.iter().position(|u| u.name == last_user).unwrap_or(0);
    let session = sessions.iter().position(|s| s.id == last_session).or_else(|| sessions.iter().position(|s| s.id == "hyprland")).unwrap_or(0);
    themes::put_on(user_theme(users.get(user).map_or("", |u| u.name.as_str())));
    let user_labels = Rc::new(VecModel::from(users.iter().map(|u| SharedString::from(u.label.as_str())).collect::<Vec<_>>()));
    let session_names = Rc::new(VecModel::from(sessions.iter().map(|s| SharedString::from(s.name.as_str())).collect::<Vec<_>>()));
    let (steps, heard) = async_channel::unbounded();
    with(|s| (s.users, s.sessions, s.user, s.session, s.steps) = (users, sessions, user, session, Some(steps)));
    let _ = slint::spawn_local(converse(heard));
    windows::publish("greeter.actions", move |w| {
        if let windows::Win::Gate(w) = w {
            crate::slint_set!(w.global::<crate::GateState>(),
                set_login => true, set_users => ModelRc::from(user_labels.clone()), set_sessions => ModelRc::from(session_names.clone()),
                on_submit => |o, t| submit(&o, t), on_cancel => |o| cancel(&o),
                on_claim => |o, t| { let _ = slint::invoke_from_event_loop(move || screen::claim(&o, &t)); },
                on_pick_user => pick_user, on_pick_session => pick_session, on_power => |a| power(&a),
            );
        }
    });
    let caps = |on: bool| {
        windows::publish("greeter.caps", move |w| {
            if let windows::Win::Gate(w) = w {
                w.global::<crate::GateState>().set_caps_lock(on);
            }
        })
    };
    caps(platform::caps_lock());
    platform::on_caps_lock(caps);
    tick();
    publish();
    screen::use_kind(screen::Kind::Login);
    themes::on_change(screen::retheme);
    platform::on_outputs_changed(|| screen::follow_outputs(true));
    platform::on_closed(screen::closed);
    screen::show();
    hyprland::on_focus_changed(|| screen::claim(&hyprland::focused_monitor(), ""));
    if hyprland::running() {
        let _ = slint::spawn_local(async {
            let monitors = hyprland::json("monitors").await;
            if let Some(name) = monitors.as_array().and_then(|ms| ms.iter().find(|m| m["focused"] == true)).and_then(|m| m["name"].as_str()) {
                screen::claim(name, "");
            }
        });
    }
    platform::watch_idle(REST_AFTER_MS, |idle| {
        let _ = slint::invoke_from_event_loop(move || screen::rest(idle));
    });
}
