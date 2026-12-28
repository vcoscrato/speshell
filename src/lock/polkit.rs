//! Speshell's polkit agent: registers for the current logind session, verifies D-Bus caller
//! identity against `org.freedesktop.PolicyKit1`, authenticates via `polkit-agent-helper-1`.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    io,
    os::unix::net::UnixStream,
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_io::Async;
use futures_lite::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, StreamExt, io::BufReader};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};
use zbus::zvariant::{OwnedValue, Value};

use super::pam;
use crate::core::{self, Task, bus, compositor, windows};
use crate::gate::{self, Secret};
use crate::platform::{self, LayerSpec, with_spec};
use crate::{GatePhase, PolkitWindow};

const AUTHORITY: &str = "org.freedesktop.PolicyKit1";
const AUTHORITY_PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
const AGENT_PATH: &str = "/org/speshell/PolicyKit1/AuthenticationAgent";
const HELPER_SOCKET: &str = "/run/polkit/agent-helper.socket";
const HELPERS: [&str; 2] = ["/usr/lib/polkit-1/polkit-agent-helper-1", "/usr/libexec/polkit-agent-helper-1"];
/// How long the helper may take to read a line.
const WRITE_LIMIT: Duration = Duration::from_secs(5);
/// How long the prompt takes to fade out: `Theme.anim`.
const LEAVE: Duration = Duration::from_millis(200);

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
enum Refusal {
    #[zbus(error)]
    ZBus(zbus::Error),
    Failed(String),
    Cancelled(String),
}

struct Request {
    cookie: String,
    message: String,
    uids: Vec<u32>,
    done: async_channel::Sender<Result<(), Refusal>>,
}

/// One attempt's `polkit-agent-helper-1`. Dropping it stops both tasks, which closes the
/// connection, and kills the helper when it runs as a child.
struct Helper {
    serial: u64,
    /// Lines for the helper, written in order by `_writing`.
    lines: async_channel::Sender<Secret>,
    _writing: Task,
    _reading: Task,
    _child: Option<async_process::Child>,
}

impl Helper {
    /// Queues a line for the helper; false once writing to it has failed.
    fn send(&self, line: Secret) -> bool {
        self.lines.try_send(line).is_ok()
    }
}

/// `text` and a newline, in memory zeroed when it goes.
fn line(text: &[u8]) -> Secret {
    let mut bytes = Vec::with_capacity(text.len() + 1);
    bytes.extend_from_slice(text);
    bytes.push(b'\n');
    Secret::from_bytes(bytes)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Starting,
    Asking,
    Checking,
    Failed,
}

