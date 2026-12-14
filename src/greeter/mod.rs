//! The greetd login screen runs in a private Wayland session.
//! It reads no config.ini and nothing in anyone's home. It wears
//! the theme speshell-greeter-theme copied for the account picked to /var/lib/speshell, lists
//! the accounts and the Wayland sessions, asks for the password on the gate the lock screen
//! shows, and talks to greetd itself. It remembers the account and the session for next
//! time, and starts nothing the login screen doesn't need: no notifications, tray, polkit
//! agent, power or settings.

mod greetd;

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use serde_json::{Value, json};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::core::{files, hyprland, windows};
use crate::lock::{pam::Secret, screen};
use crate::platform;
use crate::themes::{self, fx, palette};
use greetd::{Client, Request, Response};

const STATE_DIR: &str = "/var/lib/speshell";
const SESSIONS: &str = "/usr/share/wayland-sessions";
/// How long the login screen sits untouched before the clock face holds still, so it idles
/// with no frames at all.
const REST_AFTER_MS: u32 = 30_000;

/// Where the login is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    /// Waiting for the password, or Enter on an empty field.
    Idle,
    /// greetd and PAM are at work.
    Checking,
    /// PAM asked something more (a one-time code, a password after an empty Enter); what is
    /// typed answers it.
    Prompt,
    /// greetd took the login: all but the wallpaper fades.
    Starting,
    /// greetd starts the session once the login screen has gone.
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

/// What the conversation with greetd does next.
enum Step {
    /// Logs `user` in, the password answering PAM's first question when one was typed.
    Begin { serial: u64, user: String, password: Option<Secret> },
    /// Answers what PAM asked.
    Answer { serial: u64, answer: Secret },
    /// Drops the login under way.
    Cancel,
    /// Starts the session.
    Start { serial: u64, cmd: Vec<String>, env: Vec<String> },
}

struct State {
    users: Vec<User>,
    sessions: Vec<Session>,
    user: usize,
    session: usize,
    phase: Phase,
    /// The login's number: what greetd says of an older one is dropped.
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
    static STATE: RefCell<State> = RefCell::new(State {
        users: Vec::new(),
        sessions: Vec::new(),
        user: 0,
        session: 0,
        phase: Phase::Idle,
        serial: 0,
        prompt: String::new(),
        prompt_visible: false,
        message: String::new(),
        message_is_error: false,
        failures: 0,
        steps: None,
        leave: slint::Timer::default(),
        minute: slint::Timer::default(),
    });
}

// ── Accounts, sessions, what was picked last ──

/// People's accounts in /etc/passwd: a regular uid and a shell to log in with.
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

/// A desktop entry's Exec as arguments, by the spec's quoting: spaces split words, double
/// quotes keep one together, a backslash in them takes the next character as it is, and
/// field codes, as %f, go.
fn exec_arguments(value: &str) -> Vec<String> {
    let mut text = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        let unescaped = match (c, chars.peek()) {
            ('\\', Some('s')) => Some(' '),
            ('\\', Some('n')) => Some('\n'),
            ('\\', Some('r')) => Some('\r'),
            ('\\', Some('t')) => Some('\t'),
            ('\\', Some('\\')) => Some('\\'),
            _ => None,
        };
        match unescaped {
            Some(u) => {
                chars.next();
                text.push(u);
            }
            None => text.push(c),
        }
    }
    let (mut words, mut word, mut quoted) = (Vec::new(), None::<String>, false);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' if !quoted => words.extend(word.take()),
            '"' => {
                quoted = !quoted;
                word.get_or_insert_with(String::new);
            }
            '\\' if quoted => word.get_or_insert_with(String::new).push(chars.next().unwrap_or('\\')),
            c => word.get_or_insert_with(String::new).push(c),
        }
    }
    words.extend(word);
    words.into_iter().filter(|w| !(w.len() == 2 && w.starts_with('%') && w.as_bytes()[1].is_ascii_alphabetic())).map(|w| w.replace("%%", "%")).collect()
}

