//! Speshell's polkit agent: when something asks for a password, as pkexec does, a prompt
//! over the focused screen. It registers as its session's authentication agent with polkit
//! (`org.freedesktop.PolicyKit1`), and checks the password through polkit's own helper,
//! `polkit-agent-helper-1`, with the request's cookie: over polkit's socket where the helper
//! is socket-activated, else as a child of the shell. A wrong password asks again; Cancel or
//! Escape, or polkit cancelling, ends the request. Requests that come while one shows wait
//! their turn. It runs while config.ini is invalid too.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    io::Write,
    os::unix::net::UnixStream,
    path::Path,
    process::Stdio,
};

use async_io::Async;
use futures_lite::{AsyncBufReadExt, AsyncRead, StreamExt, io::BufReader};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::pam::{self, Secret};
use crate::PolkitWindow;
use crate::core::{self, Task, bus, hyprland, windows};
use crate::platform::{self, LayerSpec, with_spec};

const AUTHORITY: &str = "org.freedesktop.PolicyKit1";
const AUTHORITY_PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
const AGENT_PATH: &str = "/org/speshell/PolicyKit1/AuthenticationAgent";
const HELPER_SOCKET: &str = "/run/polkit/agent-helper.socket";
const HELPERS: [&str; 2] = ["/usr/lib/polkit-1/polkit-agent-helper-1", "/usr/libexec/polkit-agent-helper-1"];

/// How a request ends, as polkit hears it.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
enum Refusal {
    #[zbus(error)]
    ZBus(zbus::Error),
    Failed(String),
    Cancelled(String),
}

/// A request from polkit: what asks, who may answer, and where its answer goes.
struct Request {
    cookie: String,
    message: String,
    uids: Vec<u32>,
    done: async_channel::Sender<Result<(), Refusal>>,
}

/// The helper checking one attempt; what it says is read on the loop until it drops.
struct Helper {
    serial: u64,
    input: Input,
    _reading: Task,
}

enum Input {
    /// Its stdin, and the child: killed if it still runs as it drops, and reaped on the loop.
    Pipe {
        stdin: std::fs::File,
        _child: async_process::Child,
    },
    Socket(UnixStream),
}

