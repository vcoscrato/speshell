//! User idle monitoring (`ext-idle-notify-v1`) and idle inhibition (`zwp_idle_inhibit_manager_v1`).

use std::cell::{Cell, RefCell};

use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    reexports::protocols::wp::idle_inhibit::zv1::client::{zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1, zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1},
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface},
    },
    shm::slot::{Buffer, SlotPool},
};
use wayland_client::{
    Connection, QueueHandle,
    globals::GlobalList,
    protocol::{wl_seat::WlSeat, wl_shm, wl_surface::WlSurface},
};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};

use super::{Noop, Region, Shell, Surf, WindowKind, event_loop, region};

/// A watch from `watch_idle`, for `unwatch_idle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IdleWatchId(u64);

impl std::fmt::Display for IdleWatchId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

struct Watch {
    id: u64,
    timeout_ms: u32,
    notification: Option<ExtIdleNotificationV1>,
    idle: bool,
    /// Taken out while it runs, so it may watch and unwatch.
    on_change: Option<Box<dyn FnMut(bool)>>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(n) = self.notification.take() {
            n.destroy();
        }
    }
}

/// The watches, on the seat's idle notifier. Unwatching drops a watch at once, so its
/// events already queued go nowhere.
struct Notify {
    conn: Connection,
    qh: QueueHandle<Shell>,
    notifier: ExtIdleNotifierV1,
    seat: Option<WlSeat>,
    watches: Vec<Watch>,
    last_id: u64,
}

impl Notify {
    fn notification(&self, id: u64, timeout_ms: u32) -> Option<ExtIdleNotificationV1> {
        let seat = self.seat.as_ref()?;
        Some(self.notifier.get_idle_notification(timeout_ms, seat, &self.qh, IdleWatchData(id)))
    }

    /// Moves every watch to the current seat.
    fn rewatch(&mut self) {
        let fresh: Vec<_> = self.watches.iter().map(|w| self.notification(w.id, w.timeout_ms)).collect();
        for (w, notification) in self.watches.iter_mut().zip(fresh) {
            if let Some(old) = std::mem::replace(&mut w.notification, notification) {
                old.destroy();
            }
        }
        let _ = self.conn.flush();
    }
}

impl Drop for Notify {
    fn drop(&mut self) {
        self.watches.clear();
        self.notifier.destroy();
    }
}

thread_local! {
    static NOTIFY: RefCell<Option<Notify>> = const { RefCell::new(None) };
    static INHIBIT_SUPPORTED: Cell<bool> = const { Cell::new(false) };
    /// Whether idling is to be held off; the inhibitor follows before the next frame.
    static INHIBITED: Cell<bool> = const { Cell::new(false) };
    static INHIBITOR_ACTIVE: Cell<bool> = const { Cell::new(false) };
}

fn with<T>(f: impl FnOnce(&mut Notify) -> Option<T>) -> Option<T> {
    NOTIFY.with(|n| n.borrow_mut().as_mut().and_then(f))
}

pub(super) fn init(conn: &Connection, globals: &GlobalList, qh: &QueueHandle<Shell>, seat: Option<&WlSeat>) {
    let Ok(notifier) = globals.bind::<ExtIdleNotifierV1, _, _>(qh, 1..=2, Noop) else { return };
    NOTIFY.set(Some(Notify { conn: conn.clone(), qh: qh.clone(), notifier, seat: seat.cloned(), watches: Vec::new(), last_id: 0 }));
}

pub(super) fn clear() {
    NOTIFY.set(None);
}

pub(super) fn bind_seat(seat: &WlSeat) {
    with(|n| {
        if n.seat.is_none() {
            n.seat = Some(seat.clone());
            n.rewatch();
        }
        Some(())
    });
}

/// Moves the watches to `replacement`; those idle on the old seat resume.
pub(super) fn on_seat_removed(removed: &WlSeat, replacement: Option<&WlSeat>) {
    let resumed: Vec<u64> = with(|n| {
        if n.seat.as_ref() != Some(removed) {
            return None;
        }
        n.seat = replacement.cloned();
        n.rewatch();
        Some(n.watches.iter().filter(|w| w.idle).map(|w| w.id).collect())
    })
    .unwrap_or_default();
    for id in resumed {
        tell(id, false);
    }
}

/// Runs watch `id`'s callback, unless it was unwatched.
fn tell(id: u64, idle: bool) {
    let Some(mut on_change) = with(|n| {
        let w = n.watches.iter_mut().find(|w| w.id == id)?;
        w.idle = idle;
        w.on_change.take()
    }) else {
        return;
    };
    on_change(idle);
    with(|n| {
        n.watches.iter_mut().find(|w| w.id == id)?.on_change = Some(on_change);
        Some(())
    });
}

pub fn idle_notify_supported() -> bool {
    NOTIFY.with_borrow(Option::is_some)
}

/// Tells `on_change` when the user has been idle for `timeout_ms`, and when they're back.
pub fn watch_idle(timeout_ms: u32, on_change: impl FnMut(bool) + 'static) -> Option<IdleWatchId> {
    with(|n| {
        n.last_id += 1;
        let id = n.last_id;
        let notification = n.notification(id, timeout_ms);
        n.watches.push(Watch { id, timeout_ms, notification, idle: false, on_change: Some(Box::new(on_change)) });
        let _ = n.conn.flush();
        Some(IdleWatchId(id))
    })
}

pub fn unwatch_idle(id: IdleWatchId) {
    with(|n| {
        n.watches.retain(|w| w.id != id.0);
        let _ = n.conn.flush();
        Some(())
    });
}

pub fn idle_inhibit_supported() -> bool {
    INHIBIT_SUPPORTED.get()
}

