//! Translate Wayland seat changes, keyboard focus and pointer events into Slint events.

use slint::{
    LogicalPosition, SharedString,
    platform::{Key, PointerEventButton, WindowEvent},
};
use smithay_client_toolkit::seat::{
    Capability, SeatHandler, SeatState,
    keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
    pointer::{PointerEvent, PointerEventKind, PointerHandler, ThemeSpec},
};
use smithay_client_toolkit::shell::WaylandSurface;
use wayland_client::{
    Connection, QueueHandle,
    protocol::{wl_keyboard, wl_pointer, wl_seat, wl_surface::WlSurface},
};

use super::{Shell, clipboard, cursor, event_loop};

impl Shell {
    pub(super) fn apply_focused_cursor(&mut self, force: bool) {
        let (Some(pointer), Some(focus)) = (&self.pointer, &self.pointer_focus) else { return };
        let want = if let Some(window) = self.window_for(focus) {
            window.cursor_dirty.set(false);
            window.cursor.get()
        } else {
            cursor::Cursor::default()
        };
        if force || self.applied_cursor != Some(want) {
            cursor::apply(pointer, &self.conn, want);
            self.applied_cursor = Some(want);
        }
    }

    fn key(&mut self, event: &KeyEvent, make: fn(SharedString) -> WindowEvent) {
        let Some(focus) = self.keyboard_focus.clone() else { return };
        let Some(window) = self.window_for(&focus) else { return };
        let Some(text) = key_text(event) else { return };
        window.window.dispatch_event(make(text));
    }
}

/// SCTK gives text to presses only, where none means a compose in progress: a release, or
/// a repeat from the compositor, is of the key's character.
fn with_char(mut event: KeyEvent) -> KeyEvent {
    if event.utf8.is_none() {
        event.utf8 = event.keysym.key_char().filter(|c| !c.is_control()).map(String::from);
    }
    event
}

fn key_text(event: &KeyEvent) -> Option<SharedString> {
    let special = match event.keysym {
        Keysym::Escape => Some(Key::Escape),
        Keysym::Return | Keysym::KP_Enter => Some(Key::Return),
        Keysym::BackSpace => Some(Key::Backspace),
        Keysym::Delete | Keysym::KP_Delete => Some(Key::Delete),
        Keysym::Tab => Some(Key::Tab),
        Keysym::ISO_Left_Tab => Some(Key::Backtab),
        Keysym::Left | Keysym::KP_Left => Some(Key::LeftArrow),
        Keysym::Right | Keysym::KP_Right => Some(Key::RightArrow),
        Keysym::Up | Keysym::KP_Up => Some(Key::UpArrow),
        Keysym::Down | Keysym::KP_Down => Some(Key::DownArrow),
        Keysym::Home | Keysym::KP_Home => Some(Key::Home),
        Keysym::End | Keysym::KP_End => Some(Key::End),
        Keysym::Page_Up | Keysym::KP_Page_Up => Some(Key::PageUp),
        Keysym::Page_Down | Keysym::KP_Page_Down => Some(Key::PageDown),
        _ => None,
    };
    if let Some(key) = special {
        return Some(key.into());
    }
    match event.utf8.as_deref() {
        // With Ctrl held, xkb turns letters into control codes; Slint's shortcuts want the letter.
        Some(t) if t.chars().any(char::is_control) => event.keysym.key_char().filter(|c| !c.is_control()).map(|c| c.into()),
        Some(t) if !t.is_empty() => Some(t.into()),
        _ => None,
    }
}

impl SeatHandler for Shell {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        clipboard::bind_seat(&seat, qh);
        self.idle.on_seat_added(&seat, qh);
    }
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, capability: Capability) {
        clipboard::bind_seat(&seat, qh);
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            let handle = self.loop_handle.clone();
            self.keyboard = self
                .seat_state
                .get_keyboard_with_repeat(
                    qh,
                    &seat,
                    None,
                    handle,
                    Box::new(|shell: &mut Shell, _, event| shell.key(&event, |text| WindowEvent::KeyPressRepeated { text })),
                )
                .ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            let surface = self.compositor.create_surface(qh);
            let (name, size) = cursor::theme_spec();
            self.pointer =
                self.seat_state.get_pointer_with_theme::<Shell, ()>(qh, &seat, self.shm.wl_shm(), surface, ThemeSpec::Named { name: &name, size }).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, capability: Capability) {
        // No leave comes after the device goes: the windows hear it here.
        if capability == Capability::Keyboard {
            if let Some(k) = self.keyboard.take() {
                k.release();
            }
            if let Some(window) = self.keyboard_focus.take().and_then(|f| self.window_for(&f)) {
                window.window.dispatch_event(WindowEvent::WindowActiveChanged(false));
            }
            self.modifiers = Modifiers::default();
        }
        if capability == Capability::Pointer {
            self.pointer_focus = None;
            self.applied_cursor = None;
            for s in self.surfaces.iter().filter(|s| s.role.is_some()) {
                s.adapter.window.dispatch_event(WindowEvent::PointerExited);
            }
            self.pointer = None;
        }
    }
    fn remove_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        let replacement = self.seat_state.seats().find(|s| s != &seat);
        self.idle.on_seat_removed(&seat, replacement, qh);
    }
}

