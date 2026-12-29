//! The session lock (`ext-session-lock-v1`) on the gate, checked with PAM, and the polkit
//! agent. A lock is engaged once asked for and confirmed once the compositor says the session
//! is locked: other UI stays away from the first, while logind's LockedHint, `lock get` and
//! sleep only count the second.

mod pam;
mod polkit;

use std::{
    cell::RefCell,
    path::PathBuf,
    time::{Duration, Instant},
};

use slint::SharedString;

use crate::GatePhase;
use crate::core::{files, ipc, paths, windows};
use crate::gate::{self, Secret};
use crate::platform::{self, LockEvent};
use crate::power::session;

const SERVICE: &str = "login";

/// How long the lock waits for what the screens show, which it comes in over: about a frame, unless they are off.
const LOOK_WAIT: Duration = Duration::from_millis(100);

/// How long sleep the shell asks for waits for the compositor to confirm the lock.
const SLEEP_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Phase {
    #[default]
    Unlocked,
    /// Asked for, not yet confirmed.
    Locking,
    /// Confirmed and held.
    Locked,
    /// Refused or ended by the compositor; asked for again after a while.
    Lost,
    /// Unlocked by PAM or logind, fading out; `confirmed` while the compositor still holds it.
    Opening { confirmed: bool },
    /// Unlock asked of the compositor.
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
    /// Counts the locks asked for.
    turn: u64,
    message: String,
    message_is_error: bool,
    failures: i32,
    retries: u32,
    retry: slint::Timer,
    /// Until when logind holds sleep for the lock, on its delay inhibitor.
    sleep_until: Option<Instant>,
    sleep_timer: slint::Timer,
    /// Who waits for the compositor to confirm the lock, as sleep the shell asked for.
    waiters: Vec<async_channel::Sender<Result<(), String>>>,
    user: String,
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

/// What a command that would open something answers on a locked screen.
pub const REFUSAL: &str = "error: the session is locked";

/// Whether a lock is asked for or held: other UI, such as polkit's prompt, stays away.
pub fn engaged() -> bool {
    !matches!(phase(), Phase::Unlocked)
}

/// Whether the compositor confirmed the current lock and still holds it.
pub fn confirmed() -> bool {
    matches!(phase(), Phase::Locked | Phase::Opening { confirmed: true })
}

fn marker() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()).map(|_| paths::runtime_dir().join("speshell-locked"))
}

/// Notes in the runtime directory that a lock is wanted, so a shell restarted after a crash
/// asks for it again. It only asks: the compositor still has to confirm it.
fn write_marker(locked: bool) {
    let Some(path) = marker() else { return };
    if let Err(e) = files::write_atomic(&path, if locked { "locked\n" } else { "unlocked\n" }) {
        eprintln!("speshell: lock marker {}: {e}", path.display());
    }
}

fn marker_says_locked() -> bool {
    marker().and_then(|p| std::fs::read_to_string(p).ok()).is_some_and(|s| s.trim() != "unlocked")
}

/// Asks for the lock; nothing more when it is asked for or held already.
pub fn lock() {
    match phase() {
        Phase::Opening { confirmed } => {
            with(|s| (s.conversation, s.phase) = (None, if confirmed { Phase::Locked } else { Phase::Locking }));
            gate::stay();
            return publish();
        }
        Phase::Releasing => return begin(),
        Phase::Lost => {
            with(|s| s.retry.stop());
            return begin();
        }
        Phase::Unlocked => {}
        Phase::Locking | Phase::Locked => return,
    }
    if !platform::lock_supported() {
        return crate::notifications::notice("lock", "Could not lock the screen", "The compositor has no session lock.", true, false);
    }
    let turn = with(|s| {
        s.message.clear();
        (s.message_is_error, s.conversation, s.retries, s.phase) = (false, None, 0, Phase::Locking);
        s.turn += 1;
        s.turn
    });
    write_marker(true);
    gate::prepare();
    let _ = slint::spawn_local(async move {
        let before = platform::capture(LOOK_WAIT).await;
        // Unlocked meanwhile, there is nothing to lock.
        if with(|s| s.turn == turn && s.phase == Phase::Locking) {
            platform::lock_session();
            gate::show_over(before);
            publish();
        }
    });
}

fn begin() {
    set_phase(Phase::Locking);
    platform::lock_session();
    gate::show();
    publish();
}

/// Locks for sleep the shell asks for, and waits until the compositor confirms the lock. An
/// error says why the system should stay awake: no lock here, refused, unlocked first, or no
/// confirmation in time.
pub async fn locked_for_sleep() -> Result<(), String> {
    if !platform::lock_supported() {
        return Err("The compositor has no session lock, so the system stays awake.".into());
    }
    lock();
    if confirmed() {
        return Ok(());
    }
    let (tell, told) = async_channel::bounded(1);
    with(|s| s.waiters.push(tell));
    let confirmation = async { told.recv().await.unwrap_or_else(|_| Err("The lock went away, so the system stays awake.".into())) };
    let timeout = async {
        async_io::Timer::after(SLEEP_WAIT).await;
        Err("The screen did not lock in time, so the system stays awake.".to_string())
    };
    futures_lite::future::or(confirmation, timeout).await
}

