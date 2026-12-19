//! Speshell's polkit agent: registers for the current logind session, verifies D-Bus caller
//! identity against `org.freedesktop.PolicyKit1`, authenticates via `polkit-agent-helper-1`.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    io::{self, Write},
    os::fd::AsRawFd,
    os::unix::net::UnixStream,
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
};

use async_io::Async;
use futures_lite::{AsyncBufReadExt, AsyncRead, StreamExt, io::BufReader};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};
use zbus::zvariant::{OwnedValue, Value};

use super::pam;
use crate::PolkitWindow;
use crate::core::{self, Task, bus, compositor, windows};
use crate::gate::{self, Secret};
use crate::platform::{self, LayerSpec, with_spec};

const AUTHORITY: &str = "org.freedesktop.PolicyKit1";
const AUTHORITY_PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
const AGENT_PATH: &str = "/org/speshell/PolicyKit1/AuthenticationAgent";
const HELPER_SOCKET: &str = "/run/polkit/agent-helper.socket";
const HELPERS: [&str; 2] = ["/usr/lib/polkit-1/polkit-agent-helper-1", "/usr/libexec/polkit-agent-helper-1"];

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

struct Helper {
    serial: u64,
    input: Input,
    _reading: Task,
}

enum Input {
    Pipe { stdin: std::fs::File, _child: async_process::Child },
    Socket(UnixStream),
}

/// Writes all `bytes` to `fd`, polling `POLLOUT` if `O_NONBLOCK` is active on a shared fd.
fn write_all_blocking<F: Write + AsRawFd>(dst: &mut F, mut data: &[u8]) -> io::Result<()> {
    while !data.is_empty() {
        match dst.write(data) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => data = &data[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                let mut pfd = libc::pollfd { fd: dst.as_raw_fd(), events: libc::POLLOUT, revents: 0 };
                let rc = unsafe { libc::poll(&mut pfd, 1, 5000) };
                if rc <= 0 {
                    return Err(if rc == 0 { io::ErrorKind::TimedOut.into() } else { io::Error::last_os_error() });
                }
            }
            Err(e) => return Err(e),
        }
    }
    dst.flush()
}

fn write_line<F: Write + AsRawFd>(dst: &mut F, data: &[u8]) -> io::Result<()> {
    write_all_blocking(dst, data)?;
    write_all_blocking(dst, b"\n")
}

impl Helper {
    fn send(&mut self, answer: &Secret) -> io::Result<()> {
        match &mut self.input {
            Input::Pipe { stdin, .. } => write_line(stdin, answer.bytes()),
            Input::Socket(stream) => write_line(stream, answer.bytes()),
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        if let Input::Socket(stream) = &self.input {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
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
        return close_window();
    }
    loop {
        let Some(request) = with(|a| a.queue.pop_front()) else { return close_window() };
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
    if Path::new(HELPER_SOCKET).exists() {
        match UnixStream::connect(HELPER_SOCKET) {
            Ok(mut stream) => {
                write_all_blocking(&mut stream, format!("{user}\n{cookie}\n").as_bytes())?;
                let reading = read_lines(Async::new(stream.try_clone()?)?, serial);
                return Ok(Helper { serial, input: Input::Socket(stream), _reading: reading });
            }
            Err(e) => eprintln!("speshell: polkit helper socket: {e}; running the helper instead"),
        }
    }
    let path = HELPERS.iter().find(|p| Path::new(p).exists()).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no polkit-agent-helper-1"))?;
    let mut child = core::command(path).arg(user).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn()?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take().and_then(core::writer), child.stdout.take()) else {
        return Err(io::Error::other("no pipes to the polkit helper"));
    };
    write_all_blocking(&mut stdin, format!("{cookie}\n").as_bytes())?;
    let reading = read_lines(stdout, serial);
    Ok(Helper { serial, input: Input::Pipe { stdin, _child: child }, _reading: reading })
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
    let answer = Secret::new(&text);
    drop(text);
    let sent = with(|a| {
        let Some(flow) = a.flow.as_mut().filter(|f| f.step == Step::Asking) else { return false };
        let Some(helper) = flow.helper.as_mut() else { return false };
        match helper.send(&answer) {
            Ok(()) => {
                (flow.step, flow.answered, flow.note_is_error) = (Step::Checking, true, false);
                flow.note.clear();
            }
            Err(e) => {
                eprintln!("speshell: polkit helper: {e}");
                (flow.helper, flow.step, flow.note, flow.note_is_error) = (None, Step::Failed, "Could not check the password.".into(), true);
            }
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

fn close_window() {
    if let Some(window) = with(|a| a.window.take()) {
        let _ = window.hide();
        windows::remove(window.window());
        platform::release(window.window());
    }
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
            Step::Starting => "starting",
            Step::Asking => "prompt",
            Step::Checking => "checking",
            Step::Failed => "failed",
        };
        crate::slint_set!(g,
            set_message => flow.request.message.as_str().into(), set_identities => ModelRc::new(VecModel::from(names)),
            set_identity => flow.identity as i32, set_phase => phase.into(), set_prompt => flow.prompt.as_str().into(),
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

async fn register(conn: &zbus::Connection) -> zbus::Result<String> {
    let session = crate::power::session::session_id().await.ok_or_else(|| zbus::Error::Failure("no graphical session".into()))?;
    let subject = ("unix-session", HashMap::from([("session-id", Value::from(session.as_str()))]));
    let locale = std::env::var("LANG").ok().filter(|l| !l.is_empty()).unwrap_or_else(|| "C".into());
    bus::call::<()>(
        conn,
        AUTHORITY,
        AUTHORITY_PATH,
        "org.freedesktop.PolicyKit1.Authority",
        "RegisterAuthenticationAgent",
        &(subject, locale.as_str(), AGENT_PATH),
    )
    .await?;
    Ok(session)
}

async fn try_register(conn: &zbus::Connection, owner: &Arc<Mutex<Option<String>>>) {
    *owner.lock().unwrap() = bus::owner(conn, AUTHORITY).await.ok();
    let registration = match register(conn).await {
        Ok(session) => {
            eprintln!("speshell: polkit agent registered for session {session}");
            Registration::Registered(session)
        }
        Err(zbus::Error::MethodError(name, _, _))
            if matches!(name.as_str(), "org.freedesktop.DBus.Error.ServiceUnknown" | "org.freedesktop.DBus.Error.NameHasNoOwner") =>
        {
            Registration::Waiting
        }
        Err(e) => {
            eprintln!("speshell: polkit agent: {e}");
            Registration::Refused(e.to_string())
        }
    };
    with(|a| a.registration = registration);
}

async fn follow() -> zbus::Result<()> {
    let conn = bus::system().await?;
    let authority_owner = Arc::new(Mutex::new(None));
    conn.object_server().at(AGENT_PATH, Listener { authority_owner: authority_owner.clone() }).await?;
    let mut owners = bus::signals(&conn, |r| bus::owners(r)?.arg(0, AUTHORITY)).await?;
    try_register(&conn, &authority_owner).await;
    while let Some(msg) = owners.next().await {
        let Some((_, owner)) = msg.ok().and_then(|m| bus::new_owner(&m)) else { continue };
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
        }
    });
}
