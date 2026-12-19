//! The session lock (`ext-session-lock-v1`) and polkit agent.

pub(crate) mod pam;
mod polkit;
pub(crate) mod screen;

use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

use slint::{ModelRc, SharedString, VecModel};

use crate::core::{files, ipc, paths, windows};
use crate::platform::{self, LockEvent};
use crate::power::session;

const SERVICE: &str = "login";

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Phase {
    #[default]
    Unlocked,
    Locking,
    Locked,
    Lost,
    Opening {
        confirmed: bool,
    },
    Releasing,
}

struct Conversation {
    serial: u64,
    check: pam::Check,
    asking: Option<(String, bool)>,
}

#[derive(Default)]
struct State {
    phase: Phase,
    conversation: Option<Conversation>,
    serial: u64,
    message: String,
    message_is_error: bool,
    failures: i32,
    sleep_held: bool,
    retries: u32,
    retry: slint::Timer,
    open: slint::Timer,
    minute: slint::Timer,
    user: String,
    full_name: String,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}
fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn phase() -> Phase {
    with(|s| s.phase)
}

fn set_phase(phase: Phase) {
    with(|s| s.phase = phase);
}

pub fn locked() -> bool {
    !matches!(phase(), Phase::Unlocked)
}

fn marker() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()).map(|_| paths::runtime_dir().join("speshell-locked"))
}

fn write_marker(locked: bool) {
    let Some(path) = marker() else { return };
    if let Err(e) = files::write_atomic(&path, if locked { "locked\n" } else { "unlocked\n" }) {
        eprintln!("speshell: lock marker {}: {e}", path.display());
    }
}

fn marker_says_locked() -> bool {
    marker().and_then(|p| std::fs::read_to_string(p).ok()).is_some_and(|s| s.trim() != "unlocked")
}

pub fn lock() {
    match phase() {
        Phase::Opening { confirmed } => {
            with(|s| {
                s.open.stop();
                s.phase = if confirmed { Phase::Locked } else { Phase::Locking };
            });
            return publish();
        }
        Phase::Releasing => return begin(),
        Phase::Lost => {
            with(|s| s.retry.stop());
            return begin();
        }
        Phase::Unlocked => {}
        _ => return,
    }
    if !platform::lock_supported() {
        return crate::notifications::notice("lock", "Could not lock the screen", "The compositor has no session lock.", true, false);
    }
    crate::bar::panels::close();
    crate::launcher::close();
    crate::notes::close();
    polkit::pause();
    with(|s| {
        s.message.clear();
        (s.message_is_error, s.conversation, s.retries) = (false, None, 0);
    });
    write_marker(true);
    tick();
    begin();
}

fn begin() {
    set_phase(Phase::Locking);
    platform::lock_session();
    screen::show();
    publish();
}

pub fn lock_before_sleep() {
    lock();
    match phase() {
        Phase::Locking | Phase::Releasing => with(|s| s.sleep_held = true),
        _ => session::release_sleep(),
    }
}

pub fn resumed() {
    with(|s| s.sleep_held = false);
    if locked() {
        tick();
    }
}

fn release_sleep_if_held() {
    if with(|s| std::mem::take(&mut s.sleep_held)) {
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
            if with(|s| std::mem::take(&mut s.retries)) > 0 {
                crate::notifications::dismiss_notice("lock");
            }
            eprintln!("speshell: session locked");
            session::set_locked_hint(true);
            release_sleep_if_held();
        }
        LockEvent::Finished { was_locked } => match phase() {
            Phase::Opening { .. } | Phase::Releasing => finish_unlock(),
            Phase::Locking | Phase::Locked => lost(*was_locked),
            _ => {}
        },
        LockEvent::OutputAdded(_) => {}
        LockEvent::OutputRemoved(name) => screen::output_removed(name),
        LockEvent::Unlocked => match phase() {
            Phase::Releasing | Phase::Opening { .. } => finish_unlock(),
            Phase::Locking => screen::show(),
            _ => {}
        },
    }
}

fn lost(was_locked: bool) {
    let retries = with(|s| {
        (s.phase, s.conversation) = (Phase::Lost, None);
        s.retries += 1;
        s.retries
    });
    release_sleep_if_held();
    let delay = Duration::from_secs((1u64 << retries.min(5).saturating_sub(1)).min(30));
    eprintln!("speshell: the compositor {} the session lock; asking again in {delay:?}", if was_locked { "ended" } else { "refused" });
    if retries == 1 {
        let body = if was_locked { "The compositor ended the session lock. Trying again." } else { "The compositor refused the session lock. Trying again." };
        crate::notifications::notice("lock", "Could not lock the screen", body, true, true);
    }
    with(|s| {
        s.retry.start(slint::TimerMode::SingleShot, delay, || {
            if phase() == Phase::Lost {
                begin();
            }
        })
    });
    publish();
}

fn open() {
    let confirmed = match phase() {
        Phase::Locking => false,
        Phase::Locked => true,
        Phase::Lost => return finish_unlock(),
        _ => return,
    };
    with(|s| {
        s.message.clear();
        (s.conversation, s.message_is_error, s.phase) = (None, false, Phase::Opening { confirmed });
        s.retry.stop();
    });
    publish();
    let fade = if crate::themes::fx::host::frame_rate().is_some() { Duration::from_millis(320) } else { Duration::ZERO };
    with(|s| {
        s.open.start(slint::TimerMode::SingleShot, fade, || {
            if matches!(phase(), Phase::Opening { .. }) {
                set_phase(Phase::Releasing);
                platform::unlock_session();
            }
        })
    });
}

