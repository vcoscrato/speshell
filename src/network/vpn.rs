//! NetworkManager owns the VPN and WireGuard profiles. Its CLI handles plugin
//! prompts. OpenConnect authenticates first, with its private output piped to
//! NetworkManager separately from the prompts shown in the panel.

use std::{
    cell::RefCell,
    collections::HashMap,
    io::Write,
    os::unix::process::CommandExt,
    process::{Command, Stdio},
    rc::Rc,
    time::Duration,
};

use futures_lite::{AsyncReadExt, AsyncWriteExt};
use slint::{SharedString, VecModel};

use super::nm::{self, Link};
use crate::bar::panels;
use crate::core::{self, bus, windows};
use crate::launcher;
use crate::{PanelName, VpnItem, VpnPrompt, VpnPromptKind};

enum Kind {
    Connect,
    Disconnect,
}

/// What the login is asking.
#[derive(Clone, Default)]
struct Prompt {
    uuid: String,
    kind: VpnPromptKind,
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
    tried: std::collections::HashSet<String>,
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

pub fn models() -> (Rc<VecModel<VpnItem>>, Rc<VecModel<SharedString>>) {
    (ROWS.with(Rc::clone), CHOICES.with(Rc::clone))
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with_borrow_mut(f)
}

async fn saved(uuid: &str, key: &str) -> String {
    core::command("secret-tool")
        .args(["lookup", "speshell-vpn", uuid, "field", key])
        .output()
        .await
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_owned())
        .unwrap_or_default()
}

/// What the launcher finds. The panel opens too: it may ask to log in, and says how it goes.
pub fn asks() -> Vec<launcher::Ask> {
    let ask = |(profile, link): (nm::Profile, Link)| {
        let (up, uuid) = (link == Link::On, profile.uuid);
        let switch = move || {
            if up {
                disconnect(&uuid);
            } else {
                connect(&uuid, false);
            }
            panels::open_at(PanelName::Network, "", None);
            Ok(())
        };
        let (does, about) = if up { ("Disconnect", "VPN  ·  Connected") } else { ("Connect", "VPN") };
        launcher::Ask::new("vpn", profile.id, does, switch).about(about).words("vpn network")
    };
    nm::vpns().into_iter().map(ask).collect()
}

pub fn connect(uuid: &str, fresh: bool) {
    if with(|s| s.op.is_some()) {
        return;
    }
    with(|s| {
        s.generation += 1;
        (s.op, s.error, s.prompt, s.session) =
            (Some((uuid.into(), Kind::Connect)), None, None, Some(Session { uuid: uuid.into(), fresh, ..Default::default() }));
    });
    publish();
    let generation = with(|s| s.generation);
    let uuid = uuid.to_string();
    let _ = slint::spawn_local(async move {
        let settings = nm::vpn_settings(&uuid).await;
        if !current(generation) {
            return;
        }
        let settings = match settings {
            Ok(settings) => settings,
            Err(error) => return fail(error, false),
        };
        if !bus::text(&settings, "service-type").is_some_and(|service| service.ends_with(".openconnect")) {
            let mut cmd = Command::new("nmcli");
            cmd.args(["--ask", "connection", "up", "uuid", &uuid]);
            launch_session(cmd, None);
            return;
        }
        let data = bus::get::<HashMap<String, String>>(&settings, "data").unwrap_or_default();
        let user = saved(&uuid, "user").await;
        let group = saved(&uuid, "authgroup").await;
        let password = if fresh { String::new() } else { saved(&uuid, "password").await };
        if !current(generation) {
            return;
        }
        let ready = with(|s| {
            let x = s.session.as_mut().unwrap();
            (x.openconnect, x.gateway, x.protocol) =
                (true, data.get("gateway").cloned().unwrap_or_default(), data.get("protocol").cloned().unwrap_or_else(|| "anyconnect".into()));
            x.form = data
                .iter()
                .filter_map(|(k, v)| {
                    k.strip_prefix("form:")?.split_once(':').filter(|(a, b)| !a.is_empty() && !b.is_empty()).map(|(a, b)| format!("{a}:{b}={v}"))
                })
                .collect();
            x.user = if user.is_empty() { bus::text(&settings, "user-name").unwrap_or_default() } else { user.clone() };
            (x.saved_user, x.authgroup, x.password) = (user, group, password);
            !x.user.is_empty() && !x.password.is_empty()
        });
        if ready { start_openconnect() } else { ask_login("") }
    });
}

