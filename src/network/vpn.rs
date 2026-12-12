//! NetworkManager's VPN and WireGuard profiles. Connecting runs a conversation through
//! Speshell's network/vpn.sh: whatever the login asks that nothing saved answers becomes a
//! prompt on the row, and the answers that are credentials are saved in the Secret Service
//! once the connection comes up. OpenConnect profiles log in with openconnect
//! --authenticate and hand NetworkManager the session cookie; the others run nmcli --ask
//! with the saved secrets. The processes are read and awaited on the loop.

use std::{
    cell::RefCell,
    collections::HashMap,
    io::Write,
    os::unix::process::CommandExt,
    process::{Command, Stdio},
    rc::Rc,
    time::Duration,
};

use async_process::{Child, ChildStdin, ChildStdout};
use futures_lite::{AsyncReadExt, AsyncWriteExt};
use slint::{ModelRc, SharedString, VecModel};

use super::nm;
use crate::VpnItem;
use crate::core::{self, paths, windows};

enum Kind {
    Connect,
    Disconnect,
}

/// What the login is asking.
#[derive(Clone, Default)]
struct Prompt {
    uuid: String,
    /// "login", "question", or "choice".
    kind: &'static str,
    message: String,
    label: String,
    masked: bool,
    choices: Vec<String>,
    user: String,
    need_user: bool,
    /// openconnect waits at the rejected form for a new password.
    live: bool,
}

struct Failure {
    uuid: String,
    text: String,
    /// The attempt used saved secrets, so the row offers to type them again.
    can_retry: bool,
}

/// The attempt running, and what it has learned.
#[derive(Default)]
struct Session {
    uuid: String,
    fresh: bool,
    openconnect: bool,
    gateway: String,
    protocol: String,
    form: Vec<String>,
    user: String,
    saved_user: String,
    authgroup: String,
    password: String,
    used_saved: bool,
    /// The nmcli secret the waiting prompt asks for, as "vpn.secrets.password".
    field: String,
    answers: Vec<(String, String)>,
    transcript: String,
    stdin: Option<std::fs::File>,
    group: Option<i32>,
}