/// The Wayland sessions installed, as desktop entries, by file name.
fn read_sessions() -> Vec<Session> {
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(SESSIONS).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "desktop")).collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|path| {
            let id = path.file_stem()?.to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&path).ok()?;
            let mut entry = Session { id: id.clone(), name: id, command: Vec::new(), desktop: String::new() };
            let (mut group, mut hidden) = ("", false);
            for line in text.lines().map(|l| l.trim_end_matches('\r')) {
                if line.starts_with('[') {
                    group = line;
                    continue;
                }
                match line.split_once('=').filter(|_| group == "[Desktop Entry]") {
                    Some(("Name", v)) => entry.name = v.to_string(),
                    Some(("Exec", v)) => entry.command = exec_arguments(v),
                    Some(("DesktopNames", v)) => entry.desktop = v.trim_end_matches(';').replace(';', ":"),
                    Some(("NoDisplay" | "Hidden", "true")) => hidden = true,
                    _ => {}
                }
            }
            (!hidden && !entry.command.is_empty()).then_some(entry)
        })
        .collect()
}

fn read_json(path: &Path) -> Value {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// The account and the session picked last time.
fn remembered() -> (String, String) {
    let v = read_json(&Path::new(STATE_DIR).join("greeter/state.json"));
    let text = |key: &str| v[key].as_str().unwrap_or_default().to_string();
    (text("user"), text("session"))
}

/// Remembers the account and the session for next time, before greetd starts it.
fn remember(user: &str, session: &str) {
    let path = Path::new(STATE_DIR).join("greeter/state.json");
    if let Err(e) = files::write_atomic(&path, json!({ "user": user, "session": session }).to_string()) {
        eprintln!("speshell-greeter: {}: {e}", path.display());
    }
}

/// The theme `user` last wore, as speshell-greeter-theme copied it: its colors over Cosmos's,
/// its effects among the shipped ones, its wallpaper, else the theme's own; Cosmos for an
/// account without one.
fn user_theme(user: &str) -> themes::Active {
    let v = if user.is_empty() || user.contains('/') { Value::Null } else { read_json(&Path::new(STATE_DIR).join("theme").join(user).join("theme.json")) };
    let colors = v["colors"].as_object().into_iter().flatten().filter_map(|(k, c)| Some((k.as_str(), c.as_str()?)));
    let palette = palette::from_colors(colors);
    let id = v["theme"].as_str().filter(|t| !t.is_empty()).unwrap_or("cosmos");
    // An entry for effects names them, or none; without one the theme's own.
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

// ── The login ──

fn send(step: Step) {
    STATE.with(|s| {
        if let Some(steps) = &s.borrow().steps {
            let _ = steps.try_send(step);
        }
    });
}

fn current(serial: u64) -> bool {
    STATE.with(|s| s.borrow().serial == serial)
}

/// Why no one can log in, once the accounts and sessions are read; "" when someone can.
fn unavailable(s: &State) -> &'static str {
    if s.users.is_empty() {
        "No account here can log in."
    } else if s.sessions.is_empty() {
        "No Wayland session is installed."
    } else {
        ""
    }
}

/// What was typed on `output`'s screen: the password, which begins a login (Enter on an empty
/// field lets PAM say what it wants), or the answer PAM waits for.
fn submit(output: &str, text: SharedString) {
    let step = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !unavailable(&s).is_empty() {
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
        s.phase = Phase::Checking;
        s.message.clear();
        s.message_is_error = false;
        Some(step)
    });
    drop(text);
    if let Some(step) = step {
        screen::clear_draft(output);
        publish();
        send(step);
    }
}

/// Drops the login under way, as when another account is picked or Escape is pressed.
fn reset() {
    let open = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.leave.stop();
        s.serial += 1;
        s.prompt.clear();
        s.message.clear();
        s.message_is_error = false;
        std::mem::replace(&mut s.phase, Phase::Idle) != Phase::Idle
    });
    if open {
        send(Step::Cancel);
    }
    publish();
}

fn cancel(output: &str) {
    screen::clear_draft(output);
    if matches!(STATE.with(|s| s.borrow().phase), Phase::Checking | Phase::Prompt) {
        reset();
    }
}

/// PAM said something: each line it says this time stays, as faillock's lockout and its wait.
fn said(serial: u64, text: &str, error: bool) {
    if !current(serial) || text.trim().is_empty() {
        return;
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !s.message.is_empty() {
            s.message.push('\n');
        }
        s.message.push_str(text.trim());
        s.message_is_error |= error;
    });
    publish();
}

