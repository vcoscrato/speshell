//! systemd-logind on the system bus: the moment before the system sleeps, which a delay
//! inhibitor holds back until the lock covers every output; `loginctl lock-session` and
//! `unlock-session`; the session's LockedHint; whether the system can hibernate; the lid; and
//! the system's power actions.

use std::cell::RefCell;

use futures_lite::StreamExt;
use zbus::{
    Connection,
    zvariant::{OwnedFd, OwnedObjectPath},
};

use crate::core::{bus, windows};

const LOGIN: &str = "org.freedesktop.login1";
const LOGIN_PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";

#[derive(Default)]
struct State {
    /// This session's object, "" until logind names it.
    session: String,
    can_hibernate: bool,
    /// None until read, and where logind knows no lid.
    lid_closed: Option<bool>,
    /// Held while awake: logind waits for it to go before the system sleeps.
    inhibitor: Option<OwnedFd>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn session() -> String {
    STATE.with(|s| s.borrow().session.clone())
}

/// Whether the lid is closed, as logind says; None until it has said.
pub fn lid_closed() -> Option<bool> {
    STATE.with(|s| s.borrow().lid_closed)
}

/// Lets the system go to sleep.
pub fn release_sleep() {
    STATE.with(|s| s.borrow_mut().inhibitor = None);
}

pub fn describe() -> String {
    STATE.with(|s| {
        let s = s.borrow();
        format!("session={:?}, can_hibernate={}, lid_closed={:?}, inhibitor={}", s.session, s.can_hibernate, s.lid_closed, s.inhibitor.is_some())
    })
}

/// Tells logind whether the session is locked.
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

/// Suspend, Hibernate, Reboot or PowerOff, asked of logind (polkit may ask the user).
/// The error is D-Bus's first line, or "" when it has none.
pub async fn manager(method: &str) -> Result<(), String> {
    let conn = bus::system().await.map_err(|_| String::new())?;
    bus::call::<()>(&conn, LOGIN, LOGIN_PATH, MANAGER, method, &(true,)).await.map_err(|e| message(&e))
}

/// Ends the session: logging out where Hyprland doesn't.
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

/// This session's object: XDG_SESSION_ID's, or, for a shell run as a user service (in no
/// session), the user's graphical session.
async fn session_path(conn: &Connection) -> zbus::Result<OwnedObjectPath> {
    let id = std::env::var("XDG_SESSION_ID").unwrap_or_default();
    if !id.is_empty() {
        return bus::call(conn, LOGIN, LOGIN_PATH, MANAGER, "GetSession", &(id.as_str(),)).await;
    }
    let user: OwnedObjectPath = bus::call(conn, LOGIN, LOGIN_PATH, MANAGER, "GetUser", &(unsafe { libc::getuid() },)).await?;
    let (_, display): (String, OwnedObjectPath) = bus::property(conn, LOGIN, &user, "org.freedesktop.login1.User", "Display").await?;
    Ok(display)
}

async fn inhibit(conn: &Connection) -> Option<OwnedFd> {
    let held = bus::call(conn, LOGIN, LOGIN_PATH, MANAGER, "Inhibit", &("sleep", "Speshell", "Locking the screen first", "delay")).await;
    held.map_err(|e| eprintln!("speshell: logind Inhibit: {e}")).ok()
}

/// Reads what logind knows, and takes the sleep inhibitor.
async fn sync(conn: &Connection) {
    let session = session_path(conn).await.map(|p| p.to_string()).unwrap_or_default();
    let can_hibernate = bus::call::<String>(conn, LOGIN, LOGIN_PATH, MANAGER, "CanHibernate", &()).await.is_ok_and(|s| s == "yes");
    let lid_closed = bus::property::<bool>(conn, LOGIN, LOGIN_PATH, MANAGER, "LidClosed").await.ok();
    let inhibitor = inhibit(conn).await;
    STATE.with(|s| *s.borrow_mut() = State { session, can_hibernate, lid_closed, inhibitor });
    windows::publish("power.hibernate", move |w| w.global::<crate::Power>().set_can_hibernate(can_hibernate));
    super::lid::follow();
}

async fn follow() -> zbus::Result<()> {
    let conn = bus::system().await?;
    let sleep = bus::signals(&conn, |r| r.sender(LOGIN)?.path(LOGIN_PATH)?.interface(MANAGER)?.member("PrepareForSleep")).await?;
    let lid = bus::signals(&conn, |r| bus::changes(r.sender(LOGIN)?.path(LOGIN_PATH)?)?.arg(0, MANAGER)).await?;
    let sessions = bus::signals(&conn, |r| r.sender(LOGIN)?.path_namespace("/org/freedesktop/login1/session")?.interface(SESSION)).await?;
    let (mut login, owner) = bus::Owner::follow(&conn, LOGIN).await?;
    sync(&conn).await;
    let mut signals = sleep.or(lid).or(sessions).or(owner);
    while let Some(msg) = signals.next().await {
        let Ok(msg) = msg else { continue };
        // A signal counts only from logind itself: a forged Unlock would open the lock screen.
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
                    // Sleep waits until the lock covers every output.
                    crate::lock::lock_before_sleep();
                }
                Ok(false) => {
                    crate::lock::resumed();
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