impl Helper {
    fn send(&mut self, answer: &Secret) -> std::io::Result<()> {
        let out: &mut dyn Write = match &mut self.input {
            Input::Pipe { stdin, .. } => stdin,
            Input::Socket(stream) => stream,
        };
        out.write_all(answer.bytes())?;
        out.write_all(b"\n")?;
        out.flush()
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        if let Input::Socket(stream) = &self.input {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// Where an attempt is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The helper is starting; nothing asked yet.
    Starting,
    /// The helper asks; the screen waits for the answer.
    Asking,
    /// The answer is being checked.
    Checking,
    /// The helper couldn't check at all; only Cancel is left.
    Failed,
}

/// The request on screen.
struct Flow {
    request: Request,
    /// Who may answer: uid, account name, full name.
    identities: Vec<(u32, String, String)>,
    identity: usize,
    helper: Option<Helper>,
    step: Step,
    prompt: String,
    prompt_visible: bool,
    note: String,
    note_is_error: bool,
    /// Whether this attempt got an answer, so a helper that fails straight away isn't run
    /// again and again.
    answered: bool,
}

#[derive(Default)]
enum Registration {
    #[default]
    Waiting,
    Registered(String),
    Refused(String),
}

#[derive(Default)]
struct Agent {
    queue: VecDeque<Request>,
    flow: Option<Flow>,
    window: Option<PolkitWindow>,
    serial: u64,
    failures: i32,
    registration: Registration,
}

thread_local! {
    static AGENT: RefCell<Agent> = RefCell::default();
}

/// The object polkit calls.
struct Listener;

#[zbus::interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Listener {
    async fn begin_authentication(
        &self,
        _action_id: String,
        message: String,
        _icon_name: String,
        _details: HashMap<String, String>,
        cookie: String,
        identities: Vec<(String, HashMap<String, OwnedValue>)>,
    ) -> Result<(), Refusal> {
        // Users, and the members of admin groups, each once.
        let mut uids: Vec<u32> = Vec::new();
        for (kind, details) in &identities {
            let id = |key| details.get(key).and_then(|v| u32::try_from(v).ok());
            let found = match kind.as_str() {
                "unix-user" => id("uid").into_iter().collect(),
                "unix-group" => id("gid").map(pam::group_members).unwrap_or_default(),
                _ => Vec::new(),
            };
            for uid in found {
                if !uids.contains(&uid) {
                    uids.push(uid);
                }
            }
        }
        let (done, answer) = async_channel::bounded(1);
        let request = Request { cookie, message, uids, done };
        if slint::invoke_from_event_loop(move || take(request)).is_err() {
            return Err(Refusal::Failed("The agent is stopping.".into()));
        }
        answer.recv().await.unwrap_or_else(|_| Err(Refusal::Cancelled("Dismissed.".into())))
    }

    async fn cancel_authentication(&self, cookie: String) {
        let _ = slint::invoke_from_event_loop(move || cancelled(&cookie));
    }
}

/// A request came: it shows at once, or after those before it.
fn take(request: Request) {
    let idle = AGENT.with(|a| {
        let mut a = a.borrow_mut();
        a.queue.push_back(request);
        a.flow.is_none()
    });
    if idle {
        next();
    }
}

/// Shows the next request, or lets the window go when none waits. While the session is
/// locked, requests wait: the prompt never competes with the lock for the keyboard.
fn next() {
    if crate::lock::locked() {
        close_window();
        return;
    }
    loop {
        let Some(request) = AGENT.with(|a| a.borrow_mut().queue.pop_front()) else {
            close_window();
            return;
        };
        let me = unsafe { libc::getuid() };
        let mut identities: Vec<(u32, String, String)> =
            request.uids.iter().filter_map(|&uid| pam::user_by_uid(uid).map(|(name, full)| (uid, name, full))).collect();
        // The user's own account first, when it may answer.
        identities.sort_by_key(|(uid, ..)| *uid != me);
        if identities.is_empty() {
            let _ = request.done.try_send(Err(Refusal::Failed("No user here may answer this request.".into())));
            continue;
        }
        let flow = Flow {
            request,
            identities,
            identity: 0,
            helper: None,
            step: Step::Starting,
            prompt: String::new(),
            prompt_visible: false,
            note: String::new(),
            note_is_error: false,
            answered: false,
        };
        AGENT.with(|a| a.borrow_mut().flow = Some(flow));
        open_window();
        attempt();
        return;
    }
}

/// Starts the helper for the identity picked, for one attempt.
fn attempt() {
    let started = AGENT.with(|a| {
        let mut a = a.borrow_mut();
        a.serial += 1;
        let serial = a.serial;
        let flow = a.flow.as_mut()?;
        flow.helper = None;
        flow.step = Step::Starting;
        flow.answered = false;
        let user = flow.identities[flow.identity].1.clone();
        Some(match spawn_helper(&user, &flow.request.cookie, serial) {
            Ok(helper) => {
                flow.helper = Some(helper);
                true
            }
            Err(e) => {
                eprintln!("speshell: polkit helper: {e}");
                flow.step = Step::Failed;
                flow.note = "Could not start checking the password.".into();
                flow.note_is_error = true;
                false
            }
        })
    });
    if started.is_some() {
        publish();
    }
}

/// What the helper said, line by line.
enum Line {
    Asks(String, bool),
    Said(String, bool),
    Done(bool),
}

fn parse(line: &str) -> Line {
    let line = unescape(line);
    for (head, asks, flag) in
        [("PAM_PROMPT_ECHO_OFF ", true, false), ("PAM_PROMPT_ECHO_ON ", true, true), ("PAM_ERROR_MSG ", false, true), ("PAM_TEXT_INFO ", false, false)]
    {
        if let Some(rest) = line.strip_prefix(head) {
            return if asks { Line::Asks(rest.to_string(), flag) } else { Line::Said(rest.to_string(), flag) };
        }
    }
    Line::Done(line.starts_with("SUCCESS"))
}

/// Undoes the C escapes the helper writes its lines with (g_strescape).
fn unescape(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut bytes = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push_str(&String::from_utf8_lossy(&std::mem::take(&mut bytes)));
            out.push(c);
            continue;
        }
        match chars.next() {
            Some(d @ '0'..='7') => {
                let mut value = d.to_digit(8).unwrap_or(0);
                for _ in 0..2 {
                    match chars.peek().and_then(|c| c.to_digit(8)) {
                        Some(v) => {
                            value = value * 8 + v;
                            chars.next();
                        }
                        None => break,
                    }
                }
                // Octal escapes are the bytes of characters past ASCII.
                bytes.push(value as u8);
            }
            Some(e) => {
                out.push_str(&String::from_utf8_lossy(&std::mem::take(&mut bytes)));
                out.push(match e {
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'v' => '\u{b}',
                    other => other,
                });
            }
            None => {}
        }
    }
    out.push_str(&String::from_utf8_lossy(&bytes));
    out
}