pub fn idle_inhibited() -> bool {
    INHIBITED.get()
}

pub fn idle_inhibitor_active() -> bool {
    INHIBITOR_ACTIVE.get()
}

pub fn set_idle_inhibited(inhibit: bool) {
    INHIBITED.set(inhibit);
    event_loop::ask(Some("inhibit"), |shell| {
        shell.sync_idle_inhibitor();
        let _ = shell.conn.flush();
    });
}

/// The idle inhibitor, held on one of the shell's surfaces that last while idling is held off.
pub(super) struct Idle {
    manager: Option<ZwpIdleInhibitManagerV1>,
    inhibitor: Option<(WlSurface, ZwpIdleInhibitorV1)>,
    stand_in: Option<StandIn>,
}

/// A see-through pixel under the windows, for the inhibitor when the shell has neither a bar nor
/// a wallpaper.
struct StandIn {
    layer: LayerSurface,
    picture: Option<(SlotPool, Buffer)>,
}

impl Idle {
    pub(super) fn new(globals: &GlobalList, qh: &QueueHandle<Shell>) -> Self {
        let manager = globals.bind::<ZwpIdleInhibitManagerV1, _, _>(qh, 1..=1, Noop).ok();
        INHIBIT_SUPPORTED.set(manager.is_some());
        Self { manager, inhibitor: None, stand_in: None }
    }

    fn hold(&mut self, inhibitor: Option<(WlSurface, ZwpIdleInhibitorV1)>) {
        if let Some((_, old)) = std::mem::replace(&mut self.inhibitor, inhibitor) {
            old.destroy();
        }
        INHIBITOR_ACTIVE.set(self.inhibitor.is_some());
    }
}

impl Shell {
    /// Keeps the inhibitor on a surface that lasts while idling is held off: a bar's, else a
    /// wallpaper's, else one made for it. A window that comes and goes would let go of it.
    pub(super) fn sync_idle_inhibitor(&mut self) {
        let Some(manager) = self.idle.manager.clone().filter(|_| INHIBITED.get()) else {
            self.idle.hold(None);
            self.idle.stand_in = None;
            return;
        };
        let bar = |s: &&Surf| matches!(&s.adapter.kind, WindowKind::Layer(spec) if spec.borrow().exclusive_zone > 0);
        let bars = self.surfaces.iter().filter(bar).filter_map(Surf::surface);
        let mut lasting = bars.chain(self.stills.iter().map(|s| s.layer.wl_surface()));
        let held = self.idle.inhibitor.as_ref().map(|(surface, _)| surface);
        if held.is_some_and(|held| lasting.clone().any(|s| s == held)) {
            return;
        }
        let found = lasting.next().cloned();
        let stands_in = found.is_none();
        let surface = found.or_else(|| self.stand_in());
        if self.idle.inhibitor.as_ref().map(|(held, _)| held) != surface.as_ref() {
            let inhibitor = surface.map(|surface| {
                let inhibitor = manager.create_inhibitor(&surface, &self.qh, Noop);
                (surface, inhibitor)
            });
            self.idle.hold(inhibitor);
        }
        if !stands_in {
            self.idle.stand_in = None;
        }
    }

    /// The stand-in's surface, made when there is a screen for it.
    fn stand_in(&mut self) -> Option<WlSurface> {
        if self.idle.stand_in.is_none() {
            self.output_state.outputs().next()?;
            let surface = self.compositor.create_surface(&self.qh);
            surface.set_input_region(region(&self.compositor, &[]).as_ref().map(Region::wl_region));
            let layer = self.layer_shell.create_layer_surface(&self.qh, surface, Layer::Bottom, Some("speshell-awake"), None);
            layer.set_anchor(Anchor::TOP | Anchor::LEFT);
            layer.set_size(1, 1);
            layer.set_exclusive_zone(-1);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.commit();
            self.idle.stand_in = Some(StandIn { layer, picture: None });
        }
        self.idle.stand_in.as_ref().map(|s| s.layer.wl_surface().clone())
    }

    /// Gives the stand-in its pixel once it is configured; false for any other surface.
    pub(super) fn configure_stand_in(&mut self, layer: &LayerSurface) -> bool {
        let Some(stand_in) = self.idle.stand_in.as_mut().filter(|s| &s.layer == layer) else { return false };
        if stand_in.picture.is_none()
            && let Ok(mut pool) = SlotPool::new(4, &self.shm)
            && let Ok((buffer, pixel)) = pool.create_buffer(1, 1, 4, wl_shm::Format::Argb8888)
        {
            pixel.fill(0);
            if buffer.attach_to(layer.wl_surface()).is_ok() {
                layer.wl_surface().damage_buffer(0, 0, 1, 1);
                stand_in.picture = Some((pool, buffer));
            }
        }
        layer.commit();
        true
    }

    /// Its screen went, and the stand-in with it; the next sync makes another.
    pub(super) fn close_stand_in(&mut self, layer: &LayerSurface) {
        if self.idle.stand_in.take_if(|s| &s.layer == layer).is_some() {
            self.idle.hold(None);
        }
    }
}

impl Drop for Idle {
    fn drop(&mut self) {
        self.hold(None);
        if let Some(manager) = &self.manager {
            manager.destroy();
        }
    }
}

pub struct IdleWatchData(u64);

impl Dispatch2<ExtIdleNotificationV1, Shell> for IdleWatchData {
    fn event(&self, _: &mut Shell, _: &ExtIdleNotificationV1, event: ext_idle_notification_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        match event {
            ext_idle_notification_v1::Event::Idled => tell(self.0, true),
            ext_idle_notification_v1::Event::Resumed => tell(self.0, false),
            _ => {}
        }
    }
}
