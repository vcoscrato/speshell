//! The session lock, and the polkit agent that asks for a password the same way.
//!
//! Locking covers every output with a lock surface (`ext-session-lock-v1`): the gate with
//! the password card on the screen with the keyboard, the wallpaper on the others. PAM checks
//! the password as a login would, off the UI thread; only a password it accepts, or logind's
//! own unlock (`loginctl unlock-session`, which polkit authorises), opens the session. An
//! error, a crash, or the compositor ending the lock never does: the compositor keeps the
//! session locked if the shell dies, and a lock the compositor ends is asked for again.
//!
//! Whatever puts the system to sleep locks first: logind's sleep is held until the lock
//! covers every output. A marker in the runtime directory outlives a crash or a restart, so
//! a shell started again locks before anything else shows.

pub(crate) mod pam;
mod polkit;
pub(crate) mod screen;

use std::{cell::RefCell, path::PathBuf, time::Duration};

use slint::SharedString;

use crate::core::{files, ipc, paths, windows};
use crate::platform::{self, LockEvent};
use crate::power::session;

/// The PAM service the password is checked by, as Speshell's lock screen uses.
const SERVICE: &str = "login";

/// Where the lock is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Unlocked,
    /// Asked of the compositor; the windows show, waiting for every output to be covered.
    Locking,
    /// Every output is covered.
    Locked,
    /// The compositor refused or ended the lock: nothing covers the outputs, and the lock is
    /// asked for again until a password opens the session.
    Lost,
    /// The way is open: the gate fades, then the lock is released. `confirmed` says whether
    /// the compositor had confirmed the lock.
    Opening {
        confirmed: bool,
    },
    /// Released: waiting for the compositor to drop the lock surfaces.
    Releasing,
}

/// A password check under way: its serial, and the question PAM asks while it waits.
struct Conversation {
    serial: u64,
    check: pam::Check,
    asking: Option<(String, bool)>,
}

struct State {
    phase: Phase,
    conversation: Option<Conversation>,
    serial: u64,
    message: String,
    message_is_error: bool,
    failures: i32,
    /// logind waits on the lock to sleep.
    sleep_held: bool,
    /// Tries of the lock since the compositor last refused or ended it.
    retries: u32,
    retry: slint::Timer,
    open: slint::Timer,
    minute: slint::Timer,
    user: String,
    full_name: String,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        phase: Phase::Unlocked,
        conversation: None,
        serial: 0,
        message: String::new(),
        message_is_error: false,
        failures: 0,
        sleep_held: false,
        retries: 0,
        retry: slint::Timer::default(),
        open: slint::Timer::default(),
        minute: slint::Timer::default(),
        user: String::new(),
        full_name: String::new(),
    });
}

fn phase() -> Phase {
    STATE.with(|s| s.borrow().phase)
}

fn set_phase(phase: Phase) {
    STATE.with(|s| s.borrow_mut().phase = phase);
}

/// Whether the session is locked, or locking, as `speshell lock get` tells.
pub fn locked() -> bool {
    !matches!(phase(), Phase::Unlocked)
}

// ── The marker ──

/// `$XDG_RUNTIME_DIR/speshell-locked`; none without a runtime directory, never in a shared
/// folder.
fn marker() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()).map(|_| paths::runtime_dir().join("speshell-locked"))
}

/// Writes the marker atomically, so a crash never leaves it half written.
fn write_marker(locked: bool) {
    let Some(path) = marker() else { return };
    if let Err(e) = files::write_atomic(&path, if locked { "locked\n" } else { "unlocked\n" }) {
        eprintln!("speshell: lock marker {}: {e}", path.display());
    }
}

/// Whether a shell that stopped locked left the marker: anything but "unlocked" counts.
fn marker_says_locked() -> bool {
    marker().and_then(|p| std::fs::read_to_string(p).ok()).is_some_and(|s| s.trim() != "unlocked")
}

// ── Locking ──