/// Starts polkit's helper for `user` with the request's cookie: over its socket when polkit
/// runs it socket-activated, else as a child. Its lines come back to `heard`.
fn spawn_helper(user: &str, cookie: &str, serial: u64) -> std::io::Result<Helper> {
    if Path::new(HELPER_SOCKET).exists() {
        match UnixStream::connect(HELPER_SOCKET) {
            Ok(mut stream) => {
                stream.write_all(format!("{user}\n{cookie}\n").as_bytes())?;
                let reading = read_lines(Async::new(stream.try_clone()?)?, serial);
                return Ok(Helper { serial, input: Input::Socket(stream), _reading: reading });
            }
            Err(e) => eprintln!("speshell: polkit helper socket: {e}; running the helper instead"),
        }
    }
    let path = HELPERS.iter().find(|p| Path::new(p).exists()).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no polkit-agent-helper-1"))?;
    let mut child = core::command(path).arg(user).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn()?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take().and_then(core::writer), child.stdout.take()) else {
        return Err(std::io::Error::other("no pipes to the polkit helper"));
    };
    // The cookie on stdin, where other processes can't see it.
    stdin.write_all(format!("{cookie}\n").as_bytes())?;
    let reading = read_lines(stdout, serial);
    Ok(Helper { serial, input: Input::Pipe { stdin, _child: child }, _reading: reading })
}

fn read_lines(from: impl AsyncRead + Unpin + 'static, serial: u64) -> Task {
    core::spawn(async move {
        let mut lines = BufReader::new(from).lines();
        while let Some(Ok(line)) = lines.next().await {
            let line = parse(line.trim_end_matches('\n'));
            let ended = matches!(line, Line::Done(_));
            heard(serial, line);
            if ended {
                return;
            }
        }
        heard(serial, Line::Done(false));
    })
}