struct Flow {
    request: Request,
    identities: Vec<(u32, String, String)>,
    identity: usize,
    helper: Option<Helper>,
    step: Step,
    prompt: String,
    prompt_visible: bool,
    note: String,
    note_is_error: bool,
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
fn with<T>(f: impl FnOnce(&mut Agent) -> T) -> T {
    AGENT.with(|a| f(&mut a.borrow_mut()))
}

struct Listener {
    authority_owner: Arc<Mutex<Option<String>>>,
}

impl Listener {
    fn authorized(&self, header: &zbus::message::Header<'_>) -> bool {
        let Some(sender) = header.sender().map(|s| s.as_str()) else { return false };
        self.authority_owner.lock().unwrap().as_deref() == Some(sender)
    }
}

#[zbus::interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Listener {
    #[allow(clippy::too_many_arguments)]
    async fn begin_authentication(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        _action_id: String,
        message: String,
        _icon_name: String,
        _details: HashMap<String, String>,
        cookie: String,
        identities: Vec<(String, HashMap<String, OwnedValue>)>,
    ) -> Result<(), Refusal> {
        if !self.authorized(&header) {
            return Err(Refusal::Failed("Unauthorized caller.".into()));
        }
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

    async fn cancel_authentication(&self, #[zbus(header)] header: zbus::message::Header<'_>, cookie: String) {
        if !self.authorized(&header) {
            return;
        }
        let _ = slint::invoke_from_event_loop(move || cancelled(&cookie));
    }
}

fn take(request: Request) {
    if with(|a| {
        a.queue.push_back(request);
        a.flow.is_none()
    }) {
        next();
    }
}

fn next() {
    if crate::lock::engaged() {
        return leave_window();
    }
    loop {
        let Some(request) = with(|a| a.queue.pop_front()) else { return leave_window() };
        let me = unsafe { libc::getuid() };
        let mut identities: Vec<(u32, String, String)> =
            request.uids.iter().filter_map(|&uid| pam::user_by_uid(uid).map(|(name, full)| (uid, name, full))).collect();
        identities.sort_by_key(|(uid, ..)| *uid != me);
        if identities.is_empty() {
            let _ = request.done.try_send(Err(Refusal::Failed("No user here may answer this request.".into())));
            continue;
        }
        with(|a| {
            a.flow = Some(Flow {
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
            })
        });
        open_window();
        attempt();
        return;
    }
}

fn attempt() {
    let started = with(|a| {
        a.serial += 1;
        let serial = a.serial;
        let flow = a.flow.as_mut()?;
        (flow.helper, flow.step, flow.answered) = (None, Step::Starting, false);
        let user = flow.identities[flow.identity].1.clone();
        match spawn_helper(&user, &flow.request.cookie, serial) {
            Ok(helper) => flow.helper = Some(helper),
            Err(e) => {
                eprintln!("speshell: polkit helper: {e}");
                (flow.step, flow.note, flow.note_is_error) = (Step::Failed, "Could not start checking the password.".into(), true);
            }
        }
        Some(())
    });
    if started.is_some() {
        publish();
    }
}

enum Line {
    Asks(String, bool),
    Said(String, bool),
    Done(bool),
}

fn parse(line: &str) -> Option<Line> {
    let line = unescape(line);
    for (head, asks, flag) in
        [("PAM_PROMPT_ECHO_OFF ", true, false), ("PAM_PROMPT_ECHO_ON ", true, true), ("PAM_ERROR_MSG ", false, true), ("PAM_TEXT_INFO ", false, false)]
    {
        if let Some(rest) = line.strip_prefix(head) {
            return Some(if asks { Line::Asks(rest.to_string(), flag) } else { Line::Said(rest.to_string(), flag) });
        }
    }
    match line.trim() {
        "SUCCESS" => Some(Line::Done(true)),
        "FAILURE" => Some(Line::Done(false)),
        _ => None,
    }
}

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

fn spawn_helper(user: &str, cookie: &str, serial: u64) -> io::Result<Helper> {
    let (lines, queued) = async_channel::unbounded();
    if Path::new(HELPER_SOCKET).exists() {
        match UnixStream::connect(HELPER_SOCKET) {
            Ok(stream) => {
                let reading = read_lines(Async::new(stream.try_clone()?)?, serial);
                let writing = write_lines(Async::new(stream)?, queued, serial);
                let helper = Helper { serial, lines, _writing: writing, _reading: reading, _child: None };
                helper.send(line(user.as_bytes()));
                helper.send(line(cookie.as_bytes()));
                return Ok(helper);
            }
            Err(e) => eprintln!("speshell: polkit helper socket: {e}; running the helper instead"),
        }
    }
    let path = HELPERS.iter().find(|p| Path::new(p).exists()).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no polkit-agent-helper-1"))?;
    let mut child = core::command(path).arg(user).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn()?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(io::Error::other("no pipes to the polkit helper"));
    };
    let helper = Helper { serial, lines, _writing: write_lines(stdin, queued, serial), _reading: read_lines(stdout, serial), _child: Some(child) };
    helper.send(line(cookie.as_bytes()));
    Ok(helper)
}

/// Writes the queued lines to the helper in order, on the loop. A write that fails or stalls
/// ends the attempt.
fn write_lines(mut to: impl AsyncWrite + Unpin + 'static, lines: async_channel::Receiver<Secret>, serial: u64) -> Task {
    core::spawn(async move {
        while let Ok(next) = lines.recv().await {
            let wrote = core::within(WRITE_LIMIT, put(&mut to, &next)).await.unwrap_or_else(|| Err(io::ErrorKind::TimedOut.into()));
            if let Err(e) = wrote {
                broke(serial, &e);
                return;
            }
        }
    })
}

async fn put(to: &mut (impl AsyncWrite + Unpin), line: &Secret) -> io::Result<()> {
    to.write_all(line.bytes()).await?;
    to.flush().await
}

/// Ends the attempt whose helper could not be written to.
fn broke(serial: u64, error: &io::Error) {
    let ended = with(|a| {
        let Some(flow) = a.flow.as_mut().filter(|f| f.helper.as_ref().is_some_and(|h| h.serial == serial)) else { return false };
        eprintln!("speshell: polkit helper: {error}");
        (flow.helper, flow.step, flow.note, flow.note_is_error) = (None, Step::Failed, "Could not check the password.".into(), true);
        true
    });
    if ended {
        publish();
    }
}