/// Locks the session. Locking again while the gate fades keeps the lock.
pub fn lock() {
    match phase() {
        Phase::Opening { confirmed } => {
            STATE.with(|s| s.borrow().open.stop());
            set_phase(if confirmed { Phase::Locked } else { Phase::Locking });
            publish();
            return;
        }
        Phase::Releasing => {
            // The release is on its way: the lock comes back right after it.
            begin();
            return;
        }
        Phase::Unlocked => {}
        _ => return,
    }
    if !platform::lock_supported() {
        crate::notifications::notice("lock", "Could not lock the screen", "The compositor has no session lock.", true, false);
        return;
    }
    crate::bar::panels::close();
    crate::launcher::close();
    polkit::pause();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.message.clear();
        s.message_is_error = false;
        s.conversation = None;
        s.retries = 0;
    });
    write_marker(true);
    tick();
    begin();
}

/// Asks the compositor for the lock and shows the windows.
fn begin() {
    set_phase(Phase::Locking);
    platform::lock_session();
    screen::show();
    publish();
}

/// Locks, and lets the system sleep once the lock covers every output.
pub fn lock_before_sleep() {
    lock();
    match phase() {
        Phase::Locking | Phase::Releasing => STATE.with(|s| s.borrow_mut().sleep_held = true),
        // Covered already, or nothing can cover the outputs: sleep goes ahead.
        _ => session::release_sleep(),
    }
}

/// The system woke.
pub fn resumed() {
    STATE.with(|s| s.borrow_mut().sleep_held = false);
}

fn release_sleep_if_held() {
    if STATE.with(|s| std::mem::take(&mut s.borrow_mut().sleep_held)) {
        eprintln!("speshell: sleep goes on");
        session::release_sleep();
    }
}

fn on_lock_event(event: &LockEvent) {
    match event {
        LockEvent::Locked => {
            match phase() {
                Phase::Locking => set_phase(Phase::Locked),
                Phase::Opening { confirmed: false } => set_phase(Phase::Opening { confirmed: true }),
                _ => {}
            }
            if STATE.with(|s| std::mem::take(&mut s.borrow_mut().retries)) > 0 {
                crate::notifications::dismiss_notice("lock");
            }
            eprintln!("speshell: session locked");
            session::set_locked_hint(true);
            release_sleep_if_held();
        }
        LockEvent::Finished { was_locked } => match phase() {
            // The password was right already: nothing left to release.
            Phase::Opening { .. } | Phase::Releasing => finish_unlock(),
            Phase::Locking | Phase::Locked => lost(*was_locked),
            _ => {}
        },
        LockEvent::OutputAdded(_) => {
            if matches!(phase(), Phase::Locking | Phase::Locked | Phase::Opening { .. }) {
                screen::show();
            }
        }
        LockEvent::OutputRemoved(name) => screen::output_removed(name),
        LockEvent::Unlocked => match phase() {
            Phase::Releasing | Phase::Opening { .. } => finish_unlock(),
            // Locked again while the release was on its way: the windows come back.
            Phase::Locking => screen::show(),
            _ => {}
        },
    }
}

/// The compositor refused or ended the lock: the session stays locked as far as the shell
/// goes, and the lock is asked for again, less often each time.
fn lost(was_locked: bool) {
    set_phase(Phase::Lost);
    STATE.with(|s| s.borrow_mut().conversation = None);
    release_sleep_if_held();
    let retries = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.retries += 1;
        s.retries
    });
    let delay = Duration::from_secs((1u64 << retries.min(5).saturating_sub(1)).min(30));
    eprintln!("speshell: the compositor {} the session lock; asking again in {delay:?}", if was_locked { "ended" } else { "refused" });
    if retries == 1 {
        let body = if was_locked { "The compositor ended the session lock. Trying again." } else { "The compositor refused the session lock. Trying again." };
        crate::notifications::notice("lock", "Could not lock the screen", body, true, true);
    }
    STATE.with(|s| {
        s.borrow().retry.start(slint::TimerMode::SingleShot, delay, || {
            if phase() == Phase::Lost {
                begin();
            }
        })
    });
    publish();
}