#[derive(Default)]
struct State {
    /// The profile being brought up or down.
    op: Option<(String, Kind)>,
    prompt: Option<Prompt>,
    error: Option<Failure>,
    session: Option<Session>,
    /// Counts attempts, so a stale process's output and exit leave a new one alone.
    generation: u32,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    static ROWS: Rc<VecModel<VpnItem>> = Rc::new(VecModel::default());
    static CHOICES: Rc<VecModel<SharedString>> = Rc::new(VecModel::default());
    /// Waits for the program to go quiet after what looks like a prompt.
    static DELAY: slint::Timer = slint::Timer::default();
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// Starts vpn.sh with `args`, in a process group of its own, its output piped.
fn run(args: &[String]) -> Option<(Child, ChildStdin, ChildStdout)> {
    let mut command = Command::new(paths::shell_dir().join("network/vpn.sh"));
    command.args(args).process_group(0);
    unsafe {
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    let mut child = core::adopt(command).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let (stdin, stdout) = (child.stdin.take()?, child.stdout.take()?);
    Some((child, stdin, stdout))
}

/// What vpn.sh `args` prints, fed `input`.
async fn output(args: &[String], input: &str) -> String {
    let Some((mut child, mut stdin, mut stdout)) = run(args) else { return String::new() };
    let _ = stdin.write_all(input.as_bytes()).await;
    drop(stdin);
    let mut text = String::new();
    let _ = stdout.read_to_string(&mut text).await;
    let _ = child.status().await;
    text
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

pub fn connect(uuid: &str, fresh: bool) {
    if with(|s| s.op.is_some()) {
        return;
    }
    with(|s| {
        s.generation += 1;
        s.op = Some((uuid.into(), Kind::Connect));
        s.error = None;
        s.prompt = None;
        s.session = Some(Session { uuid: uuid.into(), fresh, ..Default::default() });
    });
    publish();
    let uuid = uuid.to_string();
    let _ = slint::spawn_local(async move {
        let info = output(&strings(&["prepare", &uuid]), "").await;
        if with(|s| s.op.is_some() && s.session.as_ref().is_some_and(|x| x.uuid == uuid)) {
            prepared(&info);
        }
    });
}

fn prepared(info: &str) {
    let info: HashMap<&str, &str> = info.lines().filter_map(|l| l.split_once('=')).collect();
    let field = |k| info.get(k).copied().unwrap_or_default().to_string();
    let next = with(|s| {
        let x = s.session.as_mut()?;
        x.openconnect = field("service").ends_with(".openconnect");
        if !x.openconnect {
            x.used_saved = field("savedFields").parse().unwrap_or(0) > 0 && !x.fresh;
            return Some(Next::Nmcli(strings(&["nmcli", &x.uuid, if x.fresh { "1" } else { "0" }])));
        }
        let data = vpn_data(&field("data"));
        let value = |k: &str| data.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
        x.gateway = value("gateway").unwrap_or_default();
        x.protocol = value("protocol").unwrap_or_else(|| "anyconnect".into());
        x.form = data
            .iter()
            .filter_map(|(k, v)| k.strip_prefix("form:")?.split_once(':').filter(|(a, b)| !a.is_empty() && !b.is_empty()).map(|(a, b)| format!("{a}:{b}={v}")))
            .collect();
        x.saved_user = field("savedUser");
        x.user = if x.saved_user.is_empty() { field("user") } else { x.saved_user.clone() };
        x.authgroup = field("savedAuthgroup");
        Some(if x.user.is_empty() || field("savedPassword") != "yes" || x.fresh { Next::Login } else { Next::Openconnect })
    });
    match next {
        Some(Next::Login) => ask_login(""),
        Some(Next::Openconnect) => start_openconnect(),
        Some(Next::Nmcli(args)) => launch_session(args, None),
        None => {}
    }
}

enum Next {
    Login,
    Openconnect,
    Nmcli(Vec<String>),
}

/// `message` says why the login form came back; `live` when openconnect waits at it.
fn ask_login(message: &str) {
    with(|s| {
        let Some(x) = &s.session else { return };
        s.prompt = Some(Prompt {
            uuid: x.uuid.clone(),
            kind: "login",
            message: message.into(),
            user: x.user.clone(),
            need_user: x.user.is_empty() || !message.is_empty(),
            live: !message.is_empty(),
            ..Default::default()
        });
    });
    publish();
}

pub fn submit_login(user: &str, password: &str) {
    let live = with(|s| {
        let (x, asked) = (s.session.as_mut()?, s.prompt.as_ref()?);
        if asked.kind != "login" || password.is_empty() || (asked.need_user && user.is_empty()) {
            return None;
        }
        x.password = password.into();
        let live = asked.live && (!asked.need_user || user == x.user);
        if asked.need_user {
            x.user = user.into();
        }
        s.prompt = None;
        Some(live)
    });
    match live {
        Some(true) => reply(password),
        Some(false) => start_openconnect(),
        None => {}
    }
    publish();
}

fn start_openconnect() {
    let Some((args, password)) = with(|s| {
        let x = s.session.as_ref()?;
        let mut args = strings(&["openconnect", &x.uuid, &x.protocol, &x.gateway, &x.user, &x.authgroup]);
        args.extend(x.form.iter().cloned());
        Some((args, x.password.clone()))
    }) else {
        return;
    };
    launch_session(args, Some(password));
}

/// Runs the session's process, writing `first` as its first line; a process still running
/// from before is stopped.
fn launch_session(args: Vec<String>, first: Option<String>) {
    stop_process();
    let Some((mut child, stdin, mut stdout)) = run(&args) else {
        return fail("Could not start the VPN login.".into(), false);
    };
    // Answers are written as they are given: a pipe takes a line whole.
    let Some(mut stdin) = core::writer(stdin) else {
        return fail("Could not start the VPN login.".into(), false);
    };
    if let Some(first) = first {
        let _ = writeln!(stdin, "{first}");
    }
    let generation = with(|s| {
        s.generation += 1;
        if let Some(x) = s.session.as_mut() {
            x.transcript.clear();
            x.stdin = Some(stdin);
            x.group = Some(child.id() as i32);
        }
        s.generation
    });
    let _ = slint::spawn_local(async move {
        let mut buf = vec![0u8; 4096];
        while let Ok(n @ 1..) = stdout.read(&mut buf).await {
            heard(generation, &String::from_utf8_lossy(&buf[..n]));
        }
        let code = child.status().await.ok().and_then(|s| s.code()).unwrap_or(-1);
        if with(|s| s.generation == generation) {
            exited(code);
        }
    });
}

fn stop_process() {
    let group = with(|s| {
        let x = s.session.as_mut()?;
        x.stdin = None;
        x.group.take()
    });
    if let Some(group) = group {
        unsafe { libc::kill(-group, libc::SIGTERM) };
    }
}

/// Output arrives in chunks. A prompt is an unterminated line ending in ':' after which the
/// program goes quiet.
fn heard(generation: u32, chunk: &str) {
    let Some(waiting) = with(|s| {
        let x = s.session.as_mut().filter(|_| s.generation == generation)?;
        x.transcript.push_str(chunk);
        let tail = x.transcript.rsplit('\n').next().unwrap_or_default();
        Some(tail.strip_suffix(' ').unwrap_or(tail).ends_with(':'))
    }) else {
        return;
    };
    DELAY.with(|t| if waiting { t.start(slint::TimerMode::SingleShot, Duration::from_millis(150), prompted) } else { t.stop() });
}

enum Ask {
    Prompt(Prompt),
    /// The login form came back: the server rejected the credentials.
    Login,
    Fail(&'static str),
}

fn prompted() {
    let ask = with(|s| {
        let x = s.session.as_mut()?;
        let (before, tail) = x.transcript.rsplit_once('\n').unwrap_or(("", &x.transcript));
        let lines: Vec<&str> = before.split('\n').collect();
        let message = lines.last().map_or("", |l| l.trim()).to_string();
        let prompt = |kind, label| Prompt { uuid: x.uuid.clone(), kind, message: message.clone(), label, ..Default::default() };
        if !x.openconnect {
            let (label, field) = nmcli_prompt(tail).unwrap_or_else(|| (tail.trim().trim_end_matches(':').to_string(), String::new()));
            let masked = !one_time(&format!("{label} {field}"));
            let ask = Ask::Prompt(Prompt { masked, ..prompt("question", label) });
            x.field = field;
            return Some(ask);
        }
        let lower = x.transcript.to_lowercase();
        if lower.contains("saml") || lower.contains("single sign-on") {
            return Some(Ask::Fail("This VPN signs in through a web browser, which Speshell can't do."));
        }
        if let Some((label, choices)) = choice(tail) {
            return Some(Ask::Prompt(Prompt { choices, ..prompt("choice", label) }));
        }
        if !message.is_empty() && lines.iter().position(|l| *l == message).is_none_or(|i| i + 1 < lines.len()) {
            return Some(Ask::Login);
        }
        let lower = tail.to_lowercase();
        let masked = !["user", "name", "group", "realm"].iter().any(|w| lower.contains(w));
        Some(Ask::Prompt(Prompt { masked, ..prompt("question", tail.trim().trim_end_matches(':').to_string()) }))
    });
    match ask {
        Some(Ask::Prompt(prompt)) => {
            with(|s| s.prompt = Some(prompt));
            publish();
        }
        Some(Ask::Login) => ask_login("The username or password was rejected."),
        Some(Ask::Fail(text)) => {
            stop_process();
            fail(text.into(), false);
        }
        None => {}
    }
}

/// openconnect's choice prompt, "GROUP: [Staff|Guests]:", as its label and choices.
fn choice(tail: &str) -> Option<(String, Vec<String>)> {
    let t = tail.strip_suffix(char::is_whitespace).unwrap_or(tail).strip_suffix("]:")?;
    let (label, choices) = t.split_once('[')?;
    let label = label.trim_end();
    Some((label.strip_suffix(':').unwrap_or(label).to_string(), choices.split('|').map(str::to_string).collect()))
}

/// nmcli's secret prompt, "Password (vpn.secrets.password): ", as its label and field.
fn nmcli_prompt(tail: &str) -> Option<(String, String)> {
    let (label, field) = tail.strip_suffix("): ")?.rsplit_once(" (")?;
    let plain = !field.is_empty() && !field.contains(|c: char| c == '(' || c == ')' || c.is_whitespace());
    plain.then(|| (label.to_string(), field.to_string()))
}

/// Codes, tokens, and challenge answers change every login.
fn one_time(text: &str) -> bool {
    let lower = text.to_lowercase();
    let pin = lower.match_indices("pin").any(|(i, _)| !lower[i + 3..].starts_with(|c: char| c.is_alphanumeric() || c == '_'));
    pin || ["otp", "token", "challenge", "code"].iter().any(|w| lower.contains(w))
}

/// vpn.data as nmcli prints it, "key = value, key = value", in order.
fn vpn_data(text: &str) -> Vec<(String, String)> {
    let mut items = Vec::new();
    let mut start = 0;
    for (at, _) in text.match_indices(", ") {
        // A separator is one followed by "key = ".
        let rest = &text[at + 2..];
        if rest.find(" = ").is_some_and(|eq| eq > 0 && !rest[..eq].contains([',', '='])) {
            items.push(&text[start..at]);
            start = at + 2;
        }
    }
    items.push(&text[start..]);
    items.iter().filter_map(|i| i.split_once(" = ").filter(|(k, _)| !k.is_empty())).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

pub fn answer(text: &str) {
    let ok = with(|s| {
        let (x, asked) = (s.session.as_mut()?, s.prompt.take()?);
        if asked.kind == "login" {
            s.prompt = Some(asked);
            return None;
        }
        if asked.kind == "choice" {
            x.authgroup = text.into();
        } else if !x.openconnect && x.field.find('.').is_some_and(|i| i > 0) && !one_time(&format!("{} {}", asked.label, x.field)) {
            x.answers.push((x.field.clone(), text.into()));
        }
        Some(())
    });
    if ok.is_some() {
        reply(text);
        publish();
    }
}

/// Answers the waiting prompt; its line leaves the transcript, so the next prompt's message
/// is real output.
fn reply(text: &str) {
    with(|s| {
        let Some(x) = s.session.as_mut() else { return };
        x.transcript.truncate(x.transcript.rfind('\n').map_or(0, |i| i + 1));
        if let Some(stdin) = x.stdin.as_mut() {
            let _ = writeln!(stdin, "{text}");
        }
    });
}

fn last_line(text: &str) -> String {
    let skip = |l: &&str| *l != "***" && !l.contains("Failed to complete authentication") && !l.contains("User input required");
    text.trim().lines().rfind(skip).map(|l| l.trim_start_matches("Error: ").trim().to_string()).unwrap_or_default()
}

fn exited(code: i32) {
    let Some(x) = with(|s| s.session.take()) else { return };
    if code == 0 {
        save(&x);
        return finish();
    }
    if x.openconnect && x.transcript.contains("failed verification") {
        fail("The VPN server's certificate isn't trusted.".into(), false);
    } else {
        let line = last_line(&x.transcript);
        fail(if line.is_empty() { "Could not connect.".into() } else { line }, !x.openconnect && x.used_saved);
    }
}

/// Writes the credentials this login used to the Secret Service.
fn save(x: &Session) {
    let fields: Vec<(String, String)> = if x.openconnect {
        let mut f = Vec::new();
        if !x.password.is_empty() {
            f.push(("password".into(), x.password.clone()));
        }
        if x.user != x.saved_user {
            f.push(("user".into(), x.user.clone()));
        }
        if !x.authgroup.is_empty() {
            f.push(("authgroup".into(), x.authgroup.clone()));
        }
        f
    } else {
        x.answers.clone()
    };
    if fields.is_empty() {
        return;
    }
    let input: String = fields.iter().map(|(k, v)| format!("{k}\n{v}\n")).collect();
    let name = nm::vpns().into_iter().find(|(p, _)| p.uuid == x.uuid).map_or("VPN".into(), |(p, _)| p.id);
    let args = strings(&["store", &x.uuid, &name]);
    let _ = slint::spawn_local(async move {
        output(&args, &input).await;
    });
}

fn fail(text: String, can_retry: bool) {
    with(|s| s.error = Some(Failure { uuid: s.op.as_ref().map(|(u, _)| u.clone()).unwrap_or_default(), text, can_retry }));
    finish();
}

fn finish() {
    with(|s| {
        s.op = None;
        s.prompt = None;
        s.session = None;
    });
    DELAY.with(slint::Timer::stop);
    publish();
}

pub fn cancel() {
    stop_process();
    with(|s| s.generation += 1);
    finish();
}

pub fn disconnect(uuid: &str) {
    let Some(active) = nm::active_path(uuid).filter(|_| with(|s| s.op.is_none())) else { return };
    with(|s| {
        s.op = Some((uuid.into(), Kind::Disconnect));
        s.error = None;
    });
    publish();
    let uuid = uuid.to_string();
    let _ = slint::spawn_local(async move {
        let done = nm::deactivate(active).await;
        with(|s| {
            s.op = None;
            if let Err(text) = done {
                s.error = Some(Failure { uuid, text: if text.is_empty() { "Could not disconnect.".into() } else { text }, can_retry: false });
            }
        });
        publish();
    });
}

pub fn describe() -> String {
    nm::vpns().iter().map(|(p, state)| format!("{} {} {}", p.uuid, if *state == 2 { "up" } else { "down" }, p.id)).collect::<Vec<_>>().join("\n")
}

pub fn publish() {
    let profiles = nm::vpns();
    let (rows, prompt) = with(|s| {
        let rows: Vec<VpnItem> = profiles
            .iter()
            .map(|(p, state)| {
                let kind = if p.kind == "wireguard" { "WireGuard" } else { "VPN" };
                let prompting = s.prompt.as_ref().is_some_and(|x| x.uuid == p.uuid);
                let op = s.op.as_ref().filter(|(u, _)| *u == p.uuid).map(|(_, k)| k);
                let detail = match (prompting, op, state) {
                    (true, _, _) => "Signing in",
                    (_, Some(Kind::Connect), 0 | 2) => "Connecting…",
                    (_, Some(Kind::Disconnect), 0 | 2) => "Disconnecting…",
                    (_, _, 1) => "Connecting…",
                    (_, _, 2) => "Connected",
                    (_, _, 3) => "Disconnecting…",
                    _ => "Off",
                };
                let error = s.error.as_ref().filter(|e| e.uuid == p.uuid);
                VpnItem {
                    uuid: p.uuid.as_str().into(),
                    name: p.id.as_str().into(),
                    subtitle: format!("{kind} · {detail}").into(),
                    connected: *state == 2,
                    busy: !prompting && (op.is_some() || matches!(state, 1 | 3)),
                    can_retry: error.is_some_and(|e| e.can_retry),
                    error: error.map_or("", |e| &e.text).into(),
                }
            })
            .collect();
        (rows, s.prompt.clone().unwrap_or_default())
    });
    let (rows_model, choices) = (ROWS.with(Rc::clone), CHOICES.with(Rc::clone));
    crate::components::sync_rows(&rows_model, rows);
    let options: Vec<SharedString> = prompt.choices.iter().map(|c| c.as_str().into()).collect();
    crate::components::sync_rows(&choices, options);
    windows::publish("network.vpn", move |w| {
        let g = w.global::<crate::Network>();
        g.set_vpns(ModelRc::from(rows_model.clone()));
        g.set_vpn_prompt_uuid(prompt.uuid.as_str().into());
        g.set_vpn_prompt_kind(prompt.kind.into());
        g.set_vpn_prompt_message(prompt.message.as_str().into());
        g.set_vpn_prompt_label(prompt.label.as_str().into());
        g.set_vpn_prompt_user(prompt.user.as_str().into());
        g.set_vpn_prompt_need_user(prompt.need_user);
        g.set_vpn_prompt_masked(prompt.masked);
        g.set_vpn_prompt_choices(ModelRc::from(choices.clone()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_login_prompts() {
        assert_eq!(choice("GROUP: [Staff|Guests]: "), Some(("GROUP".into(), vec!["Staff".into(), "Guests".into()])));
        assert_eq!(choice("Password: "), None);
        assert_eq!(nmcli_prompt("Password (vpn.secrets.password): "), Some(("Password".into(), "vpn.secrets.password".into())));
        assert_eq!(nmcli_prompt("Password: "), None);
        assert!(one_time("Enter OTP code"));
        assert!(one_time("PIN"));
        assert!(!one_time("Password vpn.secrets.password"));
        assert!(!one_time("Pinned certificate"));
    }

    #[test]
    fn reads_vpn_data() {
        let data = vpn_data("gateway = vpn.example.com, protocol = anyconnect, form:main:group = Staff, Ops");
        let get = |k: &str| data.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
        assert_eq!(get("gateway"), Some("vpn.example.com"));
        assert_eq!(get("protocol"), Some("anyconnect"));
        assert_eq!(get("form:main:group"), Some("Staff, Ops"));
    }
}
