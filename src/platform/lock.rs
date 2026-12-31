//! Session locking over `ext-session-lock-v1`.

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

use super::{
    Noop, Shell,
    listeners::{self, LockEvent},
    mark_sync,
    spec::WindowKind,
    surface::{Mapped, Role},
    window::{LayerWindow, adapters},
};

pub(super) struct LockSurface {
    pub(super) surface: WlSurface,
    lock_surface: ExtSessionLockSurfaceV1,
    pub(super) output: wl_output::WlOutput,
    pending_serial: Option<u32>,
}

impl LockSurface {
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

enum Phase {
    Unlocked,
    /// Asked for, not yet granted; `pending_unlock` when an unlock came meanwhile.
    Locking {
        lock: ExtSessionLockV1,
        pending_unlock: bool,
    },
    Locked(ExtSessionLockV1),
}

pub(super) struct SessionLock {
    manager: Option<ExtSessionLockManagerV1>,
    phase: Phase,
}

impl SessionLock {
    pub(super) fn new(globals: &GlobalList, qh: &QueueHandle<Shell>) -> Self {
        Self { manager: globals.bind(qh, 1..=1, Noop).ok(), phase: Phase::Unlocked }
    }

    pub(super) fn supported(&self) -> bool {
        self.manager.is_some()
    }

    fn has_lock(&self) -> bool {
        !matches!(self.phase, Phase::Unlocked)
    }

    fn active_lock(&self) -> Option<&ExtSessionLockV1> {
        match &self.phase {
            Phase::Locking { lock, pending_unlock: false } | Phase::Locked(lock) => Some(lock),
            _ => None,
        }
    }
}

impl Shell {
    /// Locks the session; already locked, tells so again.
    pub(super) fn lock(&mut self) {
        let Some(manager) = &self.lock.manager else { return listeners::emit_lock(&LockEvent::Finished { was_locked: false }) };
        mark_sync();
        // No frame comes to a shade on its way out while the session is locked.
        self.dim.take_if(|dim| dim.leaving);
        match &mut self.lock.phase {
            Phase::Unlocked => self.lock.phase = Phase::Locking { lock: manager.lock(&self.qh, LockData), pending_unlock: false },
            Phase::Locking { pending_unlock, .. } => *pending_unlock = false,
            Phase::Locked(_) => listeners::emit_lock(&LockEvent::Locked),
        }
    }

    pub(super) fn unlock(&mut self) {
        mark_sync();
        match std::mem::replace(&mut self.lock.phase, Phase::Unlocked) {
            Phase::Locked(lock) => {
                lock.unlock_and_destroy();
                self.end_lock(LockEvent::Unlocked);
            }
            Phase::Locking { lock, .. } => self.lock.phase = Phase::Locking { lock, pending_unlock: true },
            Phase::Unlocked => listeners::emit_lock(&LockEvent::Unlocked),
        }
    }

    /// Maps or unmaps lock surface `i` as its window and the lock have it; whether it was given up.
    pub(super) fn sync_lock(&mut self, i: usize, adapter: &LayerWindow, name: &str) -> bool {
        let (want, mapped) = (adapter.visible.get(), self.surfaces[i].mapped.is_some());
        if want && !mapped {
            self.map_lock(i, name);
        }
        let unmap = mapped && (!want || !self.lock.has_lock());
        if unmap {
            self.unmap_surf(i);
        }
        unmap
    }

    /// Maps lock window `i` on output `name` while the lock is held, one per output.
    fn map_lock(&mut self, i: usize, name: &str) {
        let Some(lock) = self.lock.active_lock().cloned() else { return };
        let Some(output) = self.output_named(name) else { return };
        if self.surfaces.iter().any(|s| s.lock().is_some_and(|l| l.output == output)) {
            return;
        }
        self.map_surf(i, Some(&output), Some(name.into()), |shell, surface| {
            let lock_surface = lock.get_lock_surface(&surface, &output, &shell.qh, LockSurfaceData(surface.clone()));
            Role::Lock(LockSurface { surface, lock_surface, output: output.clone(), pending_serial: None })
        });
    }

    /// Once the lock is given back or lost: drops the lock surfaces, hides their windows
    /// and tells `event`.
    fn end_lock(&mut self, event: LockEvent) {
        for i in 0..self.surfaces.len() {
            if self.surfaces[i].lock().is_some() {
                self.unmap_surf(i);
            }
        }
        for w in adapters().into_iter().filter(|w| matches!(w.kind, WindowKind::Lock(_)) && w.visible.get()) {
            let _ = w.window.hide();
        }
        let _ = self.conn.flush();
        listeners::emit_lock(&event);
    }

    fn on_locked(&mut self, lock: &ExtSessionLockV1) {
        mark_sync();
        match std::mem::replace(&mut self.lock.phase, Phase::Unlocked) {
            Phase::Locking { lock: current, pending_unlock: true } if current == *lock => {
                current.unlock_and_destroy();
                self.end_lock(LockEvent::Unlocked);
            }
            Phase::Locking { lock: current, pending_unlock: false } if current == *lock => {
                self.lock.phase = Phase::Locked(current);
                listeners::emit_lock(&LockEvent::Locked);
            }
            other => self.lock.phase = other,
        }
    }

    fn on_finished(&mut self, lock: &ExtSessionLockV1) {
        mark_sync();
        let event = match std::mem::replace(&mut self.lock.phase, Phase::Unlocked) {
            Phase::Locking { lock: current, pending_unlock } if current == *lock => {
                current.destroy();
                if pending_unlock { LockEvent::Unlocked } else { LockEvent::Finished { was_locked: false } }
            }
            Phase::Locked(current) if current == *lock => {
                current.unlock_and_destroy();
                LockEvent::Finished { was_locked: true }
            }
            other => {
                self.lock.phase = other;
                return;
            }
        };
        self.end_lock(event);
    }
}

struct LockData;

impl Dispatch2<ExtSessionLockV1, Shell> for LockData {
    fn event(&self, shell: &mut Shell, lock: &ExtSessionLockV1, event: ext_session_lock_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        match event {
            ext_session_lock_v1::Event::Locked => shell.on_locked(lock),
            ext_session_lock_v1::Event::Finished => shell.on_finished(lock),
            _ => {}
        }
    }
}

struct LockSurfaceData(WlSurface);

impl Dispatch2<ExtSessionLockSurfaceV1, Shell> for LockSurfaceData {
    fn event(&self, shell: &mut Shell, _: &ExtSessionLockSurfaceV1, event: ext_session_lock_surface_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if let ext_session_lock_surface_v1::Event::Configure { serial, width, height } = event
            && let Some(s) = shell.surf_mut(&self.0)
        {
            if let Some(Mapped { role: Role::Lock(l), .. }) = &mut s.mapped {
                l.pending_serial = Some(serial);
            }
            s.configure((width.max(1), height.max(1)));
        }
    }
}
