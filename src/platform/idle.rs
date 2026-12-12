//! User idle monitoring (`ext-idle-notify-v1`) and idle inhibition (`zwp_idle_inhibit_manager_v1`):
//! any number of simultaneous idle timeouts on the seat, plus inhibiting idle on a mapped
//! shell surface while the shell asks to keep awake.

use std::cell::Cell;

use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    reexports::protocols::wp::idle_inhibit::zv1::client::{zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1, zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1},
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

use super::{Noop, Shell};

/// Identifier of an active idle timeout watcher (`ext-idle-notify-v1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IdleWatchId(u64);

thread_local! {
    static NEXT_WATCH_ID: Cell<u64> = const { Cell::new(0) };
}

impl IdleWatchId {
    pub(super) fn next() -> Self {
        let id = NEXT_WATCH_ID.with(|n| {
            let next = n.get() + 1;
            n.set(next);
            next
        });
        Self(id)
    }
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

    pub(super) fn set_inhibited(&mut self, inhibit: bool) {
        self.inhibit_wanted = inhibit;
        if !inhibit {
            self.clear_inhibitor();
        }
    }

    pub(super) fn inhibited(&self) -> bool {
        self.inhibit_wanted
    }

    pub(super) fn inhibitor_active(&self) -> bool {
        self.inhibitor.is_some()
    }

    pub(super) fn inhibitor_surface(&self) -> Option<&WlSurface> {
        self.inhibitor.as_ref().map(|(s, _)| s)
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

    pub(super) fn ensure_inhibitor(&mut self, candidate: Option<WlSurface>, qh: &QueueHandle<Shell>) {
        if !self.inhibit_wanted {
            self.clear_inhibitor();
            return;
        }
        if self.inhibitor.is_some() {
            return;
        }
        if let (Some(manager), Some(surface)) = (&self.inhibit_manager, candidate) {
            let inh = manager.create_inhibitor(&surface, qh, Noop);
            self.inhibitor = Some((surface, inh));
        }
    }

    pub(super) fn watch(
        &mut self,
        id: IdleWatchId,
        timeout_ms: u32,
        seat: Option<WlSeat>,
        qh: &QueueHandle<Shell>,
        on_change: impl FnMut(bool) + 'static,
    ) -> bool {
        let Some(notifier) = self.notifier.as_ref() else { return false };
        let notification = seat.as_ref().map(|s| notifier.get_idle_notification(timeout_ms, s, qh, IdleWatchData(id.0)));
        self.watches.push(Watch { id: id.0, timeout_ms, seat, notification, idle: false, on_change: Box::new(on_change) });
        true
    }

    pub(super) fn unwatch(&mut self, id: IdleWatchId) -> bool {
        let before = self.watches.len();
        self.watches.retain(|w| w.id != id.0);
        self.watches.len() != before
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
                if std::mem::replace(&mut w.idle, false) {
                    (w.on_change)(false);
                }
            }
        }
    }

    pub(super) fn on_event(&mut self, id: u64, idle: bool) {
        if let Some(w) = self.watches.iter_mut().find(|w| w.id == id) {
            w.idle = idle;
            (w.on_change)(idle);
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

/// User data of an `ext_idle_notification_v1`, keyed by watcher id.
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