impl KeyboardHandler for Shell {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, surface: &WlSurface, serial: u32, _: &[u32], _: &[Keysym]) {
        clipboard::input_serial(serial);
        self.keyboard_focus = Some(surface.clone());
        if let Some(window) = self.window_for(surface) {
            window.window.dispatch_event(WindowEvent::WindowActiveChanged(true));
        }
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, surface: &WlSurface, _: u32) {
        if let Some(window) = self.window_for(surface) {
            window.window.dispatch_event(WindowEvent::WindowActiveChanged(false));
        }
        self.keyboard_focus = None;
        // Slint forgets the held modifiers when a window goes inactive.
        self.modifiers = Modifiers::default();
    }
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, serial: u32, event: KeyEvent) {
        clipboard::input_serial(serial);
        self.key(&event, |text| WindowEvent::KeyPressed { text });
    }
    /// The compositor's own repeat (wl_seat 10).
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.key(&with_char(event), |text| WindowEvent::KeyPressRepeated { text });
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, serial: u32, event: KeyEvent) {
        clipboard::input_serial(serial);
        self.key(&with_char(event), |text| WindowEvent::KeyReleased { text });
    }
    /// Slint tracks modifiers from the presses and releases of the modifier keys, so each
    /// change in the compositor's modifier state becomes one.
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, held: Modifiers, _: RawModifiers, _: u32) {
        event_loop::set_caps_lock(held.caps_lock);
        let Some(window) = self.keyboard_focus.as_ref().and_then(|f| self.window_for(f)) else { return };
        let was = self.modifiers;
        for (key, before, now) in
            [(Key::Control, was.ctrl, held.ctrl), (Key::Shift, was.shift, held.shift), (Key::Alt, was.alt, held.alt), (Key::Meta, was.logo, held.logo)]
        {
            if before != now {
                let text = key.into();
                window.window.dispatch_event(if now { WindowEvent::KeyPressed { text } } else { WindowEvent::KeyReleased { text } });
            }
        }
        self.modifiers = held;
    }
}

impl PointerHandler for Shell {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for event in events {
            let entered = matches!(event.kind, PointerEventKind::Enter { .. });
            if entered {
                self.pointer_focus = Some(event.surface.clone());
                self.applied_cursor = None;
            } else if matches!(event.kind, PointerEventKind::Leave { .. }) && self.pointer_focus.as_ref() == Some(&event.surface) {
                self.pointer_focus = None;
                self.applied_cursor = None;
            }
            if let PointerEventKind::Press { serial, .. } | PointerEventKind::Release { serial, .. } = event.kind {
                clipboard::input_serial(serial);
            }
            if let Some(dim) = &self.dim
                && dim.layer.wl_surface() == &event.surface
            {
                if entered {
                    self.apply_focused_cursor(true);
                }
                if let PointerEventKind::Press { .. } = event.kind
                    && let Some(hook) = self.hooks.dim_clicked.as_mut()
                {
                    hook();
                }
                continue;
            }
            let Some(window) = self.window_for(&event.surface) else { continue };
            let position = LogicalPosition::new(event.position.0 as f32, event.position.1 as f32);
            let button = |b: u32| match b {
                0x110 => PointerEventButton::Left,
                0x111 => PointerEventButton::Right,
                0x112 => PointerEventButton::Middle,
                _ => PointerEventButton::Other,
            };
            let slint_event = match event.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => WindowEvent::PointerMoved { position },
                PointerEventKind::Leave { .. } => WindowEvent::PointerExited,
                PointerEventKind::Press { button: b, .. } => WindowEvent::PointerPressed { position, button: button(b) },
                PointerEventKind::Release { button: b, .. } => WindowEvent::PointerReleased { position, button: button(b) },
                PointerEventKind::Axis { horizontal, vertical, .. } => {
                    let delta = |a: smithay_client_toolkit::seat::pointer::AxisScroll| {
                        if a.value120 != 0 { -(a.value120 as f32) / 120.0 * 60.0 } else { -(a.absolute as f32) }
                    };
                    WindowEvent::PointerScrolled { position, delta_x: delta(horizontal), delta_y: delta(vertical) }
                }
            };
            window.window.dispatch_event(slint_event);
            if entered {
                self.apply_focused_cursor(true);
            } else if window.cursor_dirty.get() && self.pointer_focus.as_ref() == Some(&event.surface) {
                self.apply_focused_cursor(false);
            }
        }
    }
}