fn read_lines(from: impl AsyncRead + Unpin + 'static, serial: u64) -> Task {
    core::spawn(async move {
        let mut lines = BufReader::new(from).lines();
        while let Some(Ok(line)) = lines.next().await {
            let Some(line) = parse(line.trim_end_matches('\n')) else { continue };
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
    if !with(|a| a.flow.as_ref().and_then(|f| f.helper.as_ref()).is_some_and(|h| h.serial == serial)) {
        return;
    }
    match line {
        Line::Asks(prompt, visible) => with(|a| {
            if let Some(flow) = a.flow.as_mut() {
                (flow.step, flow.prompt, flow.prompt_visible) = (Step::Asking, gate::clean_prompt(&prompt), visible);
            }
        }),
        Line::Said(text, error) => with(|a| {
            if let Some(flow) = a.flow.as_mut() {
                gate::append_line(&mut flow.note, &text);
                flow.note_is_error |= error;
            }
        }),
        Line::Done(true) => return finish(Ok(())),
        Line::Done(false) => {
            let again = with(|a| {
                let Some(flow) = a.flow.as_mut() else { return false };
                flow.helper = None;
                if !flow.answered {
                    if flow.note.is_empty() || !flow.note_is_error {
                        flow.note = "Could not check the password.".into();
                    }
                    (flow.step, flow.note_is_error) = (Step::Failed, true);
                    return false;
                }
                a.failures += 1;
                if !flow.note_is_error {
                    flow.note = if flow.note.is_empty() { "Wrong password, try again".into() } else { format!("Wrong password, try again\n{}", flow.note) };
                }
                flow.note_is_error = true;
                true
            });
            if again {
                attempt();
            }
        }
    }
    publish();
}

fn submit(text: SharedString) {
    if let Some(w) = with(|a| a.window.as_ref().map(|w| w.clone_strong())) {
        w.set_draft("".into());
    }
    if text.is_empty() {
        return;
    }
    let answer = line(text.as_bytes());
    drop(text);
    let sent = with(|a| {
        let Some(flow) = a.flow.as_mut().filter(|f| f.step == Step::Asking) else { return false };
        let Some(helper) = flow.helper.as_ref() else { return false };
        if helper.send(answer) {
            (flow.step, flow.answered, flow.note_is_error) = (Step::Checking, true, false);
            flow.note.clear();
        } else {
            (flow.helper, flow.step, flow.note, flow.note_is_error) = (None, Step::Failed, "Could not check the password.".into(), true);
        }
        true
    });
    if sent {
        publish();
    }
}

fn pick_identity(index: i32) {
    let changed = with(|a| {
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

fn finish(result: Result<(), Refusal>) {
    if let Some(flow) = with(|a| a.flow.take()) {
        let _ = flow.request.done.try_send(result);
    }
    next();
}

pub fn pause() {
    close_window();
}

pub fn resume() {
    if with(|a| a.flow.is_some()) { open_window() } else { next() }
}

fn cancelled(cookie: &str) {
    let showing = with(|a| {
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
    if with(|a| a.window.is_some()) || crate::lock::engaged() {
        return;
    }
    let focused = compositor::focused_output();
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
    with(|a| a.window = Some(window.clone_strong()));
    publish();
    let _ = window.show();
    window.invoke_take_keys();
}

/// Fades the prompt out, giving the keyboard and the pointer back at once.
fn leave_window() {
    if crate::themes::fx::host::frame_rate().is_none() {
        return close_window();
    }
    let Some(window) = with(|a| a.window.take()) else { return };
    window.set_leaving(true);
    platform::update_spec(window.window(), |s| (s.keyboard, s.input) = (KeyboardInteractivity::None, false));
    slint::Timer::single_shot(LEAVE, move || release(&window));
}

fn close_window() {
    if let Some(window) = with(|a| a.window.take()) {
        release(&window);
    }
}

fn release(window: &PolkitWindow) {
    let _ = window.hide();
    windows::remove(window.window());
    platform::release(window.window());
}

fn publish() {
    let Some(window) = with(|a| a.window.as_ref().map(|w| w.clone_strong())) else { return };
    let g = window.global::<crate::Polkit>();
    with(|a| {
        g.set_failures(a.failures);
        let Some(flow) = &a.flow else { return };
        let names: Vec<SharedString> =
            flow.identities.iter().map(|(_, name, full)| if full != name { format!("{full} ({name})") } else { name.clone() }.into()).collect();
        let phase = match flow.step {
            Step::Starting | Step::Failed => GatePhase::Idle,
            Step::Asking => GatePhase::Prompt,
            Step::Checking => GatePhase::Checking,
        };
        crate::slint_set!(g,
            set_message => flow.request.message.as_str().into(), set_identities => ModelRc::new(VecModel::from(names)),
            set_identity => flow.identity as i32, set_phase => phase, set_failed => flow.step == Step::Failed, set_prompt => flow.prompt.as_str().into(),
            set_prompt_visible => flow.prompt_visible, set_note => flow.note.as_str().into(), set_note_is_error => flow.note_is_error,
        );
    });
}

pub fn describe() -> String {
    with(|a| {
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
            format!("a request as {} ({step})", f.identities[f.identity].1)
        });
        format!("{registration}; showing {flow}; {} waiting; {} wrong", a.queue.len(), a.failures)
    })
}

/// Registers the agent for this session: the session's id, and the unique name of the polkit
/// that took it, from its reply, which the bus stamps.
async fn register(conn: &zbus::Connection) -> zbus::Result<(String, String)> {
    let session = crate::power::session::session_id().await.ok_or_else(|| zbus::Error::Failure("no graphical session".into()))?;
    let subject = ("unix-session", HashMap::from([("session-id", Value::from(session.as_str()))]));
    let locale = std::env::var("LANG").ok().filter(|l| !l.is_empty()).unwrap_or_else(|| "C".into());
    let reply = conn
        .call_method(
            Some(AUTHORITY),
            AUTHORITY_PATH,
            Some("org.freedesktop.PolicyKit1.Authority"),
            "RegisterAuthenticationAgent",
            &(subject, locale.as_str(), AGENT_PATH),
        )
        .await?;
    let authority = reply.header().sender().map(|s| s.to_string()).ok_or_else(|| zbus::Error::Failure("polkit replied without a sender".into()))?;
    Ok((session, authority))
}

/// Registers with polkit, trusting the requests of the polkit that took the registration only.
async fn try_register(conn: &zbus::Connection, trusted: &Mutex<Option<String>>) {
    let (registration, authority) = match register(conn).await {
        Ok((session, authority)) => {
            eprintln!("speshell: polkit agent registered for session {session}");
            (Registration::Registered(session), Some(authority))
        }
        Err(zbus::Error::MethodError(name, _, _))
            if matches!(name.as_str(), "org.freedesktop.DBus.Error.ServiceUnknown" | "org.freedesktop.DBus.Error.NameHasNoOwner") =>
        {
            (Registration::Waiting, None)
        }
        Err(e) => {
            eprintln!("speshell: polkit agent: {e}");
            (Registration::Refused(e.to_string()), None)
        }
    };
    *trusted.lock().unwrap() = authority;
    with(|a| a.registration = registration);
}

async fn follow() -> zbus::Result<()> {
    let conn = bus::system().await?;
    let authority_owner = Arc::new(Mutex::new(None));
    conn.object_server().at(AGENT_PATH, Listener { authority_owner: authority_owner.clone() }).await?;
    let (mut authority, mut owners) = bus::Owner::follow(&conn, AUTHORITY).await?;
    try_register(&conn, &authority_owner).await;
    while let Some(msg) = owners.next().await {
        let Ok(msg) = msg else { continue };
        if !authority.heard(&msg) {
            continue;
        }
        let Some((_, owner)) = bus::new_owner(&msg) else { continue };
        if authority_owner.lock().unwrap().as_deref() == Some(owner.as_str()) {
            // The polkit just registered with, as when the registration started it.
            continue;
        }
        if owner.is_empty() {
            *authority_owner.lock().unwrap() = None;
            let cookies: Vec<String> = with(|a| {
                a.registration = Registration::Waiting;
                a.flow.iter().map(|f| f.request.cookie.clone()).chain(a.queue.iter().map(|r| r.cookie.clone())).collect()
            });
            cookies.iter().for_each(|c| cancelled(c));
        } else {
            try_register(&conn, &authority_owner).await;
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
            crate::slint_set!(w.global::<crate::Polkit>(),
                on_submit => submit, on_pick_identity => pick_identity,
                on_cancel => || finish(Err(Refusal::Cancelled("Cancelled by the user.".into()))),
            );
        }
    });
    let caps = |on: bool| {
        windows::publish("polkit.caps", move |w| {
            if let windows::Win::Polkit(w) = w {
                w.global::<crate::Polkit>().set_caps_lock(on);
            }
        })
    };
    caps(platform::caps_lock());
    platform::on_caps_lock(caps);
    // Re-home the prompt if its output is unplugged while active.
    platform::on_closed(|closed| {
        if with(|a| a.window.as_ref().is_some_and(|w| std::ptr::eq(w.window(), closed))) {
            close_window();
            if with(|a| a.flow.is_some()) {
                if platform::outputs().is_empty() {
                    finish(Err(Refusal::Cancelled("Display disconnected.".into())));
                } else {
                    open_window();
                }
            }
        }
    });
    let _ = slint::spawn_local(async {
        if let Err(e) = follow().await {
            eprintln!("speshell: polkit agent: {e}");
            with(|a| a.registration = Registration::Refused(e.to_string()));
        }
    });
}
