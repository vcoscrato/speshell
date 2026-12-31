//! Floating dictation editor, keyboard focus and placement.
use std::{rc::Rc, time::Duration};

use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{KeyboardInteractivity, Layer};

use crate::bar::floating::{Dock, Floating, Here};
use crate::core::{Listeners, settings, windows};
use crate::platform::{self, LayerSpec, with_spec};
use crate::{DictationState, DictationWindow};

use super::{LISTENERS, Phase, cancel, copy_text, stop, type_out, with};

const CARD_WIDTH: i32 = 400;

thread_local! {
    static CARD: Rc<Floating> = Floating::new("dictation", Dock::End, here, move_window);
}

#[derive(Default)]
pub(super) struct View {
    window: Option<DictationWindow>,
    last_status: Option<(Phase, bool)>,
}

fn window() -> Option<DictationWindow> {
    with(|s| s.view.window.as_ref().map(ComponentHandle::clone_strong))
}

/// The card's screen and size, whose height grows with its text.
fn here() -> Here {
    (with(|s| s.output.clone()), (CARD_WIDTH, window().map_or(0, |w| w.get_card_height().ceil() as i32)))
}

fn move_window() {
    if let Some(w) = window() {
        let place = CARD.with(|card| card.place());
        platform::update_spec(w.window(), |s| (s.anchor, s.margin) = place);
    }
}

fn sync_window() {
    let (phase, editing, screen) = with(|s| (s.shown.phase, s.shown.editing, s.output.clone()));
    // It stays until the text is typed: as it goes, a window under the pointer can take the focus from the field.
    if phase == Phase::Idle {
        CARD.with(|card| card.let_go());
        if let Some(w) = window() {
            w.set_shown(false);
            platform::update_spec(w.window(), |spec| spec.keyboard = KeyboardInteractivity::None);
            let _ = w.hide();
        }
        return;
    }
    // Only a text ready to edit is typed in.
    let keyboard = if editing { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None };
    let w = window().unwrap_or_else(|| {
        let spec = LayerSpec { namespace: "speshell-dictation".into(), layer: Layer::Overlay, ..Default::default() };
        let made = with_spec(spec, || DictationWindow::new().expect("dictation window"));
        let room = made.global::<crate::Shadow>().get_room() as i32;
        platform::update_spec(made.window(), |s| s.room = (room, room, room, room));
        made.on_resized(move_window);
        windows::add("dictation", windows::Win::Dictation(made.clone_strong()));
        with(|s| s.view.window = Some(made.clone_strong()));
        made
    });
    let ((anchor, margin), output) = (CARD.with(|card| card.place()), (!screen.is_empty()).then_some(screen));
    platform::update_spec(w.window(), |s| (s.anchor, s.margin, s.keyboard, s.output) = (anchor, margin, keyboard, output));
    if !w.window().is_visible() {
        w.set_shown(false);
        let _ = w.show();
        slint::Timer::single_shot(Duration::from_millis(25), || {
            if let Some(w) = window().filter(|_| with(|s| s.shown.phase != Phase::Idle)) {
                w.set_shown(true);
            }
        });
    } else {
        w.set_shown(true);
    }
    if editing {
        w.invoke_focus_editor();
    }
}

pub(super) fn publish() {
    let (state, text, changed) = with(|s| {
        let key = (s.shown.phase, s.shown.downloading);
        (DictationState { can_copy: crate::clipboard::available(), ..s.shown.clone() }, s.text.clone(), s.view.last_status.replace(key) != Some(key))
    });
    // Both at once: Hyprland can leave the card at the size it has between two changes.
    windows::publish("dictation", move |w| crate::slint_set!(w.global::<crate::Dictation>(), set_text => text.clone(), set_state => state.clone()));
    sync_window();
    if changed {
        LISTENERS.with(Listeners::notify);
    }
}

pub(super) fn publish_level(level: f32) {
    if let Some(w) = with(|s| {
        (s.shown.phase == Phase::Listening && (s.level - level).abs() >= 0.005).then(|| {
            s.level = level;
        })
    })
    .and_then(|()| window())
    {
        w.global::<crate::Dictation>().set_level(level);
    }
}

fn drag_start() {
    if let Some(w) = window() {
        CARD.with(|card| card.hold(w.window()));
    }
}

pub(super) fn start() {
    // The bar it docks to can move, or go.
    settings::on_change(|_| move_window());
    windows::publish("dictation.actions", |w| {
        crate::slint_set!(w.global::<crate::Dictation>(),
            on_stop => stop, on_cancel => cancel, on_copy => copy_text, on_type_out => type_out,
            on_set_text => |t| with(|s| if s.shown.phase == Phase::Ready { s.text = t; }),
            on_set_editing => |ed| if with(|s| { let n = ed && s.shown.phase == Phase::Ready; std::mem::replace(&mut s.shown.editing, n) != n }) { publish(); },
            on_drag_start => drag_start, on_drag_end => || CARD.with(|card| card.let_go()),
        );
    });
    publish();
    platform::on_closed(|closed| {
        if with(|s| s.view.window.as_ref().is_some_and(|w| std::ptr::eq(w.window(), closed)) && s.shown.phase != Phase::Idle) {
            with(|s| s.output.clear());
            sync_window();
        }
    });
}