fn heard(serial: u64, line: Line) {
    let current = AGENT.with(|a| a.borrow().flow.as_ref().and_then(|f| f.helper.as_ref()).is_some_and(|h| h.serial == serial));
    if !current {
        return;
    }
    match line {
        Line::Asks(prompt, visible) => AGENT.with(|a| {
            if let Some(flow) = a.borrow_mut().flow.as_mut() {
                flow.step = Step::Asking;
                flow.prompt = prompt.trim().trim_end_matches(':').trim().to_string();
                flow.prompt_visible = visible;
            }
        }),
        // Each line stays, as faillock's lockout and the wait after it.
        Line::Said(text, error) => AGENT.with(|a| {
            if let Some(flow) = a.borrow_mut().flow.as_mut() {
                if !flow.note.is_empty() {
                    flow.note.push('\n');
                }
                flow.note.push_str(text.trim());
                flow.note_is_error |= error;
            }
        }),
        Line::Done(true) => return finish(Ok(())),
        Line::Done(false) => {
            let again = AGENT.with(|a| {
                let mut a = a.borrow_mut();
                let a = &mut *a;
                let Some(flow) = a.flow.as_mut() else { return false };
                flow.helper = None;
                if !flow.answered {
                    flow.step = Step::Failed;
                    if flow.note.is_empty() || !flow.note_is_error {
                        flow.note = "Could not check the password.".into();
                    }
                    flow.note_is_error = true;
                    return false;
                }
                a.failures += 1;
                // An error the helper gave, as faillock's lockout, says why; else it was the
                // password, before anything else it said.
                if !flow.note_is_error {
                    flow.note = if flow.note.is_empty() { "Wrong password, try again".into() } else { format!("Wrong password, try again\n{}", flow.note) };
                }
                flow.note_is_error = true;
                true
            });
            if again {
                // The note stays through the next attempt's start.
                let note = AGENT.with(|a| a.borrow().flow.as_ref().map(|f| (f.note.clone(), f.note_is_error)));
                attempt();
                if let Some((note, error)) = note {
                    AGENT.with(|a| {
                        if let Some(flow) = a.borrow_mut().flow.as_mut()
                            && flow.step != Step::Failed
                        {
                            flow.note = note;
                            flow.note_is_error = error;
                        }
                    });
                }
            }
        }
    }
    publish();
}

/// The password, or another answer, typed in the prompt.
fn submit(text: SharedString) {
    if let Some(w) = AGENT.with(|a| a.borrow().window.as_ref().map(|w| w.clone_strong())) {
        w.set_draft("".into());
    }
    if text.is_empty() {
        return;
    }
    let answer = Secret::new(&text);
    drop(text);
    let sent = AGENT.with(|a| {
        let mut a = a.borrow_mut();
        let Some(flow) = a.flow.as_mut().filter(|f| f.step == Step::Asking) else { return false };
        let Some(helper) = flow.helper.as_mut() else { return false };
        match helper.send(&answer) {
            Ok(()) => {
                flow.step = Step::Checking;
                flow.answered = true;
                flow.note.clear();
                flow.note_is_error = false;
            }
            Err(e) => {
                eprintln!("speshell: polkit helper: {e}");
                flow.helper = None;
                flow.step = Step::Failed;
                flow.note = "Could not check the password.".into();
                flow.note_is_error = true;
            }
        }
        true
    });
    if sent {
        publish();
    }
}

/// Another identity picked: the attempt starts again as it.
fn pick_identity(index: i32) {
    let changed = AGENT.with(|a| {
        let mut a = a.borrow_mut();
        let Some(flow) = a.flow.as_mut() else { return false };
        let index = index.max(0) as usize;
        if index >= flow.identities.len() || index == flow.identity {
            return false;
        }
        flow.identity = index;
        flow.note.clear();
        true
    });
    if changed {
        attempt();
    }
}

/// Ends the request on screen: polkit hears how, and the next one shows.
fn finish(result: Result<(), Refusal>) {
    if let Some(flow) = AGENT.with(|a| a.borrow_mut().flow.take()) {
        let _ = flow.request.done.try_send(result);
    }
    next();
}

/// The session locked: the prompt hides, its request kept for after.
pub fn pause() {
    close_window();
}

/// The session unlocked: the request on hold shows again, or the next one.
pub fn resume() {
    if AGENT.with(|a| a.borrow().flow.is_some()) {
        open_window();
    } else {
        next();
    }
}

