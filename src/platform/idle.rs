//! User idle monitoring (`ext-idle-notify-v1`) and idle inhibition (`zwp_idle_inhibit_manager_v1`).

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
};

use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    reexports::protocols::wp::idle_inhibit::zv1::client::{zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1, zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1},
    shell::WaylandSurface,
};
use wayland_client::{
    Connection, QueueHandle,
    globals::GlobalList,
    protocol::{wl_seat::WlSeat, wl_surface::WlSurface},
};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};

use super::{Noop, Shell, WindowKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IdleWatchId(u64);

thread_local! {
    static NEXT_WATCH_ID: Cell<u64> = const { Cell::new(0) };
    /// Immediately suppresses stale Idled/Resumed callbacks queued in the same Wayland batch.
    static CANCELLED: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
}

impl IdleWatchId {
    pub(super) fn next() -> Self {
        Self(NEXT_WATCH_ID.with(|n| {
            let next = n.get() + 1;
            n.set(next);
            next
        }))
    }
}

pub(super) fn mark_cancelled(id: IdleWatchId) {
    CANCELLED.with(|c| c.borrow_mut().insert(id.0));
}

impl std::fmt::Display for IdleWatchId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

struct Watch {
    id: u64,
    timeout_ms: u32,
    seat: Option<WlSeat>,
    notification: Option<ExtIdleNotificationV1>,
    idle: bool,
    on_change: Box<dyn FnMut(bool)>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(n) = self.notification.take() {
            n.destroy();
        }
    }
}

pub(super) struct Idle {
    notifier: Option<ExtIdleNotifierV1>,
    watches: Vec<Watch>,
    inhibit_manager: Option<ZwpIdleInhibitManagerV1>,
    inhibit_wanted: bool,
    inhibitor: Option<(WlSurface, ZwpIdleInhibitorV1)>,
}

impl Idle {
    pub(super) fn new(globals: &GlobalList, qh: &QueueHandle<Shell>) -> Self {
        Self {
            notifier: globals.bind(qh, 1..=2, Noop).ok(),
            watches: Vec::new(),
            inhibit_manager: globals.bind(qh, 1..=1, Noop).ok(),
            inhibit_wanted: false,
            inhibitor: None,
        }
    }

    pub(super) fn notify_supported(&self) -> bool {
        self.notifier.is_some()
    }

    pub(super) fn inhibit_supported(&self) -> bool {
        self.inhibit_manager.is_some()
    }

    pub(super) fn inhibited(&self) -> bool {
        self.inhibit_wanted
    }

    pub(super) fn inhibitor_active(&self) -> bool {
        self.inhibitor.is_some()
    }

    pub(super) fn clear_inhibitor(&mut self) {
        if let Some((_, inh)) = self.inhibitor.take() {
            inh.destroy();
        }
    }

    pub(super) fn on_surface_unmapping(&mut self, surface: &WlSurface) {
        if self.inhibitor.as_ref().is_some_and(|(s, _)| s == surface) {
            self.clear_inhibitor();
        }
    }

    pub(super) fn on_seat_added(&mut self, seat: &WlSeat, qh: &QueueHandle<Shell>) {
        let Some(notifier) = &self.notifier else { return };
        for w in &mut self.watches {
            if w.notification.is_none() {
                w.seat = Some(seat.clone());
                w.notification = Some(notifier.get_idle_notification(w.timeout_ms, seat, qh, IdleWatchData(w.id)));
            }
        }
    }

    pub(super) fn on_seat_removed(&mut self, removed: &WlSeat, replacement: Option<WlSeat>, qh: &QueueHandle<Shell>) {
        let notifier = self.notifier.as_ref();
        for w in &mut self.watches {
            if w.seat.as_ref() == Some(removed) {
                if let Some(n) = w.notification.take() {
                    n.destroy();
                }
                w.seat = replacement.clone();
                if let (Some(notifier), Some(seat)) = (notifier, &w.seat) {
                    w.notification = Some(notifier.get_idle_notification(w.timeout_ms, seat, qh, IdleWatchData(w.id)));
                }
                if std::mem::replace(&mut w.idle, false) && !CANCELLED.with(|c| c.borrow().contains(&w.id)) {
                    (w.on_change)(false);
                }
            }
        }
    }

