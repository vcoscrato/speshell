//! systemd-logind on the system bus: the sleep delay inhibitor, lock/unlock signals,
//! LockedHint, hibernate capability, lid state, resume notifications, and session actions.

use std::{cell::RefCell, time::Duration};

use futures_lite::future::zip;
use zbus::{
    Connection, Message,
    zvariant::{OwnedFd, OwnedObjectPath},
};

use crate::core::{
    Listeners,
    bus::{self, Follow, Mirror, News, Part},
};

const LOGIN: &str = "org.freedesktop.login1";
const LOGIN_PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";

#[derive(Default)]
struct State {
    follow: Option<Follow>,
    session: Option<String>,
    can_hibernate: bool,
    /// As last heard, to tell a change of the lid from others.
    lid_closed: Option<bool>,
    inhibitor: Option<OwnedFd>,
}

thread_local! {
    static MIRROR: Mirror = Mirror::new(LOGIN, "");
    static STATE: RefCell<State> = RefCell::default();
    static RESUME: Listeners = Listeners::new();
}

fn logind() -> Mirror {
    MIRROR.with(Clone::clone)
}

/// This session's object at logind.
fn session() -> Option<String> {
    STATE.with_borrow(|s| s.session.clone())
}

pub fn can_hibernate() -> bool {
    STATE.with_borrow(|s| s.can_hibernate)
}

pub fn lid_closed() -> Option<bool> {
    logind().get(LOGIN_PATH, MANAGER, "LidClosed")
}

/// Lets logind go on to sleep, closing the delay inhibitor.
pub fn release_sleep() {
    STATE.with_borrow_mut(|s| s.inhibitor = None);
}

/// Whether sleep waits on the delay inhibitor.
pub fn holds_sleep() -> bool {
    STATE.with_borrow(|s| s.inhibitor.is_some())
}

/// How long logind waits on a delay inhibitor.
fn sleep_delay() -> Option<Duration> {
    logind().get(LOGIN_PATH, MANAGER, "InhibitDelayMaxUSec").map(Duration::from_micros)
}

/// How long the lock may hold sleep: logind's delay, less a margin to report failure in.
fn sleep_budget() -> Duration {
    let delay = sleep_delay().unwrap_or(Duration::from_secs(5));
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
            s.session.as_deref().unwrap_or_default(),
            s.can_hibernate,
            lid_closed(),
            s.inhibitor.is_some(),
            sleep_delay()
        )
    })
}

pub fn set_locked_hint(locked: bool) {
    let Some(path) = session() else { return };
    let _ = slint::spawn_local(async move {
        if let Err(e) = logind().call::<()>(&path, SESSION, "SetLockedHint", &(locked,)).await {
            eprintln!("speshell: logind SetLockedHint: {e}");
        }
    });
}

pub async fn manager(method: &str) -> Result<(), String> {
    logind().call(LOGIN_PATH, MANAGER, method, &(true,)).await.map_err(|e| message(&e))
}

pub async fn terminate() -> Result<(), String> {
    let path = session().ok_or("No logind session.")?;
    logind().call(&path, SESSION, "Terminate", &()).await.map_err(|e| message(&e))
}

/// Sets the level of a light in sysfs, which only logind may on the user's behalf.
pub async fn set_brightness(subsystem: &str, name: &str, raw: u32) -> zbus::Result<()> {
    let path = session().ok_or_else(|| zbus::Error::Failure("no logind session".into()))?;
    logind().call(&path, SESSION, "SetBrightness", &(subsystem, name, raw)).await
}

fn message(e: &zbus::Error) -> String {
    bus::reason(e).and_then(|text| text.lines().next()).unwrap_or("").trim().to_string()
}

/// Resolves this user's graphical logind session ID from the same lookup as `session_path`.
pub async fn session_id() -> Option<String> {
    let conn = bus::system().await.ok()?;
    let path = session_path(&conn).await?;
    bus::property::<String>(&conn, LOGIN, &path, SESSION, "Id").await.ok().filter(|id| !id.is_empty())
}