/// polkit cancelled a request, as when what asked went away.
fn cancelled(cookie: &str) {
    let showing = AGENT.with(|a| {
        let mut a = a.borrow_mut();
        a.queue.retain(|r| {
            let keep = r.cookie != cookie;
            if !keep {
                let _ = r.done.try_send(Err(Refusal::Cancelled("Cancelled.".into())));
            }
            keep
        });
        a.flow.as_ref().is_some_and(|f| f.request.cookie == cookie)
    });
    if showing {
        finish(Err(Refusal::Cancelled("Cancelled.".into())));
    }
}

fn open_window() {
    let shown = AGENT.with(|a| a.borrow().window.is_some());
    if shown || crate::lock::locked() {
        return;
    }
    let focused = hyprland::focused_monitor();
    let window = with_spec(
        LayerSpec {
            namespace: "speshell-auth".into(),
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            keyboard: KeyboardInteractivity::Exclusive,
            output: (!focused.is_empty()).then_some(focused),
            ..Default::default()
        },
        || PolkitWindow::new().expect("polkit window"),
    );
    windows::add("polkit", windows::Win::Polkit(window.clone_strong()));
    AGENT.with(|a| a.borrow_mut().window = Some(window.clone_strong()));
    publish();
    let _ = window.show();
    window.invoke_take_keys();
}

/// No request left: the window goes, so a closed prompt runs nothing.
fn close_window() {
    if let Some(window) = AGENT.with(|a| a.borrow_mut().window.take()) {
        let _ = window.hide();
        windows::remove(window.window());
        platform::release(window.window());
    }
}

fn publish() {
    let Some(window) = AGENT.with(|a| a.borrow().window.as_ref().map(|w| w.clone_strong())) else { return };
    let g = window.global::<crate::Polkit>();
    AGENT.with(|a| {
        let a = a.borrow();
        g.set_failures(a.failures);
        let Some(flow) = &a.flow else { return };
        g.set_message(flow.request.message.as_str().into());
        let names: Vec<SharedString> =
            flow.identities.iter().map(|(_, name, full)| if full != name { format!("{full} ({name})") } else { name.clone() }.into()).collect();
        g.set_identities(ModelRc::new(VecModel::from(names)));
        g.set_identity(flow.identity as i32);
        g.set_phase(
            match flow.step {
                Step::Starting => "starting",
                Step::Asking => "prompt",
                Step::Checking => "checking",
                Step::Failed => "failed",
            }
            .into(),
        );
        g.set_prompt(flow.prompt.as_str().into());
        g.set_prompt_visible(flow.prompt_visible);
        g.set_note(flow.note.as_str().into());
        g.set_note_is_error(flow.note_is_error);
    });
}

/// Where the agent is, for `msg lock status`.
pub fn describe() -> String {
    AGENT.with(|a| {
        let a = a.borrow();
        let registration = match &a.registration {
            Registration::Waiting => "waiting for polkit".to_string(),
            Registration::Registered(session) => format!("registered for session {session}"),
            Registration::Refused(why) => format!("refused: {why}"),
        };
        let flow = a.flow.as_ref().map_or("none".to_string(), |f| {
            let step = match f.step {
                Step::Starting => "starting",
                Step::Asking => "asking",
                Step::Checking => "checking",
                Step::Failed => "failed",
            };
            format!("{} as {} ({step})", f.request.message, f.identities[f.identity].1)
        });
        format!("{registration}; showing {flow}; {} waiting; {} wrong", a.queue.len(), a.failures)
    })
}

// ── Registration ──

