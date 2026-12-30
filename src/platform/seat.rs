//! Translate Wayland seat changes, keyboard focus and pointer events into Slint events.

use slint::{
    LogicalPosition, SharedString,
    platform::{Key, PointerEventButton, WindowEvent},
};
use smithay_client_toolkit::seat::{
    Capability, SeatHandler, SeatState,
    keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
    pointer::{PointerEvent, PointerEventKind, PointerHandler, ThemeSpec},
    relative_pointer::{RelativeMotionEvent, RelativePointerHandler},
};
use smithay_client_toolkit::shell::WaylandSurface;
use wayland_client::{
    Connection, Proxy, QueueHandle,
    protocol::{wl_keyboard, wl_pointer, wl_seat, wl_surface::WlSurface},
};
use wayland_protocols::wp::relative_pointer::zv1::client::zwp_relative_pointer_v1::ZwpRelativePointerV1;

use super::{Shell, clipboard, cursor, event_loop, follow, idle, input_method, listeners};

impl Shell {
    /// Shows the cursor that the surface under the pointer wants, unless it shows.
    pub(super) fn apply_cursor(&mut self) {
        let Some((surface, _)) = &self.pointer_focus else { return };
        let want = self.window_for(surface).map(|w| w.cursor.get()).unwrap_or_default();
        if let (Some((_, pointer)), Some((_, shown))) = (&self.pointer, &mut self.pointer_focus)
            && *shown != Some(want)
        {
            cursor::apply(pointer, &self.conn, want);
            *shown = Some(want);
        }
    }

    /// Takes the keyboard from the window that has it.
    pub(super) fn drop_keyboard_focus(&mut self) {
        if let Some(window) = self.keyboard_focus.take().and_then(|f| self.window_for(&f)) {
            window.window.dispatch_event(WindowEvent::WindowActiveChanged(false));
        }
        self.modifiers = Modifiers::default();
    }

    fn key(&mut self, event: &KeyEvent, make: fn(SharedString) -> WindowEvent) {
        let Some(focus) = self.keyboard_focus.clone() else { return };
        let Some(window) = self.window_for(&focus) else { return };
        let Some(text) = key_text(event) else { return };
        window.find_focus();
        window.window.dispatch_event(make(text));
    }
}

fn with_char(mut event: KeyEvent) -> KeyEvent {
    if event.utf8.is_none() {
        event.utf8 = event.keysym.key_char().filter(|c| !c.is_control()).map(String::from);
    }
    event
}

fn key_text(event: &KeyEvent) -> Option<SharedString> {
    let special = match event.keysym {
        Keysym::F2 => Some(Key::F2),
        Keysym::F10 => Some(Key::F10),
        Keysym::Menu => Some(Key::Menu),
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
        input_method::bind_seat(&seat);
        idle::bind_seat(&seat);
    }
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, capability: Capability) {
        clipboard::bind_seat(&seat, qh);
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            let handle = self.loop_handle.clone();
            if let Ok(kb) = self.seat_state.get_keyboard_with_repeat(
                qh,
                &seat,
                None,
                handle,
                Box::new(|shell: &mut Shell, _, event| shell.key(&event, |text| WindowEvent::KeyPressRepeated { text })),
            ) {
                self.keyboard = Some((seat.clone(), kb));
            }
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            let surface = self.compositor.create_surface(qh);
            let (name, size) = cursor::theme_spec();
            if let Ok(ptr) = self.seat_state.get_pointer_with_theme::<Shell, ()>(qh, &seat, self.shm.wl_shm(), surface, ThemeSpec::Named { name: &name, size })
            {
                self.relative_pointer = self.relative.get_relative_pointer(ptr.pointer(), qh).ok();
                self.pointer = Some((seat, ptr));
            }
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard
            && let Some((_, k)) = self.keyboard.take_if(|(owner, _)| *owner == seat)
        {
            if k.version() >= 3 {
                k.release();
            }
            self.drop_keyboard_focus();
        }
        if capability == Capability::Pointer && self.pointer.take_if(|(owner, _)| *owner == seat).is_some() {
            if let Some(relative) = self.relative_pointer.take() {
                relative.destroy();
            }
            self.pointer_focus = None;
            for s in self.surfaces.iter().filter(|s| s.mapped.is_some()) {
                s.adapter.window.dispatch_event(WindowEvent::PointerExited);
            }
        }
    }
    fn remove_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        let replacement = self.seat_state.seats().find(|s| s != &seat);
        clipboard::on_seat_removed(&seat, replacement.as_ref(), qh);
        input_method::on_seat_removed(&seat, replacement.as_ref());
        idle::on_seat_removed(&seat, replacement.as_ref());
    }
}

impl KeyboardHandler for Shell {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, surface: &WlSurface, serial: u32, _: &[u32], _: &[Keysym]) {
        self.serial = serial;
        self.keyboard_focus = Some(surface.clone());
        if let Some(window) = self.window_for(surface) {
            window.window.dispatch_event(WindowEvent::WindowActiveChanged(true));
        }
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &WlSurface, _: u32) {
        self.drop_keyboard_focus();
    }
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, serial: u32, event: KeyEvent) {
        self.serial = serial;
        self.key(&event, |text| WindowEvent::KeyPressed { text });
    }
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.key(&with_char(event), |text| WindowEvent::KeyPressRepeated { text });
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, serial: u32, event: KeyEvent) {
        self.serial = serial;
        self.key(&with_char(event), |text| WindowEvent::KeyReleased { text });
    }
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
            match event.kind {
                PointerEventKind::Enter { .. } => self.pointer_focus = Some((event.surface.clone(), None)),
                PointerEventKind::Leave { .. } => _ = self.pointer_focus.take_if(|(on, _)| *on == event.surface),
                PointerEventKind::Press { serial, .. } | PointerEventKind::Release { serial, .. } => self.serial = serial,
                _ => {}
            }
            // The mouse's Back button, by either of its codes.
            if let PointerEventKind::Press { button: 0x113 | 0x116, .. } = event.kind {
                listeners::emit_back();
                continue;
            }
            if let Some(dim) = &self.dim
                && dim.layer.wl_surface() == &event.surface
            {
                if let PointerEventKind::Press { .. } = event.kind {
                    listeners::emit_dim_clicked();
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
            match slint_event {
                WindowEvent::PointerPressed { position, .. } => follow::pressed(position),
                WindowEvent::PointerMoved { position } => follow::seen(position),
                _ => {}
            }
            // Before what was clicked acts: it may open a window, which then has the keyboard.
            if matches!(slint_event, WindowEvent::PointerReleased { .. }) {
                listeners::emit_clicked(&window.window);
            }
            window.window.dispatch_event(slint_event);
        }
        self.apply_cursor();
    }
}

impl RelativePointerHandler for Shell {
    fn relative_pointer_motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &ZwpRelativePointerV1,
        _: &wl_pointer::WlPointer,
        went: RelativeMotionEvent,
    ) {
        follow::travel(|(x, y)| event_loop::on_outputs((x + went.delta.0, y + went.delta.1)));
    }
}
