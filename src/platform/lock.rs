//! Session locking over `ext-session-lock-v1`: acquiring and releasing a session lock,
//! creating one lock surface per output, and delivering lock lifecycle events.

use smithay_client_toolkit::dispatch2::Dispatch2;
use wayland_client::{
    Connection, QueueHandle,
    globals::GlobalList,
    protocol::{wl_output, wl_surface::WlSurface},
};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
    ext_session_lock_v1::{self, ExtSessionLockV1},
};

use super::{Noop, Shell};

/// Where a session lock is in its lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockState {
    /// Not locked.
    Unlocked,
    /// `ext_session_lock_manager_v1.lock` sent; waiting for `locked` or `finished`.
    Locking,
    /// The compositor sent `locked`: the session is securely locked.
    Locked,
}

/// Why `Shell::lock()` could not start a lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockError {
    /// The compositor does not advertise `ext_session_lock_manager_v1`.
    Unsupported,
    /// A session lock is already active or being acquired.
    AlreadyLocked,
}

/// Lifecycle events from `ext-session-lock-v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockEvent {
    /// The compositor confirmed the session is locked (`ext_session_lock_v1.locked`).
    Locked,
    /// The compositor refused (`was_locked == false`) or ended (`was_locked == true`) the lock.
    /// The platform has destroyed the lock object and unmapped/hidden all lock surfaces.
    Finished { was_locked: bool },
    /// A new output appeared while locked; create a `with_lock` window for it and show it.
    OutputAdded(String),
    /// An output disappeared while locked; its lock surface was unmapped and hidden.
    OutputRemoved(String),
    /// The unlock asked for is done: the lock is released and its surfaces are hidden, so
    /// their windows can go.
    Unlocked,
}

/// Which output a session-lock window covers.
#[derive(Clone)]
pub struct LockSpec {
    pub output: String,
}

/// A mapped `ext_session_lock_surface_v1` bound to one output.
pub(super) struct LockSurface {
    pub(super) surface: WlSurface,
    pub(super) lock_surface: ExtSessionLockSurfaceV1,
    pub(super) output: wl_output::WlOutput,
    /// Latest configure serial not yet acknowledged before a commit.
    pub(super) pending_serial: Option<u32>,
}

impl LockSurface {
    /// Acks the pending configure serial, if any, right before committing a matching buffer.
    pub(super) fn ack_pending(&mut self) {
        if let Some(serial) = self.pending_serial.take() {
            self.lock_surface.ack_configure(serial);
        }
    }
}

impl Drop for LockSurface {
    fn drop(&mut self) {
        self.lock_surface.destroy();
        self.surface.destroy();
    }
}

enum LockPhase {
    Unlocked,
    Locking {
        id: u64,
        lock: ExtSessionLockV1,
        /// Caller requested `unlock()` before `locked` arrived.
        pending_unlock: bool,
    },
    Locked {
        id: u64,
        lock: ExtSessionLockV1,
    },
}

pub(super) enum UnlockAction {
    None,
    Pending,
    Unlocked,
}

pub(super) enum LockedAction {
    Ignore,
    Locked,
    AutoUnlocked,
}

pub(super) struct FinishedAction {
    pub(super) unmap: bool,
    pub(super) notify: Option<LockEvent>,
}

pub(super) struct SessionLock {
    manager: Option<ExtSessionLockManagerV1>,
    phase: LockPhase,
    next_id: u64,
}

impl SessionLock {
    pub(super) fn new(globals: &GlobalList, qh: &QueueHandle<Shell>) -> Self {
        Self { manager: globals.bind(qh, 1..=1, Noop).ok(), phase: LockPhase::Unlocked, next_id: 0 }
    }

    pub(super) fn supported(&self) -> bool {
        self.manager.is_some()
    }

    pub(super) fn state(&self) -> LockState {
        match self.phase {
            LockPhase::Unlocked => LockState::Unlocked,
            LockPhase::Locking { .. } => LockState::Locking,
            LockPhase::Locked { .. } => LockState::Locked,
        }
    }

    /// The active lock object when lock surfaces may be created (not unlocked and not pending unlock).
    pub(super) fn active_lock(&self) -> Option<&ExtSessionLockV1> {
        match &self.phase {
            LockPhase::Locking { lock, pending_unlock: false, .. } | LockPhase::Locked { lock, .. } => Some(lock),
            _ => None,
        }
    }

    /// True whenever an `ext_session_lock_v1` object is alive (including `pending_unlock`).
    pub(super) fn has_lock(&self) -> bool {
        !matches!(self.phase, LockPhase::Unlocked)
    }

    pub(super) fn can_create_surfaces(&self) -> bool {
        self.active_lock().is_some()
    }

