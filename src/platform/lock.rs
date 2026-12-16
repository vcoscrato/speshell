//! Session locking over `ext-session-lock-v1`.

use slint::PhysicalSize;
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

use super::{ADAPTERS, Draw, Noop, Role, Shell, WindowKind, event_loop, gl};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockState {
    Unlocked,
    Locking,
    Locked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockError {
    Unsupported,
    AlreadyLocked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockEvent {
    Locked,
    Finished { was_locked: bool },
    OutputAdded(String),
    OutputRemoved(String),
    Unlocked,
}

#[derive(Clone)]
pub struct LockSpec {
    pub output: String,
}

pub(super) struct LockSurface {
    pub(super) surface: WlSurface,
    pub(super) lock_surface: ExtSessionLockSurfaceV1,
    pub(super) output: wl_output::WlOutput,
    pub(super) pending_serial: Option<u32>,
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

enum LockPhase {
    Unlocked,
    Locking { id: u64, lock: ExtSessionLockV1, pending_unlock: bool },
    Locked { id: u64, lock: ExtSessionLockV1 },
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

    pub(super) fn active_lock(&self) -> Option<&ExtSessionLockV1> {
        match &self.phase {
            LockPhase::Locking { lock, pending_unlock: false, .. } | LockPhase::Locked { lock, .. } => Some(lock),
            _ => None,
        }
    }

    pub(super) fn has_lock(&self) -> bool {
        !matches!(self.phase, LockPhase::Unlocked)
    }

    pub(super) fn can_create_surfaces(&self) -> bool {
        self.active_lock().is_some()
    }

    pub(super) fn create_surface(&self, lock: &ExtSessionLockV1, surface: WlSurface, output: wl_output::WlOutput, qh: &QueueHandle<Shell>) -> LockSurface {
        let lock_surface = lock.get_lock_surface(&surface, &output, qh, LockSurfaceData(surface.clone()));
        LockSurface { surface, lock_surface, output, pending_serial: None }
    }
}

impl Shell {
    pub(super) fn lock(&mut self) -> Result<(), LockError> {
        let Some(manager) = &self.lock.manager else { return Err(LockError::Unsupported) };
        if let LockPhase::Locking { pending_unlock, .. } = &mut self.lock.phase
            && *pending_unlock
        {
            *pending_unlock = false;
            return Ok(());
        }
        if !matches!(self.lock.phase, LockPhase::Unlocked) {
            return Err(LockError::AlreadyLocked);
        }
        self.lock.next_id += 1;
        let id = self.lock.next_id;
        let lock = manager.lock(&self.qh, LockData(id));
        self.lock.phase = LockPhase::Locking { id, lock, pending_unlock: false };
        Ok(())
    }

    pub(super) fn unlock(&mut self) {
        match std::mem::replace(&mut self.lock.phase, LockPhase::Unlocked) {
            LockPhase::Locked { lock, .. } => {
                lock.unlock_and_destroy();
                self.unmap_lock_surfaces();
                let _ = self.conn.flush();
                event_loop::emit_lock(&LockEvent::Unlocked);
            }
            LockPhase::Locking { id, lock, .. } => {
                self.lock.phase = LockPhase::Locking { id, lock, pending_unlock: true };
            }
            LockPhase::Unlocked => event_loop::emit_lock(&LockEvent::Unlocked),
        }
    }

    fn unmap_lock_surfaces(&mut self) {
        for i in 0..self.surfaces.len() {
            if matches!(self.surfaces[i].adapter.kind, WindowKind::Lock(_)) {
                self.unmap_surf(i);
                let _ = self.surfaces[i].adapter.window.hide();
            }
        }
        ADAPTERS.with(|a| {
            for w in a.borrow().iter() {
                if matches!(w.kind, WindowKind::Lock(_)) && w.visible.get() {
                    let _ = w.window.hide();
                }
            }
        });
    }

    fn handle_lock_locked(&mut self, id: u64) {
        match std::mem::replace(&mut self.lock.phase, LockPhase::Unlocked) {
            LockPhase::Locking { id: cur, lock, pending_unlock } if cur == id => {
                if pending_unlock {
                    lock.unlock_and_destroy();
                    self.unmap_lock_surfaces();
                    let _ = self.conn.flush();
                    event_loop::emit_lock(&LockEvent::Unlocked);
                } else {
                    self.lock.phase = LockPhase::Locked { id, lock };
                    event_loop::emit_lock(&LockEvent::Locked);
                }
            }
            other => self.lock.phase = other,
        }
    }

    fn handle_lock_finished(&mut self, id: u64) {
        let event = match std::mem::replace(&mut self.lock.phase, LockPhase::Unlocked) {
            LockPhase::Locking { id: cur, lock, pending_unlock } if cur == id => {
                lock.destroy();
                if pending_unlock { LockEvent::Unlocked } else { LockEvent::Finished { was_locked: false } }
            }
            LockPhase::Locked { id: cur, lock } if cur == id => {
                lock.unlock_and_destroy();
                LockEvent::Finished { was_locked: true }
            }
            other => {
                self.lock.phase = other;
                return;
            }
        };
        self.unmap_lock_surfaces();
        let _ = self.conn.flush();
        event_loop::emit_lock(&event);
    }

    fn configure_lock_surface(&mut self, surface: &WlSurface, serial: u32, width: u32, height: u32) {
        let Some(s) = self.surf_mut(surface) else { return };
        if let Some(ls) = s.role.as_mut().and_then(Role::as_lock_mut) {
            ls.pending_serial = Some(serial);
        }
        let (w, h) = (width.max(1), height.max(1));
        if (w, h) != s.size || !s.configured {
            s.size = (w, h);
            s.fit();
        }
        let PhysicalSize { width: pw, height: ph } = s.adapter.size.get();
        if let Draw::Gl(_, slot) = &s.adapter.draw
            && slot.borrow().is_none()
        {
            *slot.borrow_mut() = gl::Target::new(surface, pw, ph);
        }
        s.configured = true;
        s.adapter.needs_redraw.set(true);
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

pub struct LockSurfaceData(WlSurface);

impl Dispatch2<ExtSessionLockSurfaceV1, Shell> for LockSurfaceData {
    fn event(&self, shell: &mut Shell, _: &ExtSessionLockSurfaceV1, event: ext_session_lock_surface_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if let ext_session_lock_surface_v1::Event::Configure { serial, width, height } = event {
            shell.configure_lock_surface(&self.0, serial, width, height);
        }
    }
}
