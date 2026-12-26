//! The focused text field, which Speshell writes into as the seat's input method (`input-method-v2`).

use std::{cell::RefCell, time::Duration};

use smithay_client_toolkit::dispatch2::Dispatch2;
use wayland_client::{Connection, QueueHandle, globals::GlobalList, protocol::wl_seat::WlSeat};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
    zwp_input_method_v2::{self, ZwpInputMethodV2},
};

use super::{Noop, Shell};

/// Wayland caps a message near 4 KB, so text travels in pieces of at most this many bytes.
const PIECE: usize = 3800;
/// How long to wait for a field to take focus.
const FIELD_WAIT: Duration = Duration::from_secs(1);

type Ready = Box<dyn FnOnce(bool)>;

struct InputMethod {
    conn: Connection,
    qh: QueueHandle<Shell>,
    manager: ZwpInputMethodManagerV2,
    seat: Option<WlSeat>,
    method: Option<ZwpInputMethodV2>,
    /// Another input method holds the seat.
    unavailable: bool,
    /// Whether a field takes text, as of the last `done`, and as the events since then say.
    active: bool,
    incoming: bool,
    serial: u32,
    waiting: Option<Ready>,
    timer: slint::Timer,
}

impl InputMethod {
    fn method(&mut self) -> Option<&ZwpInputMethodV2> {
        if self.method.is_none()
            && !self.unavailable
            && let Some(seat) = &self.seat
        {
            self.method = Some(self.manager.get_input_method(seat, &self.qh, Events));
            (self.active, self.incoming, self.serial) = (false, false, 0);
            let _ = self.conn.flush();
        }
        self.method.as_ref()
    }

    /// Ends the wait for a field.
    fn take_waiting(&mut self) -> Option<Ready> {
        self.timer.stop();
        self.waiting.take()
    }

    fn drop_method(&mut self) -> Option<Ready> {
        if let Some(method) = self.method.take() {
            method.destroy();
            let _ = self.conn.flush();
        }
        (self.active, self.incoming) = (false, false);
        self.take_waiting()
    }
}

impl Drop for InputMethod {
    fn drop(&mut self) {
        self.drop_method();
        self.manager.destroy();
    }
}

/// `text` in pieces of at most `PIECE` bytes, split between characters.
fn pieces(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let mut end = rest.len().min(PIECE);
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        let (piece, after) = rest.split_at(end);
        rest = after;
        Some(piece)
    })
}

thread_local! {
    static IME: RefCell<Option<InputMethod>> = const { RefCell::new(None) };
}

fn with<T>(f: impl FnOnce(&mut InputMethod) -> T) -> Option<T> {
    IME.with(|i| i.borrow_mut().as_mut().map(f))
}

pub(super) fn init(conn: &Connection, globals: &GlobalList, qh: &QueueHandle<Shell>, seat: Option<&WlSeat>) {
    let Ok(manager) = globals.bind::<ZwpInputMethodManagerV2, _, _>(qh, 1..=1, Noop) else { return };
    IME.set(Some(InputMethod {
        conn: conn.clone(),
        qh: qh.clone(),
        manager,
        seat: seat.cloned(),
        method: None,
        unavailable: false,
        active: false,
        incoming: false,
        serial: 0,
        waiting: None,
        timer: slint::Timer::default(),
    }));
    // Held from the start: Hyprland activates an input method only for fields focused after it exists.
    with(|i| i.method().is_some());
}

pub(super) fn clear() {
    IME.set(None);
}

pub(super) fn bind_seat(seat: &WlSeat) {
    with(|i| {
        if i.seat.is_none() {
            i.seat = Some(seat.clone());
            i.method();
        }
    });
}

pub(super) fn on_seat_removed(removed: &WlSeat, replacement: Option<&WlSeat>) {
    let pending = with(|i| {
        if i.seat.as_ref() != Some(removed) {
            return None;
        }
        let pending = i.drop_method();
        i.seat = replacement.cloned();
        i.method();
        pending
    })
    .flatten();
    if let Some(ready) = pending {
        ready(false);
    }
}

/// Whether the compositor lets Speshell write into other apps' text fields.
pub fn supported() -> bool {
    with(|_| ()).is_some()
}

/// Tells `ready` whether a text field has focus, once one does or a second has passed.
pub fn on_field(ready: impl FnOnce(bool) + 'static) {
    match with(|i| i.method().is_some().then_some(i.active)).flatten() {
        None => ready(false),
        Some(true) => ready(true),
        Some(false) => {
            with(|i| {
                i.waiting = Some(Box::new(ready));
                i.timer.start(slint::TimerMode::SingleShot, FIELD_WAIT, || {
                    if let Some(ready) = with(InputMethod::take_waiting).flatten() {
                        ready(false);
                    }
                });
            });
        }
    }
}

/// Inserts `text` into the focused field; false when none has the focus any more.
pub fn insert(text: &str) -> bool {
    with(|i| {
        let Some(method) = i.method.as_ref().filter(|_| i.active) else { return false };
        for piece in pieces(text) {
            method.commit_string(piece.into());
            method.commit(i.serial);
        }
        i.conn.flush().is_ok()
    })
    .unwrap_or(false)
}

/// Ends the wait for a field, and tries again for the seat if another input method held it.
pub fn release() {
    let pending = with(|i| {
        i.unavailable = false;
        i.method();
        i.take_waiting()
    })
    .flatten();
    if let Some(ready) = pending {
        ready(false);
    }
}

struct Events;

impl Dispatch2<ZwpInputMethodV2, Shell> for Events {
    fn event(&self, _: &mut Shell, _: &ZwpInputMethodV2, event: zwp_input_method_v2::Event, _: &Connection, _: &QueueHandle<Shell>) {
        match event {
            zwp_input_method_v2::Event::Activate => {
                with(|i| i.incoming = true);
            }
            zwp_input_method_v2::Event::Deactivate => {
                with(|i| i.incoming = false);
            }
            zwp_input_method_v2::Event::Done => {
                let waiting = with(|i| {
                    i.serial = i.serial.wrapping_add(1);
                    i.active = i.incoming;
                    if i.active { i.take_waiting() } else { None }
                })
                .flatten();
                if let Some(ready) = waiting {
                    ready(true);
                }
            }
            zwp_input_method_v2::Event::Unavailable => {
                let pending = with(|i| {
                    let pending = i.drop_method();
                    i.unavailable = true;
                    pending
                })
                .flatten();
                if let Some(ready) = pending {
                    ready(false);
                }
            }
            _ => {}
        }
    }
}