fn settle(result: Result<(), &str>) {
    for waiter in with(|s| std::mem::take(&mut s.waiters)) {
        let _ = waiter.try_send(result.map_err(str::to_string));
    }
}

/// logind is about to sleep, held by the delay inhibitor for up to `budget`
/// (`PrepareForSleep(true)`). The hold goes once the lock is confirmed, or when the budget
/// runs out: it can't keep the system awake.
pub fn before_sleep(budget: Duration) {
    if !platform::lock_supported() || !session::holds_sleep() {
        lock();
        return session::release_sleep();
    }
    lock();
    if confirmed() {
        return session::release_sleep();
    }
    with(|s| {
        s.sleep_until = Some(Instant::now() + budget);
        s.sleep_timer.start(slint::TimerMode::SingleShot, budget, sleep_ran_out);
    });
    publish();
}

fn sleep_ran_out() {
    if with(|s| s.sleep_until.take()).is_some() {
        eprintln!("speshell: the session lock was not confirmed before sleep");
        crate::notifications::notice("lock", "Could not lock the screen", "The system went to sleep before the compositor locked the screen.", true, true);
        session::release_sleep();
    }
}

fn release_sleep_if_held() {
    if with(|s| {
        s.sleep_timer.stop();
        s.sleep_until.take()
    })
    .is_some()
    {
        eprintln!("speshell: sleep goes on");
        session::release_sleep();
    }
}

/// The system woke, or its sleep was cancelled (`PrepareForSleep(false)`). A lost lock is
/// asked for again at once.
pub fn resumed() {
    with(|s| {
        s.sleep_timer.stop();
        s.sleep_until = None;
    });
    if phase() == Phase::Lost {
        with(|s| s.retry.stop());
        begin();
    }
}

fn on_lock_event(event: &LockEvent) {
    match event {
        LockEvent::Locked => {
            match phase() {
                Phase::Locking => set_phase(Phase::Locked),
                Phase::Opening { confirmed: false } => set_phase(Phase::Opening { confirmed: true }),
                Phase::Locked | Phase::Opening { confirmed: true } => {}
                _ => return,
            }
            if with(|s| std::mem::take(&mut s.retries)) > 0 {
                crate::notifications::dismiss_notice("lock");
            }
            eprintln!("speshell: session locked");
            // Closed only now, unseen: sooner, they would be gone from the screen before the lock covers it.
            polkit::pause();
            crate::bar::panels::close();
            crate::launcher::close_unseen();
            crate::notes::close();
            session::set_locked_hint(true);
            settle(Ok(()));
            release_sleep_if_held();
            publish();
        }
        LockEvent::Finished { was_locked } => match phase() {
            Phase::Opening { .. } | Phase::Releasing => finish_unlock(),
            Phase::Locking | Phase::Locked => lost(*was_locked),
            _ => {}
        },
        LockEvent::Unlocked => match phase() {
            Phase::Releasing | Phase::Opening { .. } => finish_unlock(),
            Phase::Locking => gate::show(),
            _ => {}
        },
    }
}

fn lost(was_locked: bool) {
    let (retries, sleeping) = with(|s| {
        (s.phase, s.conversation) = (Phase::Lost, None);
        s.retries += 1;
        (s.retries, s.sleep_until.is_some())
    });
    if was_locked {
        session::set_locked_hint(false);
    }
    settle(Err(if was_locked {
        "The compositor ended the session lock, so the system stays awake."
    } else {
        "The compositor refused the session lock, so the system stays awake."
    }));
    gate::clear_drafts();
    // While logind waits to sleep, ask again within its delay; else back off, up to 16 s.
    let delay = if sleeping { Duration::from_millis(250) } else { Duration::from_secs(1u64 << retries.min(5).saturating_sub(1)) };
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
        // The check stays until the gate is gone, for the field to keep its look as it fades.
        s.message.clear();
        (s.message_is_error, s.phase) = (false, Phase::Opening { confirmed });
        s.retry.stop();
    });
    if !confirmed {
        settle(Err("The screen was unlocked before it locked, so the system stays awake."));
    }
    publish();
    gate::leave(|| {
        if matches!(phase(), Phase::Opening { .. }) {
            set_phase(Phase::Releasing);
            platform::unlock_session();
        }
    });
}

fn finish_unlock() {
    with(|s| {
        s.message.clear();
        (s.phase, s.conversation, s.message_is_error, s.retries) = (Phase::Unlocked, None, false, 0);
        s.retry.stop();
    });
    gate::release_all();
    write_marker(false);
    session::set_locked_hint(false);
    settle(Err("The screen was unlocked before it locked, so the system stays awake."));
    release_sleep_if_held();
    crate::notifications::dismiss_notice("lock");
    publish();
    eprintln!("speshell: session unlocked");
    crate::bar::panels::follow_workspace();
    polkit::resume();
}

