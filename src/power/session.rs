//! systemd-logind on the system bus: the sleep delay inhibitor, lock/unlock signals,
//! LockedHint, hibernate capability, lid state, resume notifications, and session actions.

use std::{cell::RefCell, time::Duration};

use zbus::{
    Connection,
    zvariant::{OwnedFd, OwnedObjectPath},
};

use crate::core::{Listeners, bus, windows};

const LOGIN: &str = "org.freedesktop.login1";
const LOGIN_PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";

#[derive(Default)]
struct State {
    session: String,
    can_hibernate: bool,
    lid_closed: Option<bool>,
    inhibitor: Option<OwnedFd>,
    /// How long logind waits on a delay inhibitor (`InhibitDelayMaxUSec`).
    sleep_delay: Option<Duration>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static RESUME: Listeners = Listeners::new();
}

pub fn session() -> String {
    STATE.with(|s| s.borrow().session.clone())
}

pub fn lid_closed() -> Option<bool> {
    STATE.with(|s| s.borrow().lid_closed)
}

/// Lets logind go on to sleep, closing the delay inhibitor.
pub fn release_sleep() {
    STATE.with(|s| s.borrow_mut().inhibitor = None);
}

/// Whether sleep waits on the delay inhibitor.
pub fn holds_sleep() -> bool {
    STATE.with(|s| s.borrow().inhibitor.is_some())
}

/// How long the lock may hold sleep: logind's delay, less a margin to report failure in.
fn sleep_budget() -> Duration {
    let delay = STATE.with(|s| s.borrow().sleep_delay).unwrap_or(Duration::from_secs(5));
    delay.saturating_sub(Duration::from_millis(500)).max(Duration::from_millis(500))
}

/// Runs `f` after the system resumes from suspend or hibernate (`PrepareForSleep(false)`).
pub fn on_resume(f: impl Fn() + 'static) {
    RESUME.with(|r| r.push(f));
}

pub fn describe() -> String {
    STATE.with(|s| {
        let s = s.borrow();
        format!(
            "session={:?}, can_hibernate={}, lid_closed={:?}, inhibitor={}, sleep_delay={:?}",
            s.session,
            s.can_hibernate,
            s.lid_closed,
            s.inhibitor.is_some(),
            s.sleep_delay
        )
    })
}

pub fn set_locked_hint(locked: bool) {
    let path = session();
    if path.is_empty() {
        return;
    }
    let _ = slint::spawn_local(async move {
        let told = async { bus::call::<()>(&bus::system().await?, LOGIN, &path, SESSION, "SetLockedHint", &(locked,)).await };
        if let Err(e) = told.await {
            eprintln!("speshell: logind SetLockedHint: {e}");
        }
    });
}

pub async fn manager(method: &str) -> Result<(), String> {
    let conn = bus::system().await.map_err(|_| String::new())?;
    bus::call::<()>(&conn, LOGIN, LOGIN_PATH, MANAGER, method, &(true,)).await.map_err(|e| message(&e))
}

pub async fn terminate() -> Result<(), String> {
    let path = session();
    if path.is_empty() {
        return Err("No logind session.".into());
    }
    let conn = bus::system().await.map_err(|_| String::new())?;
    bus::call::<()>(&conn, LOGIN, &path, SESSION, "Terminate", &()).await.map_err(|e| message(&e))
}

fn message(e: &zbus::Error) -> String {
    bus::reason(e).and_then(|text| text.lines().next()).unwrap_or("").trim().to_string()
}

/// Resolves this user's graphical logind session ID (`XDG_SESSION_ID`, `GetSessionByPID`, or `User.Display`).
pub async fn session_id() -> Option<String> {
    if let Ok(id) = std::env::var("XDG_SESSION_ID")
        && !id.is_empty()
    {
        return Some(id);
    }
    let conn = bus::system().await.ok()?;
    if let Ok(path) = bus::call::<OwnedObjectPath>(&conn, LOGIN, LOGIN_PATH, MANAGER, "GetSessionByPID", &(std::process::id(),)).await
        && let Ok(id) = bus::property::<String>(&conn, LOGIN, &path, SESSION, "Id").await
        && !id.is_empty()
    {
        return Some(id);
    }
    let user: OwnedObjectPath = bus::call(&conn, LOGIN, LOGIN_PATH, MANAGER, "GetUser", &(unsafe { libc::getuid() },)).await.ok()?;
    let (id, display): (String, OwnedObjectPath) = bus::property(&conn, LOGIN, &user, "org.freedesktop.login1.User", "Display").await.ok()?;
    (!id.is_empty() && display.as_str() != "/").then_some(id)
}

async fn session_path(conn: &Connection) -> Option<String> {
    let id = std::env::var("XDG_SESSION_ID").unwrap_or_default();
    let path: OwnedObjectPath = if !id.is_empty() {
        bus::call(conn, LOGIN, LOGIN_PATH, MANAGER, "GetSession", &(id.as_str(),)).await.ok()?
    } else {
        let user: OwnedObjectPath = bus::call(conn, LOGIN, LOGIN_PATH, MANAGER, "GetUser", &(unsafe { libc::getuid() },)).await.ok()?;
        let (_, display): (String, OwnedObjectPath) = bus::property(conn, LOGIN, &user, "org.freedesktop.login1.User", "Display").await.ok()?;
        display
    };
    let s = path.to_string();
    (!s.is_empty() && s != "/").then_some(s)
}