/// This user's graphical logind session object: `XDG_SESSION_ID`, then `GetSessionByPID`, then `User.Display`.
async fn session_path(conn: &Connection) -> Option<String> {
    let real = |path: OwnedObjectPath| Some(path.to_string()).filter(|p| !p.is_empty() && p != "/");
    let id = std::env::var("XDG_SESSION_ID").unwrap_or_default();
    if !id.is_empty()
        && let Some(path) = bus::call(conn, LOGIN, LOGIN_PATH, MANAGER, "GetSession", &(id.as_str(),)).await.ok().and_then(real)
    {
        return Some(path);
    }
    if let Some(path) = bus::call(conn, LOGIN, LOGIN_PATH, MANAGER, "GetSessionByPID", &(std::process::id(),)).await.ok().and_then(real) {
        return Some(path);
    }
    let user: OwnedObjectPath = bus::call(conn, LOGIN, LOGIN_PATH, MANAGER, "GetUser", &(unsafe { libc::getuid() },)).await.ok()?;
    let (_, display): (String, OwnedObjectPath) = bus::property(conn, LOGIN, &user, "org.freedesktop.login1.User", "Display").await.ok()?;
    real(display)
}

async fn inhibit() {
    let held = logind().call(LOGIN_PATH, MANAGER, "Inhibit", &("sleep", "Speshell", "Locking the screen first", "delay")).await;
    let inhibitor = held.map_err(|e| eprintln!("speshell: logind Inhibit: {e}")).ok();
    STATE.with_borrow_mut(|s| s.inhibitor = inhibitor);
}

/// Asks logind for what its properties don't tell, and has sleep wait for the lock.
async fn sync() {
    let Ok(conn) = bus::system().await else { return };
    let mirror = logind();
    let asked = zip(session_path(&conn), mirror.call::<String>(LOGIN_PATH, MANAGER, "CanHibernate", &()));
    let ((session, hibernate), ()) = zip(asked, inhibit()).await;
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.session = session;
        s.can_hibernate = hibernate.is_ok_and(|answer| answer == "yes");
    });
    super::publish();
    // logind may have restarted without the hint.
    set_locked_hint(crate::lock::confirmed());
}

fn heard(news: News) {
    match news {
        News::Signal(msg) => return signal(msg),
        News::Loaded => drop(slint::spawn_local(sync())),
        News::Changed => {}
    }
    let lid = lid_closed();
    if STATE.with(|s| std::mem::replace(&mut s.borrow_mut().lid_closed, lid)) != lid {
        super::lid::follow();
    }
}

fn signal(msg: &Message) {
    let header = msg.header();
    let mine = session().is_some_and(|own| header.path().is_some_and(|p| p.as_str() == own));
    match header.member().map_or("", |m| m.as_str()) {
        "Lock" if mine => crate::lock::lock(),
        "Unlock" if mine => crate::lock::open(),
        "PrepareForSleep" => match msg.body().deserialize() {
            Ok(true) => {
                super::idle::about_to_sleep();
                crate::lock::before_sleep(sleep_budget());
            }
            Ok(false) => {
                crate::lock::resumed();
                RESUME.with(|r| r.notify());
                let _ = slint::spawn_local(inhibit());
            }
            Err(_) => {}
        },
        _ => {}
    }
}

fn follow(parts: Vec<Part>, heard: fn(News)) {
    let follow = logind().follow(parts, heard);
    STATE.with_borrow_mut(|s| s.follow = Some(follow));
}

const SLEEP: Part = Part::Signal(LOGIN_PATH, MANAGER, "PrepareForSleep");

/// For the login: only `on_resume`, as there is no session to lock before sleep.
pub fn start_login() {
    follow(vec![SLEEP], |news| {
        if let News::Signal(msg) = news
            && matches!(msg.body().deserialize(), Ok(false))
        {
            RESUME.with(|r| r.notify());
        }
    });
}

pub fn start() {
    let session = |signal| Part::Signal("/org/freedesktop/login1/session", SESSION, signal);
    follow(vec![Part::Object(LOGIN_PATH.into(), MANAGER), SLEEP, session("Lock"), session("Unlock")], heard);
}