/// logind's Unlock for this session, from its verified owner.
pub fn release_from_logind() {
    open();
}

/// Submits an answer. Empty Enter with no check under way starts one without a password, for
/// PAM modules such as `pam_fprintd` and `pam_u2f`.
fn submit(output: &str, text: SharedString) {
    let allowed = with(|s| {
        let busy = s.conversation.as_ref().is_some_and(|c| c.asking.is_none());
        !(text.is_empty() && s.conversation.is_some()) && !busy && matches!(s.phase, Phase::Locking | Phase::Locked)
    });
    if !allowed {
        return;
    }
    gate::clear_draft(output);
    let answer = (!text.is_empty()).then(|| Secret::new(&text));
    drop(text);
    with(|s| {
        s.message.clear();
        s.message_is_error = false;
        match &mut s.conversation {
            Some(c) => {
                c.asking = None;
                c.check.answer(answer.unwrap_or_else(|| Secret::new("")));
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

/// Escape on an empty field: drops the check under way, so its question goes unanswered and
/// whatever it says later is ignored. The session stays locked.
fn cancel() {
    if with(|s| s.conversation.take()).is_some() {
        with(|s| {
            s.message.clear();
            s.message_is_error = false;
        });
        publish();
    }
}

fn heard(serial: u64, event: pam::Event) {
    if !with(|s| matches!(s.phase, Phase::Locking | Phase::Locked | Phase::Lost) && s.conversation.as_ref().is_some_and(|c| c.serial == serial)) {
        return;
    }
    match event {
        pam::Event::Said { text, error } => with(|s| {
            gate::append_line(&mut s.message, &text);
            s.message_is_error |= error;
        }),
        pam::Event::Asks { prompt, visible } => {
            with(|s| {
                if let Some(c) = s.conversation.as_mut() {
                    c.asking = Some((gate::clean_prompt(&prompt), visible));
                }
            });
            gate::focus_prompt();
        }
        pam::Event::Done(pam::Outcome::Success) => return open(),
        pam::Event::Done(outcome) => {
            with(|s| {
                (s.conversation, s.failures, s.message_is_error) = (None, s.failures + 1, true);
                if s.message.is_empty() {
                    s.message = match outcome {
                        pam::Outcome::Failed => "Wrong password",
                        pam::Outcome::MaxTries => "Too many tries. Wait a moment.",
                        _ => "Could not check the password.",
                    }
                    .to_string();
                }
            });
            gate::clear_drafts();
            gate::focus_prompt();
        }
    }
    publish();
}

fn auth_phase(s: &State) -> GatePhase {
    match (&s.phase, &s.conversation) {
        (Phase::Opening { .. } | Phase::Releasing, Some(_)) => GatePhase::Unlocking,
        (_, Some(c)) if c.asking.is_some() => GatePhase::Prompt,
        (_, Some(_)) => GatePhase::Checking,
        _ => GatePhase::Idle,
    }
}

fn publish() {
    with(|s| {
        let (prompt, visible) = s.conversation.as_ref().and_then(|c| c.asking.clone()).unwrap_or_default();
        let phase = auth_phase(s);
        gate::set(|g| {
            g.phase = phase;
            g.prompt = prompt.into();
            g.prompt_visible = visible;
            g.message = s.message.as_str().into();
            g.message_is_error = s.message_is_error;
            g.failures = s.failures;
        });
    });
}

/// The lock's state for `lock status`, without what was typed or asked.
fn describe() -> String {
    with(|s| {
        let sleep = s
            .sleep_until
            .map_or_else(|| "none".to_string(), |until| format!("held, {:.1}s left", until.saturating_duration_since(Instant::now()).as_secs_f32()));
        format!(
            "phase={:?}, confirmed={}, supported={}, auth={:?}, failures={}, retries={}, sleep={sleep}, screens=[{}], polkit=({})",
            s.phase,
            matches!(s.phase, Phase::Locked | Phase::Opening { confirmed: true }),
            platform::lock_supported(),
            auth_phase(s),
            s.failures,
            s.retries,
            gate::describe(),
            polkit::describe(),
        )
    })
}

pub const COMMAND: ipc::Command = ipc::Command::new("lock", "[get | status]", |args| {
    Some(match args {
        "" if !platform::lock_supported() => "error: the compositor has no session lock".into(),
        "" => {
            lock();
            "ok".into()
        }
        "get" => if confirmed() { "locked" } else { "unlocked" }.into(),
        "status" => describe(),
        _ => return None,
    })
})
.public("")
.early();

pub fn start() {
    with(|s| s.user = pam::current_user());
    gate::start(gate::Role::Lock);
    windows::publish("lock.actions", |w| {
        if let windows::Win::Gate(w) = w {
            crate::slint_set!(slint::ComponentHandle::global::<crate::Gate>(w),
                on_submit => |o, t| submit(&o, t), on_cancel => cancel,
            );
        }
    });
    platform::on_lock(on_lock_event);
    publish();
    polkit::start();
    if marker_says_locked() {
        lock();
    }
}