fn finish_unlock() {
    with(|s| {
        s.message.clear();
        (s.phase, s.conversation, s.message_is_error) = (Phase::Unlocked, None, false);
        [&s.retry, &s.open, &s.minute].into_iter().for_each(slint::Timer::stop);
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

pub fn release_from_logind() {
    open();
}

/// Submits a password/answer, allowing empty Enter on idle to trigger PAM modules like `pam_fprintd`/`pam_u2f`.
fn submit(output: &str, text: SharedString) {
    let allowed = with(|s| {
        let busy = s.conversation.as_ref().is_some_and(|c| c.asking.is_none());
        !(text.is_empty() && s.conversation.is_some()) && !busy && matches!(s.phase, Phase::Locking | Phase::Locked)
    });
    if !allowed {
        return;
    }
    screen::clear_draft(output);
    let answer = (!text.is_empty()).then(|| pam::Secret::new(&text));
    drop(text);
    with(|s| {
        s.message.clear();
        s.message_is_error = false;
        match &mut s.conversation {
            Some(c) => {
                c.asking = None;
                c.check.answer(answer.unwrap_or_else(|| pam::Secret::new("")));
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

fn heard(serial: u64, event: pam::Event) {
    if !with(|s| s.conversation.as_ref().is_some_and(|c| c.serial == serial)) {
        return;
    }
    match event {
        pam::Event::Said { text, error } => with(|s| {
            pam::append_line(&mut s.message, &text);
            s.message_is_error |= error;
        }),
        pam::Event::Asks { prompt, visible } => with(|s| {
            if let Some(c) = s.conversation.as_mut() {
                c.asking = Some((pam::clean_prompt(&prompt), visible));
            }
        }),
        pam::Event::Done(pam::Outcome::Success) => return open(),
        pam::Event::Done(outcome) => with(|s| {
            (s.conversation, s.failures, s.message_is_error) = (None, s.failures + 1, true);
            if s.message.is_empty() {
                s.message = match outcome {
                    pam::Outcome::Failed => "Wrong password",
                    pam::Outcome::MaxTries => "Too many tries. Wait a moment.",
                    _ => "Could not check the password.",
                }
                .to_string();
            }
        }),
    }
    publish();
}

fn auth_phase(s: &State) -> &'static str {
    match (&s.phase, &s.conversation) {
        (Phase::Opening { .. } | Phase::Releasing, _) => "unlocking",
        (_, Some(c)) if c.asking.is_some() => "prompt",
        (_, Some(_)) => "checking",
        _ => "idle",
    }
}

fn publish() {
    let (phase, prompt, visible, message, error, failures, leaving) = with(|s| {
        let (prompt, visible) = s.conversation.as_ref().and_then(|c| c.asking.clone()).unwrap_or_default();
        (
            SharedString::from(auth_phase(s)),
            SharedString::from(prompt),
            visible,
            SharedString::from(s.message.as_str()),
            s.message_is_error,
            s.failures,
            matches!(s.phase, Phase::Opening { .. } | Phase::Releasing),
        )
    });
    windows::publish("lock", move |w| {
        if let windows::Win::Gate(w) = w {
            crate::slint_set!(slint::ComponentHandle::global::<crate::GateState>(w),
                set_phase => phase.clone(), set_prompt => prompt.clone(), set_prompt_visible => visible,
                set_message => message.clone(), set_message_is_error => error, set_failures => failures, set_leaving => leaving,
            );
        }
    });
}

fn tick() {
    let (hour_turn, minute_turn, date, next) = screen::clock();
    windows::publish("lock.time", move |w| {
        if let windows::Win::Gate(w) = w {
            crate::slint_set!(slint::ComponentHandle::global::<crate::GateState>(w),
                set_hour_turn => hour_turn, set_minute_turn => minute_turn, set_date => date.clone(),
            );
        }
    });
    with(|s| {
        s.minute.start(slint::TimerMode::SingleShot, next, || {
            if locked() {
                tick();
            }
        })
    });
}

fn describe() -> String {
    with(|s| {
        format!(
            "phase={:?}, auth={}, failures={}, sleep_held={}, supported={}, screens=[{}], message={:?}, polkit=({})",
            s.phase,
            auth_phase(s),
            s.failures,
            s.sleep_held,
            platform::lock_supported(),
            screen::describe(),
            s.message,
            polkit::describe(),
        )
    })
}

pub fn start() {
    let (user, full_name) = pam::current_user();
    let users = Rc::new(VecModel::from(vec![SharedString::from(full_name.as_str())]));
    with(|s| (s.user, s.full_name) = (user, full_name));
    windows::publish("lock.actions", move |w| {
        if let windows::Win::Gate(w) = w {
            crate::slint_set!(slint::ComponentHandle::global::<crate::GateState>(w),
                set_login => false, set_users => ModelRc::from(users.clone()), set_user => 0,
                on_submit => |o, t| submit(&o, t), on_cancel => |o| screen::clear_draft(&o),
                on_claim => |o, t| { let _ = slint::invoke_from_event_loop(move || screen::claim(&o, &t)); },
            );
        }
    });
    let caps = |on: bool| {
        windows::publish("lock.caps", move |w| match w {
            windows::Win::Gate(w) => slint::ComponentHandle::global::<crate::GateState>(w).set_caps_lock(on),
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
    if marker_says_locked() {
        lock();
    }
}