/// The session the shell runs in: XDG_SESSION_ID, else logind's session of this process,
/// else the user's graphical session (for a shell run as a user service, outside any
/// session), as polkit itself finds it.
async fn session_id(conn: &zbus::Connection) -> zbus::Result<String> {
    if let Ok(id) = std::env::var("XDG_SESSION_ID")
        && !id.is_empty()
    {
        return Ok(id);
    }
    const LOGIN: &str = "org.freedesktop.login1";
    const MANAGER: &str = "org.freedesktop.login1.Manager";
    let session: zbus::Result<OwnedObjectPath> = bus::call(conn, LOGIN, "/org/freedesktop/login1", MANAGER, "GetSessionByPID", &(std::process::id(),)).await;
    if let Ok(path) = session {
        return bus::property(conn, LOGIN, &path, "org.freedesktop.login1.Session", "Id").await;
    }
    let user: OwnedObjectPath = bus::call(conn, LOGIN, "/org/freedesktop/login1", MANAGER, "GetUser", &(unsafe { libc::getuid() },)).await?;
    let (id, _): (String, OwnedObjectPath) = bus::property(conn, LOGIN, &user, "org.freedesktop.login1.User", "Display").await?;
    if id.is_empty() {
        return Err(zbus::Error::Failure("no graphical session".into()));
    }
    Ok(id)
}

async fn register(conn: &zbus::Connection) -> zbus::Result<String> {
    let session = session_id(conn).await?;
    let subject = ("unix-session", HashMap::from([("session-id", Value::from(session.as_str()))]));
    let locale = std::env::var("LANG").ok().filter(|l| !l.is_empty()).unwrap_or_else(|| "C".into());
    let args = (subject, locale.as_str(), AGENT_PATH);
    bus::call::<()>(conn, AUTHORITY, AUTHORITY_PATH, "org.freedesktop.PolicyKit1.Authority", "RegisterAuthenticationAgent", &args).await?;
    Ok(session)
}

async fn try_register(conn: &zbus::Connection) {
    let registration = match register(conn).await {
        Ok(session) => {
            eprintln!("speshell: polkit agent registered for session {session}");
            Registration::Registered(session)
        }
        Err(zbus::Error::MethodError(name, _, _))
            if name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown" || name.as_str() == "org.freedesktop.DBus.Error.NameHasNoOwner" =>
        {
            Registration::Waiting
        }
        Err(e) => {
            eprintln!("speshell: polkit agent: {e}");
            Registration::Refused(e.to_string())
        }
    };
    AGENT.with(|a| a.borrow_mut().registration = registration);
}

/// Serves the agent's object and registers it, again each time polkit starts.
async fn follow() -> zbus::Result<()> {
    let conn = bus::system().await?;
    conn.object_server().at(AGENT_PATH, Listener).await?;
    let mut owners = bus::signals(&conn, |r| bus::owners(r)?.arg(0, AUTHORITY)).await?;
    try_register(&conn).await;
    while let Some(msg) = owners.next().await {
        let Ok(msg) = msg else { continue };
        let Some((_, owner)) = bus::new_owner(&msg) else { continue };
        if owner.is_empty() {
            // polkit stopped: what it asked is moot, and it forgets the agent.
            AGENT.with(|a| a.borrow_mut().registration = Registration::Waiting);
            let cookies: Vec<String> = AGENT.with(|a| {
                let a = a.borrow();
                a.flow.iter().map(|f| f.request.cookie.clone()).chain(a.queue.iter().map(|r| r.cookie.clone())).collect()
            });
            for cookie in cookies {
                cancelled(&cookie);
            }
        } else {
            try_register(&conn).await;
        }
    }
    Ok(())
}

pub fn start() {
    if !bus::system_enabled() {
        return;
    }
    windows::publish("polkit.actions", |w| {
        if let windows::Win::Polkit(w) = w {
            let g = w.global::<crate::Polkit>();
            g.on_submit(submit);
            g.on_cancel(|| finish(Err(Refusal::Cancelled("Cancelled by the user.".into()))));
            g.on_pick_identity(pick_identity);
        }
    });
    let _ = slint::spawn_local(async {
        if let Err(e) = follow().await {
            eprintln!("speshell: polkit agent: {e}");
        }
    });
}