    fn on_event(&mut self, id: u64, idle: bool) {
        if CANCELLED.with(|c| c.borrow().contains(&id)) {
            return;
        }
        if let Some(w) = self.watches.iter_mut().find(|w| w.id == id) {
            w.idle = idle;
            (w.on_change)(idle);
        }
    }
}

impl Shell {
    pub(super) fn watch_idle(&mut self, id: IdleWatchId, timeout_ms: u32, on_change: impl FnMut(bool) + 'static) {
        if CANCELLED.with(|c| c.borrow().contains(&id.0)) {
            return;
        }
        let Some(notifier) = self.idle.notifier.as_ref() else { return };
        let seat = self.seat_state.seats().next();
        let notification = seat.as_ref().map(|s| notifier.get_idle_notification(timeout_ms, s, &self.qh, IdleWatchData(id.0)));
        self.idle.watches.push(Watch { id: id.0, timeout_ms, seat, notification, idle: false, on_change: Box::new(on_change) });
        let _ = self.conn.flush();
    }

    pub(super) fn unwatch_idle(&mut self, id: IdleWatchId) {
        CANCELLED.with(|c| c.borrow_mut().remove(&id.0));
        let before = self.idle.watches.len();
        self.idle.watches.retain(|w| w.id != id.0);
        if self.idle.watches.len() != before {
            let _ = self.conn.flush();
        }
    }

    pub(super) fn set_idle_inhibited(&mut self, inhibit: bool) {
        self.idle.inhibit_wanted = inhibit;
        if !inhibit {
            self.idle.clear_inhibitor();
        }
        self.sync_idle_inhibitor();
        let _ = self.conn.flush();
    }

    pub(super) fn sync_idle_inhibitor(&mut self) {
        if !self.idle.inhibit_wanted {
            self.idle.clear_inhibitor();
            return;
        }
        if let Some((surf, _)) = &self.idle.inhibitor {
            let still_mapped = self.surfaces.iter().any(|s| s.role.as_ref().is_some_and(|r| r.wl_surface() == surf))
                || self.stills.iter().any(|s| s.layer.wl_surface() == surf);
            if still_mapped {
                return;
            }
            self.idle.clear_inhibitor();
        }
        let candidate = self
            .surfaces
            .iter()
            .find(|s| s.role.is_some() && matches!(&s.adapter.kind, WindowKind::Layer(spec) if spec.borrow().exclusive_zone > 0))
            .or_else(|| self.surfaces.iter().find(|s| s.role.is_some()))
            .and_then(|s| s.role.as_ref().map(|r| r.wl_surface().clone()))
            .or_else(|| self.stills.first().map(|s| s.layer.wl_surface().clone()));
        if let (Some(manager), Some(surface)) = (&self.idle.inhibit_manager, candidate) {
            let inh = manager.create_inhibitor(&surface, &self.qh, Noop);
            self.idle.inhibitor = Some((surface, inh));
        }
    }
}

impl Drop for Idle {
    fn drop(&mut self) {
        self.watches.clear();
        self.clear_inhibitor();
        if let Some(notifier) = &self.notifier {
            notifier.destroy();
        }
        if let Some(manager) = &self.inhibit_manager {
            manager.destroy();
        }
    }
}

pub struct IdleWatchData(u64);

impl Dispatch2<ExtIdleNotificationV1, Shell> for IdleWatchData {
    fn event(&self, shell: &mut Shell, _: &ExtIdleNotificationV1, event: ext_idle_notification_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        match event {
            ext_idle_notification_v1::Event::Idled => shell.idle.on_event(self.0, true),
            ext_idle_notification_v1::Event::Resumed => shell.idle.on_event(self.0, false),
            _ => {}
        }
    }
}
