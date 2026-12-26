//! Tailscale, through tailscaled's LocalAPI on its unix socket: whether this device is on the
//! tailnet, and switching it. One request stays open on the IPN bus, where tailscaled tells
//! every change of state and the login page to open; switching edits the prefs, and a
//! switch up that finds the device signed out asks for an interactive login. Nothing runs
//! while tailscaled isn't there: opening the network panel, or the network changing, looks
//! again. Switching needs the user to be tailscaled's operator.

use std::{cell::RefCell, io, os::unix::net::UnixStream, path::Path, time::Duration};

use async_io::Async;
use futures_lite::{AsyncWriteExt, io::BufReader};

use crate::TailscaleState;
use crate::core::{
    Task,
    http::{MAX_BODY, Response},
    launch, windows, within,
};

const SOCKET: &str = "/var/run/tailscale/tailscaled.sock";
/// How long tailscaled has to answer a request (its headers) or finish an error reply.
const TIMEOUT: Duration = Duration::from_secs(10);
/// The bus's notifications: the initial state (2), without network maps (8192).
const WATCH: &str = "/localapi/v0/watch-ipn-bus?mask=8194";
const OPERATOR: &str = "Switching Tailscale needs you as its operator: run sudo tailscale set --operator=$USER once.";

/// tailscaled's ipn.State values this shows.
const NEEDS_LOGIN: u64 = 2;
const NEEDS_MACHINE_AUTH: u64 = 3;
const STARTING: u64 = 5;
const RUNNING: u64 = 6;

#[derive(Clone, Copy, Default, PartialEq)]
enum Phase {
    #[default]
    Absent,
    Down,
    Up(u64),
}

struct Switch {
    up: bool,
    login_asked: bool,
}

#[derive(Default)]
struct State {
    phase: Phase,
    switch: Option<Switch>,
    auth_url: String,
    error: String,
    watch: Option<Task>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn backend() -> u64 {
    with(|s| if let Phase::Up(state) = s.phase { state } else { 0 })
}

fn silent() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "Tailscale didn't answer.")
}

async fn error_text(response: Response<impl futures_lite::AsyncBufRead + Unpin>) -> String {
    match within(TIMEOUT, response.body()).await.unwrap_or_else(|| Err(silent())) {
        Ok(body) => String::from_utf8_lossy(&body).trim().to_string(),
        Err(e) => e.to_string(),
    }
}