/// The way is open: the gate fades, then the lock is released.
fn open() {
    let confirmed = match phase() {
        Phase::Locking => false,
        Phase::Locked => true,
        // Nothing covers the outputs: nothing to fade.
        Phase::Lost => return finish_unlock(),
        _ => return,
    };
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.conversation = None;
        s.message.clear();
        s.message_is_error = false;
        s.retry.stop();
    });
    set_phase(Phase::Opening { confirmed });
    publish();
    // The gate's fade (Theme.anim × 1.5) and a frame; none without motion, as in power saver.
    let fade = if crate::themes::fx::host::frame_rate().is_some() { Duration::from_millis(320) } else { Duration::ZERO };
    STATE.with(|s| {
        s.borrow().open.start(slint::TimerMode::SingleShot, fade, || {
            if matches!(phase(), Phase::Opening { .. }) {
                set_phase(Phase::Releasing);
                platform::unlock_session();
            }
        })
    });
}

/// The lock is released: the windows go, and the session reads unlocked.
fn finish_unlock() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.phase = Phase::Unlocked;
        s.conversation = None;
        s.message.clear();
        s.message_is_error = false;
        s.retry.stop();
        s.open.stop();
        s.minute.stop();
    });
    screen::release_all();
    write_marker(false);
    session::set_locked_hint(false);
    release_sleep_if_held();
    crate::notifications::dismiss_notice("lock");
    publish();
    eprintln!("speshell: session unlocked");
    polkit::resume();
}

/// logind asked to unlock (`loginctl unlock-session`), having checked who asked.
pub fn release_from_logind() {
    open();
}

// ── The password ──

fn submit(output: &str, text: SharedString) {
    // While PAM is at work, what was typed waits in the field.
    let busy = STATE.with(|s| s.borrow().conversation.as_ref().is_some_and(|c| c.asking.is_none()));
    if text.is_empty() || busy || !matches!(phase(), Phase::Locking | Phase::Locked) {
        return;
    }
    screen::clear_draft(output);
    let answer = pam::Secret::new(&text);
    drop(text);
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.message.clear();
        s.message_is_error = false;
        match &mut s.conversation {
            Some(c) => {
                c.asking = None;
                c.check.answer(answer);
            }
            None => {
                s.serial += 1;
                let serial = s.serial;
                let check = pam::check(SERVICE, &s.user, answer, move |event| {
                    let _ = slint::invoke_from_event_loop(move || heard(serial, event));
                });
                s.conversation = Some(Conversation { serial, check, asking: None });
            }
        }
    });
    publish();
}

/// What PAM said, asked, or how its check ended.
fn heard(serial: u64, event: pam::Event) {
    let current = STATE.with(|s| s.borrow().conversation.as_ref().is_some_and(|c| c.serial == serial));
    if !current {
        return;
    }
    match event {
        pam::Event::Said { text, error } => STATE.with(|s| {
            let mut s = s.borrow_mut();
            // Each line PAM says this time stays, as faillock's lockout and its wait.
            if !s.message.is_empty() {
                s.message.push('\n');
            }
            s.message.push_str(text.trim());
            s.message_is_error |= error;
        }),
        pam::Event::Asks { prompt, visible } => STATE.with(|s| {
            if let Some(c) = s.borrow_mut().conversation.as_mut() {
                c.asking = Some((prompt.trim().trim_end_matches(':').trim().to_string(), visible));
            }
        }),
        pam::Event::Done(pam::Outcome::Success) => return open(),
        pam::Event::Done(outcome) => STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.conversation = None;
            s.failures += 1;
            // What PAM said, as faillock's lockout, outranks a plain "wrong password".
            if s.message.is_empty() {
                s.message = match outcome {
                    pam::Outcome::Failed => "Wrong password",
                    pam::Outcome::MaxTries => "Too many tries. Wait a moment.",
                    _ => "Could not check the password.",
                }
                .to_string();
            }
            s.message_is_error = true;
        }),
    }
    publish();
}

// ── What the screens show ──