    pub(super) fn lock(&mut self, qh: &QueueHandle<Shell>) -> Result<(), LockError> {
        let Some(manager) = &self.manager else { return Err(LockError::Unsupported) };
        // Locking again while an unlock waits for `locked` keeps the lock.
        if let LockPhase::Locking { pending_unlock, .. } = &mut self.phase
            && *pending_unlock
        {
            *pending_unlock = false;
            return Ok(());
        }
        if !matches!(self.phase, LockPhase::Unlocked) {
            return Err(LockError::AlreadyLocked);
        }
        self.next_id += 1;
        let id = self.next_id;
        let lock = manager.lock(qh, LockData(id));
        self.phase = LockPhase::Locking { id, lock, pending_unlock: false };
        Ok(())
    }

    pub(super) fn create_surface(&self, lock: &ExtSessionLockV1, surface: WlSurface, output: wl_output::WlOutput, qh: &QueueHandle<Shell>) -> LockSurface {
        let lock_surface = lock.get_lock_surface(&surface, &output, qh, LockSurfaceData(surface.clone()));
        LockSurface { surface, lock_surface, output, pending_serial: None }
    }

    /// Requests unlock. Sends `unlock_and_destroy` immediately when `Locked`, or marks
    /// `pending_unlock` while `Locking` so `unlock_and_destroy` / `destroy` runs as soon
    /// as the compositor responds with `locked` or `finished`.
    pub(super) fn unlock(&mut self) -> UnlockAction {
        match std::mem::replace(&mut self.phase, LockPhase::Unlocked) {
            LockPhase::Locked { lock, .. } => {
                lock.unlock_and_destroy();
                UnlockAction::Unlocked
            }
            LockPhase::Locking { id, lock, .. } => {
                self.phase = LockPhase::Locking { id, lock, pending_unlock: true };
                UnlockAction::Pending
            }
            LockPhase::Unlocked => UnlockAction::None,
        }
    }

    pub(super) fn on_locked(&mut self, id: u64) -> LockedAction {
        match std::mem::replace(&mut self.phase, LockPhase::Unlocked) {
            LockPhase::Locking { id: cur, lock, pending_unlock } if cur == id => {
                if pending_unlock {
                    lock.unlock_and_destroy();
                    LockedAction::AutoUnlocked
                } else {
                    self.phase = LockPhase::Locked { id, lock };
                    LockedAction::Locked
                }
            }
            other => {
                self.phase = other;
                LockedAction::Ignore
            }
        }
    }

    pub(super) fn on_finished(&mut self, id: u64) -> FinishedAction {
        match std::mem::replace(&mut self.phase, LockPhase::Unlocked) {
            LockPhase::Locking { id: cur, lock, pending_unlock } if cur == id => {
                // `locked` was never sent: protocol requires `destroy`, never `unlock_and_destroy`.
                lock.destroy();
                let notify = if pending_unlock { LockEvent::Unlocked } else { LockEvent::Finished { was_locked: false } };
                FinishedAction { unmap: true, notify: Some(notify) }
            }
            LockPhase::Locked { id: cur, lock } if cur == id => {
                // `locked` was sent: protocol requires `unlock_and_destroy`.
                lock.unlock_and_destroy();
                FinishedAction { unmap: true, notify: Some(LockEvent::Finished { was_locked: true }) }
            }
            other => {
                self.phase = other;
                FinishedAction { unmap: false, notify: None }
            }
        }
    }
}

impl Drop for SessionLock {
    fn drop(&mut self) {
        // Deliberately do not send `unlock_and_destroy` on drop while locked (fail-secure).
        if let Some(manager) = &self.manager {
            manager.destroy();
        }
    }
}

/// User data of an `ext_session_lock_v1` object, keyed by lock generation.
pub struct LockData(u64);

impl Dispatch2<ExtSessionLockV1, Shell> for LockData {
    fn event(&self, shell: &mut Shell, _: &ExtSessionLockV1, event: ext_session_lock_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        match event {
            ext_session_lock_v1::Event::Locked => shell.handle_lock_locked(self.0),
            ext_session_lock_v1::Event::Finished => shell.handle_lock_finished(self.0),
            _ => {}
        }
    }
}

/// User data of an `ext_session_lock_surface_v1` object, carrying its `wl_surface`.
pub struct LockSurfaceData(WlSurface);

impl Dispatch2<ExtSessionLockSurfaceV1, Shell> for LockSurfaceData {
    fn event(&self, shell: &mut Shell, _: &ExtSessionLockSurfaceV1, event: ext_session_lock_surface_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if let ext_session_lock_surface_v1::Event::Configure { serial, width, height } = event {
            shell.configure_lock_surface(&self.0, serial, width, height);
        }
    }
}