/// PAM asks something the password didn't answer.
fn asks(serial: u64, prompt: &str, visible: bool) {
    if !current(serial) {
        return;
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.phase = Phase::Prompt;
        s.prompt = prompt.trim().trim_end_matches(':').trim().to_string();
        s.prompt_visible = visible;
    });
    publish();
    screen::focus_card();
}

/// The login failed: what PAM said outranks greetd's word for it.
fn refused(serial: u64, auth: bool, description: &str) {
    if !current(serial) {
        return;
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.phase = Phase::Idle;
        s.serial += 1;
        s.prompt.clear();
        s.failures += 1;
        if !auth {
            s.message = format!("Could not log in: {description}");
        } else if s.message.is_empty() {
            // greetd's word for it is PAM's "Authentication failure".
            s.message = "Wrong password".to_string();
        }
        s.message_is_error = true;
    });
    screen::clear_draft("");
    publish();
}

/// greetd took the login: the gate fades, then greetd is asked to start the session.
fn ready(serial: u64) {
    if !current(serial) {
        return;
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.phase = Phase::Starting;
        s.prompt.clear();
        s.message.clear();
        s.message_is_error = false;
    });
    publish();
    // The gate's fade (Theme.anim × 1.5) and a frame, as the lock's.
    let fade = if fx::host::frame_rate().is_some() { Duration::from_millis(320) } else { Duration::ZERO };
    STATE.with(|s| s.borrow().leave.start(slint::TimerMode::SingleShot, fade, move || launch(serial)));
}