fn current(generation: u32) -> bool {
    with(|s| s.generation == generation && s.session.is_some())
}

/// `message` says why the login form came back; `live` when openconnect waits at it.
fn ask_login(message: &str) {
    with(|s| {
        let Some(x) = &s.session else { return };
        s.prompt = Some(Prompt {
            uuid: x.uuid.clone(),
            kind: VpnPromptKind::Login,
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
        if asked.kind != VpnPromptKind::Login || password.is_empty() || (asked.need_user && user.is_empty()) {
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
    let Some((cmd, password)) = with(|s| {
        let x = s.session.as_ref()?;
        let mut cmd = Command::new("openconnect");
        cmd.args(["--authenticate", "--non-inter", "--passwd-on-stdin"]).arg(format!("--protocol={}", x.protocol));
        if !x.user.is_empty() {
            cmd.arg(format!("--user={}", x.user));
        }
        if !x.authgroup.is_empty() {
            cmd.arg(format!("--authgroup={}", x.authgroup));
        }
        for field in &x.form {
            cmd.arg(format!("--form-entry={field}"));
        }
        cmd.args(["--", &x.gateway]);
        Some((cmd, x.password.clone()))
    }) else {
        return;
    };
    launch_session(cmd, Some(password));
}

/// Parse shell quoting without executing the response. No token is displayed or put on argv.
fn credentials(output: &str) -> Option<String> {
    let mut fields = HashMap::new();
    for line in output.lines() {
        let values = shlex::split(line)?;
        if let [assignment] = values.as_slice()
            && let Some((key, value)) = assignment.split_once('=')
            && !value.contains(['\r', '\n'])
        {
            fields.insert(key.to_string(), value.to_string());
        }
    }
    let get = |field: &str| fields.get(field).filter(|v| !v.is_empty());
    let cookie = get("COOKIE")?;
    let gateway = get("CONNECT_URL").or_else(|| get("HOST"))?;
    let fingerprint = get("FINGERPRINT")?;
    let mut data = format!("vpn.secrets.cookie:{cookie}\nvpn.secrets.gateway:{gateway}\nvpn.secrets.gwcert:{fingerprint}\n");
    if let Some(value) = get("RESOLVE") {
        data.push_str(&format!("vpn.secrets.resolve:{value}\n"));
    }
    Some(data)
}

fn launch_session(cmd: Command, password: Option<String>) {
    stop_process();
    let generation = with(|s| {
        s.generation += 1;
        if let Some(x) = s.session.as_mut() {
            x.transcript.clear();
        }
        s.generation
    });
    let _ = slint::spawn_local(async move {
        if !current(generation) {
            return;
        }
        let result = converse(cmd, password, generation).await;
        if current(generation) {
            match result {
                Ok(code) => exited(code),
                Err(e) => fail(format!("VPN login failed: {e}"), false),
            }
        }
    });
}

async fn converse(mut cmd: Command, password: Option<String>, generation: u32) -> std::io::Result<i32> {
    let (reader, writer) = std::io::pipe()?;
    let mut prompts = async_io::Async::new(reader)?;
    cmd.env("LC_ALL", "C").process_group(0);
    let mut command = core::with_pdeathsig(cmd);
    let stdout = if password.is_some() { Stdio::piped() } else { writer.try_clone()?.into() };
    let mut child = command.stdin(Stdio::piped()).stdout(stdout).stderr(writer).kill_on_drop(true).spawn()?;
    drop(command);
    let mut stdin = core::writer(child.stdin.take().unwrap()).ok_or(std::io::ErrorKind::BrokenPipe)?;
    if let Some(first) = &password {
        writeln!(stdin, "{first}")?;
    }
    with(|s| {
        if let Some(x) = s.session.as_mut() {
            (x.stdin, x.group) = (Some(stdin), Some(child.id() as i32));
        }
    });
    let read = async {
        let mut buf = [0; 4096];
        while let Ok(n @ 1..) = prompts.read(&mut buf).await {
            heard(generation, &String::from_utf8_lossy(&buf[..n]));
        }
    };
    let (output, ()) = futures_lite::future::zip(child.output(), read).await;
    let output = output?;
    if !current(generation) || !output.status.success() || password.is_none() {
        return Ok(output.status.code().unwrap_or(-1));
    }
    let data = credentials(&String::from_utf8_lossy(&output.stdout)).ok_or_else(|| std::io::Error::other("Incomplete OpenConnect response"))?;
    DELAY.with(slint::Timer::stop);
    let uuid = with(|s| s.session.as_ref().unwrap().uuid.clone());
    let mut cmd = Command::new("nmcli");
    cmd.args(["connection", "up", "uuid", &uuid, "passwd-file", "/dev/stdin"]).process_group(0);
    let mut nm = core::with_pdeathsig(cmd).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true).spawn()?;
    with(|s| {
        let x = s.session.as_mut().unwrap();
        (x.stdin, x.group) = (None, Some(nm.id() as i32));
        x.transcript.clear();
    });
    nm.stdin.take().unwrap().write_all(data.as_bytes()).await?;
    let result = nm.output().await?;
    if current(generation) && !result.status.success() {
        heard(generation, &String::from_utf8_lossy(&result.stderr));
    }
    Ok(result.status.code().unwrap_or(-1))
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

/// What a program that went quiet waits for.
enum Prompted {
    Prompt(Prompt),
    Lookup(Prompt, String, u32),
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
            let prompt = Prompt { masked, ..prompt(VpnPromptKind::Question, label) };
            x.field = field.clone();
            if masked && !x.fresh && field.contains('.') && x.tried.insert(field.clone()) {
                return Some(Prompted::Lookup(prompt, field, s.generation));
            }
            return Some(Prompted::Prompt(prompt));
        }
        let lower = x.transcript.to_lowercase();
        if lower.contains("saml") || lower.contains("single sign-on") {
            return Some(Prompted::Fail("This VPN signs in through a web browser, which Speshell can't do."));
        }
        if let Some((label, choices)) = choice(tail) {
            return Some(Prompted::Prompt(Prompt { choices, ..prompt(VpnPromptKind::Choice, label) }));
        }
        if !message.is_empty() && lines[..lines.len().saturating_sub(1)].iter().any(|l| l.trim() == message) {
            return Some(Prompted::Login);
        }
        let lower = tail.to_lowercase();
        let masked = !["user", "name", "group", "realm"].iter().any(|w| lower.contains(w));
        Some(Prompted::Prompt(Prompt { masked, ..prompt(VpnPromptKind::Question, tail.trim().trim_end_matches(':').to_string()) }))
    });
    match ask {
        Some(Prompted::Lookup(prompt, field, generation)) => {
            let _ = slint::spawn_local(async move {
                let value = saved(&prompt.uuid, &field).await;
                if !current(generation) || !with(|s| s.session.as_ref().is_some_and(|x| x.field == field)) {
                    return;
                }
                if value.is_empty() {
                    with(|s| s.prompt = Some(prompt));
                    publish();
                } else {
                    with(|s| s.session.as_mut().unwrap().used_saved = true);
                    reply(&value);
                }
            });
        }
        Some(Prompted::Prompt(prompt)) => {
            with(|s| s.prompt = Some(prompt));
            publish();
        }
        Some(Prompted::Login) => ask_login("The username or password was rejected."),
        Some(Prompted::Fail(text)) => {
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

pub fn answer(text: &str) {
    let ok = with(|s| {
        let (x, asked) = (s.session.as_mut()?, s.prompt.take()?);
        if asked.kind == VpnPromptKind::Login {
            s.prompt = Some(asked);
            return None;
        }
        if asked.kind == VpnPromptKind::Choice {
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
        [
            (!x.password.is_empty()).then(|| ("password".into(), x.password.clone())),
            (x.user != x.saved_user).then(|| ("user".into(), x.user.clone())),
            (!x.authgroup.is_empty()).then(|| ("authgroup".into(), x.authgroup.clone())),
        ]
        .into_iter()
        .flatten()
        .collect()
    } else {
        x.answers.clone()
    };
    if fields.is_empty() {
        return;
    }
    let name = nm::vpns().into_iter().find(|(p, _)| p.uuid == x.uuid).map_or("VPN".into(), |(p, _)| p.id);
    let uuid = x.uuid.clone();
    let _ = slint::spawn_local(async move {
        for (field, value) in fields {
            let Ok(mut child) = core::command("secret-tool")
                .args(["store", &format!("--label={name} VPN · {field}"), "speshell-vpn", &uuid, "field", &field])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            else {
                return;
            };
            let _ = child.stdin.take().unwrap().write_all(value.as_bytes()).await;
            let _ = child.status().await;
        }
    });
}

fn fail(text: String, can_retry: bool) {
    with(|s| s.error = Some(Failure { uuid: s.op.as_ref().map(|(u, _)| u.clone()).unwrap_or_default(), text, can_retry }));
    finish();
}

fn finish() {
    with(|s| (s.op, s.prompt, s.session) = (None, None, None));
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
    with(|s| (s.op, s.error) = (Some((uuid.into(), Kind::Disconnect)), None));
    publish();
    let uuid = uuid.to_string();
    let _ = slint::spawn_local(async move {
        let done = nm::deactivate(&active).await;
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
    nm::vpns().iter().map(|(p, link)| format!("{} {} {}", p.uuid, if *link == Link::On { "up" } else { "down" }, p.id)).collect::<Vec<_>>().join("\n")
}

pub fn publish() {
    let profiles = nm::vpns();
    let (rows, prompt) = with(|s| {
        let rows: Vec<VpnItem> = profiles
            .iter()
            .map(|(p, link)| {
                let kind = if p.kind == "wireguard" { "WireGuard" } else { "VPN" };
                let prompting = s.prompt.as_ref().is_some_and(|x| x.uuid == p.uuid);
                let op = s.op.as_ref().filter(|(u, _)| *u == p.uuid).map(|(_, k)| k);
                let detail = match (prompting, op, link) {
                    (true, _, _) => "Signing in",
                    (_, Some(Kind::Connect), Link::Off | Link::On) => "Connecting…",
                    (_, Some(Kind::Disconnect), Link::Off | Link::On) => "Disconnecting…",
                    (_, _, Link::Connecting) => "Connecting…",
                    (_, _, Link::On) => "Connected",
                    (_, _, Link::Leaving) => "Disconnecting…",
                    (_, _, Link::Off) => "Off",
                };
                let error = s.error.as_ref().filter(|e| e.uuid == p.uuid);
                VpnItem {
                    uuid: p.uuid.as_str().into(),
                    name: p.id.as_str().into(),
                    subtitle: format!("{kind} · {detail}").into(),
                    connected: *link == Link::On,
                    busy: !prompting && (op.is_some() || matches!(link, Link::Connecting | Link::Leaving)),
                    can_retry: error.is_some_and(|e| e.can_retry),
                    error: error.map_or("", |e| &e.text).into(),
                }
            })
            .collect();
        (rows, s.prompt.clone().unwrap_or_default())
    });
    ROWS.with(|m| crate::components::sync_rows(m, rows));
    let options: Vec<SharedString> = prompt.choices.iter().map(|c| c.as_str().into()).collect();
    CHOICES.with(|m| crate::components::sync_rows(m, options));
    let prompt = VpnPrompt {
        uuid: prompt.uuid.into(),
        kind: prompt.kind,
        message: prompt.message.into(),
        label: prompt.label.into(),
        masked: prompt.masked,
        user: prompt.user.into(),
        need_user: prompt.need_user,
    };
    windows::publish("network.vpn", move |w| w.global::<crate::Network>().set_vpn_prompt(prompt.clone()));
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
    fn parses_only_complete_openconnect_responses() {
        let reply = "COOKIE='a=b c'\nHOST='host'\nCONNECT_URL='https://vpn.example/'\nFINGERPRINT='pin'\nRESOLVE='host:ip'\n";
        assert_eq!(
            credentials(reply).unwrap(),
            "vpn.secrets.cookie:a=b c\nvpn.secrets.gateway:https://vpn.example/\nvpn.secrets.gwcert:pin\nvpn.secrets.resolve:host:ip\n"
        );
        assert!(credentials("COOKIE='incomplete'").is_none());
        assert!(credentials("COOKIE='bad\nHOST=x\nFINGERPRINT=y").is_none());
    }
}