/// Sends a request to the LocalAPI; the response comes as it is read. A tailscaled that
/// doesn't answer within `TIMEOUT` fails it.
async fn request(method: &str, path: &str, body: &str) -> io::Result<Response<BufReader<Async<UnixStream>>>> {
    let sent = async {
        let mut stream = Async::<UnixStream>::connect(SOCKET).await?;
        let head = format!("{method} {path} HTTP/1.1\r\nHost: local-tailscaled.sock\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        stream.write_all(head.as_bytes()).await?;
        Response::read(BufReader::new(stream)).await
    };
    within(TIMEOUT, sent).await.unwrap_or_else(|| Err(silent()))
}

/// What a bus notification says: tailscaled's state, a login page, both when it tells.
fn notification(line: &[u8]) -> Option<(Option<u64>, Option<String>)> {
    let v: serde_json::Value = serde_json::from_slice(line).ok()?;
    Some((v["State"].as_u64(), v["BrowseToURL"].as_str().map(str::to_string)))
}

/// The IPN stream can split a message across chunks or send several in one.
/// Buffer only the unfinished line and apply the limit to each message.
fn feed(pending: &mut Vec<u8>, bytes: &[u8], mut emit: impl FnMut(&[u8])) -> io::Result<()> {
    for part in bytes.split_inclusive(|&b| b == b'\n') {
        if part.len() > MAX_BODY - pending.len() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        pending.extend_from_slice(part);
        if part.ends_with(b"\n") {
            emit(pending);
            pending.clear();
        }
    }
    Ok(())
}

/// Watches the bus while tailscaled answers.
fn watch() {
    if with(|s| s.watch.is_some()) {
        return;
    }
    if !Path::new(SOCKET).exists() {
        return with(|s| s.phase = Phase::Absent);
    }
    let task = crate::core::spawn(async {
        let watched = async {
            let mut response = request("GET", WATCH, "").await?;
            if response.status != 200 {
                return Err(io::ErrorKind::ConnectionRefused.into());
            }
            with(|s| s.phase = Phase::Up(0));
            let mut pending = Vec::new();
            while let Some(piece) = response.next().await? {
                feed(&mut pending, &piece, |line| {
                    if let Some((state, url)) = notification(line) {
                        heard(state, url);
                    }
                })?;
            }
            io::Result::Ok(())
        };
        let _ = watched.await;
        with(|s| {
            s.phase = if Path::new(SOCKET).exists() { Phase::Down } else { Phase::Absent };
            s.switch = None;
            s.auth_url.clear();
            // The task ends here; its handle goes with it.
            drop(s.watch.take());
        });
        publish();
    });
    with(|s| s.watch = Some(task));
}

fn heard(state: Option<u64>, url: Option<String>) {
    let open = with(|s| {
        if let Some(state) = state {
            s.phase = Phase::Up(state);
        }
        // A login page only for a switch up this started.
        let url = url.filter(|_| s.switch.as_ref().is_some_and(|w| w.up) && s.auth_url.is_empty())?;
        s.auth_url = url.clone();
        Some(url)
    });
    if let Some(url) = open {
        open_page(url);
    }
    settle();
}

/// Ends the switch once tailscaled is where it was asked to go; a switch up that finds the
/// device signed out asks for a login, once.
fn settle() {
    let state = backend();
    let login = with(|s| {
        let switch = s.switch.as_mut()?;
        let reached = if switch.up { matches!(state, RUNNING | NEEDS_MACHINE_AUTH) } else { !matches!(state, RUNNING | STARTING) };
        if !reached {
            return (switch.up && state == NEEDS_LOGIN && !std::mem::replace(&mut switch.login_asked, true)).then_some(());
        }
        s.switch = None;
        s.auth_url.clear();
        None
    });
    if login.is_some() {
        let _ = slint::spawn_local(async {
            match request("POST", "/localapi/v0/login-interactive", "").await {
                Ok(r) if r.status < 300 => {}
                Ok(r) => fail(r.status, error_text(r).await),
                Err(e) => fail(0, e.to_string()),
            }
        });
    }
    publish();
}

fn fail(status: u16, text: String) {
    with(|s| {
        s.error = if status == 403 { OPERATOR.into() } else { text.lines().last().filter(|l| !l.is_empty()).unwrap_or("Tailscale didn't switch.").into() };
        s.switch = None;
        s.auth_url.clear();
    });
    publish();
}

pub fn set_up(up: bool) {
    let phase = with(|s| if s.switch.is_some() { Phase::Absent } else { s.phase });
    if phase == Phase::Absent {
        return;
    }
    if phase == Phase::Down {
        watch();
    }
    with(|s| {
        s.switch = Some(Switch { up, login_asked: false });
        s.error.clear();
    });
    publish();
    let _ = slint::spawn_local(async move {
        let body = format!(r#"{{"WantRunning":{up},"WantRunningSet":true}}"#);
        match request("PATCH", "/localapi/v0/prefs", &body).await {
            Ok(r) if r.status == 200 => settle(),
            Ok(r) => fail(r.status, error_text(r).await),
            Err(e) => fail(0, e.to_string()),
        }
    });
}

/// Stops waiting for a switch (and its login).
pub fn cancel() {
    with(|s| {
        s.switch = None;
        s.auth_url.clear();
    });
    publish();
}

/// Opens the login's page in the browser, out from under the panels.
fn open_page(url: String) {
    launch::run("xdg-open", &["xdg-open".into(), url], None);
    crate::bar::panels::close();
}

pub fn open_login() {
    let url = with(|s| s.auth_url.clone());
    if !url.is_empty() {
        open_page(url);
    }
}

/// Looks for tailscaled again when it isn't being watched.
pub fn refresh() {
    watch();
    publish();
}

pub fn describe() -> String {
    with(|s| match s.phase {
        Phase::Absent => "absent".into(),
        Phase::Down => "down".into(),
        Phase::Up(state) => format!("state={state}{}", if s.switch.is_some() { ", switching" } else { "" }),
    })
}

fn publish() {
    let state = with(|s| {
        let state = if let Phase::Up(state) = s.phase { state } else { 0 };
        let detail = match (&s.switch, state) {
            _ if !s.auth_url.is_empty() => "Finish signing in in your browser",
            (Some(switch), _) if !switch.up => "Disconnecting…",
            (Some(_), _) | (None, STARTING) => "Connecting…",
            (None, NEEDS_LOGIN) => "Signed out",
            (None, NEEDS_MACHINE_AUTH) => "Waiting for admin approval",
            _ => "",
        };
        TailscaleState {
            visible: s.phase != Phase::Absent,
            connected: state == RUNNING,
            busy: s.switch.is_some() || state == STARTING,
            detail: detail.into(),
            auth_url: s.auth_url.as_str().into(),
            error: s.error.as_str().into(),
        }
    });
    windows::publish("network.tailscale", move |w| w.global::<crate::Network>().set_tailscale(state.clone()));
}

pub fn start() {
    refresh();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_ipn_bus_stream() {
        let line1 = r#"{"Version":"1.104.7","State":6,"Prefs":{"WantRunning":true}}"#;
        let line2 = r#"{"BrowseToURL":"https://login.tailscale.com/a/abc123"}"#;
        let body = format!("{line1}\n{}", &line2[..10]);
        let raw = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n{:x}\r\n{}\n\r\n0\r\n\r\n",
            body.len(),
            line2.len() - 9,
            &line2[10..]
        );
        let notes = futures_lite::future::block_on(async {
            let mut response = Response::read(raw.as_bytes()).await.unwrap();
            assert_eq!(response.status, 200);
            let (mut pending, mut notes) = (Vec::new(), Vec::new());
            while let Some(piece) = response.next().await.unwrap() {
                feed(&mut pending, &piece, |line| notes.extend(notification(line))).unwrap();
            }
            notes
        });
        assert_eq!(notes, [(Some(RUNNING), None), (None, Some("https://login.tailscale.com/a/abc123".into()))]);
    }

    #[test]
    fn bounds_individual_messages_across_chunks() {
        let mut pending = vec![b'x'; MAX_BODY - 1];
        let mut lengths = Vec::new();
        feed(&mut pending, b"\nnext\npartial", |line| lengths.push(line.len())).unwrap();
        assert_eq!(lengths, [MAX_BODY, 5]);
        assert_eq!(pending, b"partial");
        pending.resize(MAX_BODY, b'x');
        assert!(feed(&mut pending, b"\n", |_| unreachable!()).is_err());
    }

    #[test]
    fn reads_an_error_reply() {
        let raw = "HTTP/1.1 403 Forbidden\r\nContent-Length: 26\r\n\r\nprefs write access denied\n";
        let (status, text) = futures_lite::future::block_on(async {
            let response = Response::read(raw.as_bytes()).await.unwrap();
            (response.status, error_text(response).await)
        });
        assert_eq!((status, text.as_str()), (403, "prefs write access denied"));
    }
}