fn launch(serial: u64) {
    let picked = STATE.with(|s| {
        let mut s = s.borrow_mut();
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
    // Keep compositor startup logs off the login VT while greetd hands the seat over.
    if cmd.first().and_then(|arg| Path::new(arg).file_name()).is_some_and(|name| name == "start-hyprland" || name == "Hyprland")
        && Path::new("/run/systemd/journal/stdout").exists()
        && crate::core::launch::has_command("systemd-cat")
    {
        cmd.splice(..0, ["systemd-cat", "-t", "speshell-session", "--"].map(String::from));
    }
    send(Step::Start { serial, cmd, env });
}

/// Talks to greetd, one step at a time, until the session starts.
async fn converse(steps: async_channel::Receiver<Step>) {
    let mut greetd = Client::default();
    // Whether greetd holds a login of ours, to drop before another.
    let mut open = false;
    while let Ok(step) = steps.recv().await {
        match step {
            Step::Begin { serial, user, password } => {
                if open {
                    let _ = greetd.send(Request::CancelSession).await;
                }
                let reply = greetd.send(Request::CreateSession { username: user }).await;
                open = follow(&mut greetd, serial, password, reply).await;
            }
            Step::Answer { serial, answer } if open => {
                let reply = greetd.send(Request::Answer(Some(answer))).await;
                open = follow(&mut greetd, serial, None, reply).await;
            }
            Step::Cancel if open => {
                let _ = greetd.send(Request::CancelSession).await;
                open = false;
            }
            Step::Start { serial, cmd, env } if open => match greetd.send(Request::StartSession { cmd, env }).await {
                // greetd starts the session once the login screen has gone.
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
                Ok(_) => refused(serial, false, "greetd asked something more"),
                Err(e) => {
                    open = false;
                    refused(serial, false, &e);
                }
            },
            _ => {}
        }
    }
}

/// Follows greetd's replies until PAM asks the user something or the login is decided:
/// what PAM says is shown and gone past, and its first question takes the password typed.
/// Returns whether greetd still holds the login.
async fn follow(greetd: &mut Client, serial: u64, mut password: Option<Secret>, mut reply: Result<Response, String>) -> bool {
    loop {
        if !current(serial) {
            // Dropped meanwhile, for another account or by Escape: greetd drops it too.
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

// ── The rest of the card ──

fn pick_user(index: i32) {
    let picked = STATE.with(|s| {
        let mut s = s.borrow_mut();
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
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(i) = usize::try_from(index).ok().filter(|&i| i < s.sessions.len()) {
            s.session = i;
        }
    });
    publish();
}

/// Sleep, restart or power off, asked of logind, which polkit lets the login screen's seat do.
fn power(action: &str) {
    let (method, failure) = match action {
        "sleep" => ("Suspend", "Could not suspend the system."),
        "restart" => ("Reboot", "Could not restart the system."),
        "poweroff" => ("PowerOff", "Could not power off the system."),
        _ => return,
    };
    let _ = slint::spawn_local(async move {
        if let Err(e) = crate::power::session::manager(method).await {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.message = if e.is_empty() { failure.to_string() } else { e };
                s.message_is_error = true;
            });
            publish();
        }
    });
}

// ── What the screens show ──

fn publish() {
    let (user, session, phase, prompt, visible, message, error, failures, leaving) = STATE.with(|s| {
        let s = s.borrow();
        let why = unavailable(&s);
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
        if let windows::Win::Greeter(w) = w {
            let g = w.global::<crate::Greeter>();
            g.set_user(user);
            g.set_session(session);
            g.set_phase(phase.clone());
            g.set_prompt(prompt.clone());
            g.set_prompt_visible(visible);
            g.set_message(message.clone());
            g.set_message_is_error(error);
            g.set_failures(failures);
            g.set_leaving(leaving);
        }
    });
}

/// The time and date the gate shows, set now and at each minute's turn.
fn tick() {
    let (hour_turn, minute_turn, date, next) = screen::clock();
    windows::publish("greeter.time", move |w| {
        if let windows::Win::Greeter(w) = w {
            let g = w.global::<crate::Greeter>();
            g.set_hour_turn(hour_turn);
            g.set_minute_turn(minute_turn);
            g.set_date(date.clone());
        }
    });
    STATE.with(|s| s.borrow().minute.start(slint::TimerMode::SingleShot, next, tick));
}

/// Starts the login screen: Hyprland and the keyboard layouts, the account's theme, a screen
/// on every output, and the conversation with greetd.
pub fn start() {
    crate::components::icons::start();
    hyprland::start();
    crate::input::start();
    let users = read_users();
    let sessions = read_sessions();
    let (last_user, last_session) = remembered();
    let user = users.iter().position(|u| u.name == last_user).unwrap_or(0);
    let session = sessions.iter().position(|s| s.id == last_session).or_else(|| sessions.iter().position(|s| s.id == "hyprland")).unwrap_or(0);
    themes::put_on(user_theme(users.get(user).map_or("", |u| u.name.as_str())));
    let user_labels = Rc::new(VecModel::from(users.iter().map(|u| SharedString::from(u.label.as_str())).collect::<Vec<_>>()));
    let session_names = Rc::new(VecModel::from(sessions.iter().map(|s| SharedString::from(s.name.as_str())).collect::<Vec<_>>()));
    let (steps, heard) = async_channel::unbounded();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.users = users;
        s.sessions = sessions;
        s.user = user;
        s.session = session;
        s.steps = Some(steps);
    });
    let _ = slint::spawn_local(converse(heard));
    windows::publish("greeter.actions", move |w| {
        if let windows::Win::Greeter(w) = w {
            let g = w.global::<crate::Greeter>();
            g.set_users(ModelRc::from(user_labels.clone()));
            g.set_sessions(ModelRc::from(session_names.clone()));
            g.on_submit(|output, text| submit(&output, text));
            g.on_cancel(|output| cancel(&output));
            // After the click that claims: Slint can't move the focus while it hands it out.
            g.on_claim(|output, typed| {
                let _ = slint::invoke_from_event_loop(move || screen::claim(&output, &typed));
            });
            g.on_pick_user(pick_user);
            g.on_pick_session(pick_session);
            g.on_power(|action| power(&action));
        }
    });
    let caps = |on: bool| {
        windows::publish("greeter.caps", move |w| {
            if let windows::Win::Greeter(w) = w {
                w.global::<crate::Greeter>().set_caps_lock(on);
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
    // The card goes to the screen Hyprland has focused, where the pointer is, once it says and
    // whenever the pointer moves to another, as with Speshell; elsewhere a click brings it.
    hyprland::on_focus_changed(|| screen::claim(&hyprland::focused_monitor(), ""));
    if hyprland::running() {
        let _ = slint::spawn_local(async {
            let monitors = hyprland::json("monitors").await;
            if let Some(name) = monitors.as_array().and_then(|ms| ms.iter().find(|m| m["focused"] == true)).and_then(|m| m["name"].as_str()) {
                screen::claim(name, "");
            }
        });
    }
    // After the Wayland event that tells it: the field taking the keys back asks the platform
    // for a text input.
    platform::watch_idle(REST_AFTER_MS, |idle| {
        let _ = slint::invoke_from_event_loop(move || screen::rest(idle));
    });
}