async fn inhibit(conn: &Connection) -> Option<OwnedFd> {
    let held = bus::call(conn, LOGIN, LOGIN_PATH, MANAGER, "Inhibit", &("sleep", "Speshell", "Locking the screen first", "delay")).await;
    held.map_err(|e| eprintln!("speshell: logind Inhibit: {e}")).ok()
}

async fn sync(conn: &Connection) {
    let session = session_path(conn).await.unwrap_or_default();
    let can_hibernate = bus::call::<String>(conn, LOGIN, LOGIN_PATH, MANAGER, "CanHibernate", &()).await.is_ok_and(|s| s == "yes");
    let lid_closed = bus::property::<bool>(conn, LOGIN, LOGIN_PATH, MANAGER, "LidClosed").await.ok();
    let sleep_delay = bus::property::<u64>(conn, LOGIN, LOGIN_PATH, MANAGER, "InhibitDelayMaxUSec").await.ok().map(Duration::from_micros);
    let inhibitor = inhibit(conn).await;
    STATE.with(|s| *s.borrow_mut() = State { session, can_hibernate, lid_closed, inhibitor, sleep_delay });
    windows::publish("power.hibernate", move |w| w.global::<crate::Power>().set_can_hibernate(can_hibernate));
    // logind may have restarted without the hint.
    set_locked_hint(crate::lock::confirmed());
    super::lid::follow();
}

async fn follow() -> zbus::Result<()> {
    let conn = bus::system().await?;
    let sleep = bus::signals(&conn, |r| r.sender(LOGIN)?.path(LOGIN_PATH)?.interface(MANAGER)?.member("PrepareForSleep")).await?;
    let lid = bus::signals(&conn, |r| bus::changes(r.sender(LOGIN)?.path(LOGIN_PATH)?)?.arg(0, MANAGER)).await?;
    let sessions = bus::signals(&conn, |r| r.sender(LOGIN)?.path_namespace("/org/freedesktop/login1/session")?.interface(SESSION)).await?;
    let (mut login, mut owner) = bus::Owner::follow(&conn, LOGIN).await?;
    sync(&conn).await;
    let mut streams = [sleep, lid, sessions];
    while let Some(msg) = bus::next_owned(&mut owner, &mut streams).await {
        if !login.heard(&msg) {
            continue;
        }
        if bus::owner_changed(&msg) {
            sync(&conn).await;
            continue;
        }
        let header = msg.header();
        let mine = header.path().is_some_and(|p| !session().is_empty() && p.as_str() == session());
        match header.member().map_or("", |m| m.as_str()) {
            "PrepareForSleep" => match msg.body().deserialize::<bool>() {
                Ok(true) => {
                    super::idle::about_to_sleep();
                    crate::lock::before_sleep(sleep_budget());
                }
                Ok(false) => {
                    crate::lock::resumed();
                    RESUME.with(|r| r.notify());
                    let inhibitor = inhibit(&conn).await;
                    STATE.with(|s| s.borrow_mut().inhibitor = inhibitor);
                }
                Err(_) => {}
            },
            "PropertiesChanged" => {
                if let Some((_, changed)) = bus::changed(&msg)
                    && let Some(closed) = bus::get::<bool>(&changed, "LidClosed")
                {
                    STATE.with(|s| s.borrow_mut().lid_closed = Some(closed));
                    super::lid::follow();
                }
            }
            "Lock" if mine => crate::lock::lock(),
            "Unlock" if mine => crate::lock::release_from_logind(),
            _ => {}
        }
    }
    Ok(())
}

async fn follow_resume() -> zbus::Result<()> {
    let conn = bus::system().await?;
    let sleep = bus::signals(&conn, |r| r.sender(LOGIN)?.path(LOGIN_PATH)?.interface(MANAGER)?.member("PrepareForSleep")).await?;
    let (mut login, mut owner) = bus::Owner::follow(&conn, LOGIN).await?;
    let mut streams = [sleep];
    while let Some(msg) = bus::next_owned(&mut owner, &mut streams).await {
        if login.heard(&msg) && matches!(msg.body().deserialize::<bool>(), Ok(false)) {
            RESUME.with(|r| r.notify());
        }
    }
    Ok(())
}

/// For the login: only `on_resume`, as there is no session to lock before sleep.
pub fn start_login() {
    if !bus::system_enabled() {
        return;
    }
    let _ = slint::spawn_local(async {
        if let Err(e) = follow_resume().await {
            eprintln!("speshell: logind: {e}");
        }
    });
}

pub fn start() {
    if !bus::system_enabled() {
        return;
    }
    let _ = slint::spawn_local(async {
        if let Err(e) = follow().await {
            eprintln!("speshell: logind: {e}");
        }
    });
}