/// Where the check is, as the gate shows it.
fn auth_phase(s: &State) -> &'static str {
    match (&s.phase, &s.conversation) {
        (Phase::Opening { .. } | Phase::Releasing, _) => "unlocking",
        (_, Some(c)) if c.asking.is_some() => "prompt",
        (_, Some(_)) => "checking",
        _ => "idle",
    }
}

fn publish() {
    let (phase, prompt, visible, message, error, failures, leaving, user) = STATE.with(|s| {
        let s = s.borrow();
        let (prompt, visible) = s.conversation.as_ref().and_then(|c| c.asking.clone()).unwrap_or_default();
        (
            SharedString::from(auth_phase(&s)),
            SharedString::from(prompt),
            visible,
            SharedString::from(s.message.as_str()),
            s.message_is_error,
            s.failures,
            matches!(s.phase, Phase::Opening { .. } | Phase::Releasing),
            SharedString::from(s.full_name.as_str()),
        )
    });
    windows::publish("lock", move |w| {
        if let windows::Win::Lock(w) = w {
            let g = slint::ComponentHandle::global::<crate::Lock>(w);
            g.set_user(user.clone());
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

/// The time and date the gate shows, set now and at each minute's turn while locked.
fn tick() {
    let (hour_turn, minute_turn, date, next) = screen::clock();
    windows::publish("lock.time", move |w| {
        if let windows::Win::Lock(w) = w {
            let g = slint::ComponentHandle::global::<crate::Lock>(w);
            g.set_hour_turn(hour_turn);
            g.set_minute_turn(minute_turn);
            g.set_date(date.clone());
        }
    });
    STATE.with(|s| {
        s.borrow().minute.start(slint::TimerMode::SingleShot, next, || {
            if locked() {
                tick();
            }
        })
    });
}

fn describe() -> String {
    STATE.with(|s| {
        let s = s.borrow();
        format!(
            "phase={:?}, auth={}, failures={}, sleep_held={}, supported={}, screens=[{}], message={:?}, polkit=({})",
            s.phase,
            auth_phase(&s),
            s.failures,
            s.sleep_held,
            platform::lock_supported(),
            screen::describe(),
            s.message,
            polkit::describe(),
        )
    })
}

/// Starts the lock and the polkit agent. Runs while config.ini is invalid too.
pub fn start() {
    let (user, full_name) = pam::current_user();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.user = user;
        s.full_name = full_name;
    });
    windows::publish("lock.actions", |w| {
        if let windows::Win::Lock(w) = w {
            let g = slint::ComponentHandle::global::<crate::Lock>(w);
            g.on_submit(|output, text| submit(&output, text));
            // After the key or the focus change that claims: Slint can't move the focus
            // while it hands the window's focus out.
            g.on_claim(|output, typed| {
                let _ = slint::invoke_from_event_loop(move || screen::claim(&output, &typed));
            });
        }
    });
    let caps = |on: bool| {
        windows::publish("lock.caps", move |w| match w {
            windows::Win::Lock(w) => slint::ComponentHandle::global::<crate::Lock>(w).set_caps_lock(on),
            windows::Win::Polkit(w) => slint::ComponentHandle::global::<crate::Polkit>(w).set_caps_lock(on),
            _ => {}
        })
    };
    caps(platform::caps_lock());
    platform::on_caps_lock(caps);
    platform::on_lock(on_lock_event);
    platform::on_outputs_changed(|| {
        let shown = matches!(phase(), Phase::Locking | Phase::Locked | Phase::Opening { .. });
        if shown || screen::any() {
            screen::follow_outputs(shown);
        }
    });
    crate::themes::on_change(screen::retheme);
    crate::themes::on_worn(screen::follow_wallpaper);
    publish();
    ipc::register("lock", "[get|status]", |args| match args {
        "" => {
            lock();
            "ok".to_string()
        }
        "get" => if locked() { "locked" } else { "unlocked" }.to_string(),
        "status" => describe(),
        other => format!("error: unknown lock command: {other}"),
    });
    polkit::start();
    // A shell that stopped locked comes back locked, before anything else shows.
    if marker_says_locked() {
        lock();
    }
}
