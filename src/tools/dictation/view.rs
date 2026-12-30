//! Floating dictation editor, keyboard focus and persisted placement.
use std::{fs, time::Duration};

use serde_json::Value;
use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::bar;
use crate::core::{Listeners, files, paths, settings, windows};
use crate::platform::{self, Follow, LayerSpec, with_spec};
use crate::{DictationState, DictationWindow};

use super::{LISTENERS, Phase, cancel, copy_text, stop, type_out, with};

const CARD_WIDTH: i32 = 400;
const DOCK_SNAP: u32 = 24;
const SPACING_SMALL: i32 = 8;

#[derive(Default)]
pub(super) struct View {
    window: Option<DictationWindow>,
    spot: Option<(i32, i32)>,
    /// Where the card was when the drag under way began.
    drag: Option<((i32, i32), Follow)>,
    last_status: Option<(Phase, crate::SpeechModel)>,
}

fn load_spot() -> Option<(i32, i32)> {
    let v: Value = serde_json::from_str(&fs::read_to_string(paths::data_dir().join("dictation.json")).ok()?).ok()?;
    Some((v["right"].as_f64()?.round() as i32, v["top"].as_f64()?.round() as i32))
}

fn save_spot(spot: Option<(i32, i32)>) {
    let path = paths::data_dir().join("dictation.json");
    let json = spot.map_or_else(|| "{}".into(), |(r, t)| serde_json::json!({ "right": r, "top": t }).to_string());
    if let Err(e) = files::write_atomic(&path, json) {
        eprintln!("speshell: could not save {}: {e}", path.display());
    }
}

/// `spot` kept on screen: within what the bar leaves of it, less the card, `height` tall.
fn on_screen((right, top): (i32, i32), screen: &str, height: i32) -> (i32, i32) {
    let (sw, sh) = platform::screen_size((!screen.is_empty()).then_some(screen));
    let left_by_bar = sh - bar::keeps();
    (right.clamp(0, (sw - CARD_WIDTH).max(0)), top.clamp(0, (left_by_bar - height).max(0)))
}

/// Where the card docks: by the bar, under its right end.
fn dock(screen: &str, height: i32) -> (i32, i32) {
    let (sw, _) = platform::screen_size((!screen.is_empty()).then_some(screen));
    let right = ((sw as f32) * (100 - bar::width()) as f32 / 200.0).round() as i32;
    let (right, lowest) = on_screen((right.max(SPACING_SMALL), i32::MAX), screen, height);
    (right, if bar::at_top() { SPACING_SMALL } else { (lowest - SPACING_SMALL).max(0) })
}

fn window() -> Option<DictationWindow> {
    with(|s| s.view.window.as_ref().map(ComponentHandle::clone_strong))
}

/// The card's height, which grows with its text.
fn card_height() -> i32 {
    window().map_or(0, |w| w.get_card_height().ceil() as i32)
}

fn layer_spec_for(screen: &str, spot: Option<(i32, i32)>) -> LayerSpec {
    let height = card_height();
    let (right, top) = spot.map_or_else(|| dock(screen, height), |spot| on_screen(spot, screen, height));
    // Docked at the bottom, the card grows up from the bar.
    let (anchor, margin) = if spot.is_none() && !bar::at_top() {
        (Anchor::BOTTOM | Anchor::RIGHT, (0, right, SPACING_SMALL, 0))
    } else {
        (Anchor::TOP | Anchor::RIGHT, (top, right, 0, 0))
    };
    LayerSpec {
        namespace: "speshell-dictation".into(),
        layer: Layer::Overlay,
        anchor,
        margin,
        output: (!screen.is_empty()).then_some(screen.to_string()),
        ..Default::default()
    }
}

fn move_window() {
    if let Some(w) = window() {
        let (screen, spot) = with(|s| (s.output.clone(), s.view.spot));
        let spec = layer_spec_for(&screen, spot);
        platform::update_spec(w.window(), |s| (s.anchor, s.margin) = (spec.anchor, spec.margin));
    }
}

fn sync_window() {
    let (phase, editing, screen, spot) = with(|s| (s.shown.phase, s.shown.editing, s.output.clone(), s.view.spot));
    // It stays until the text is typed: as it goes, a window under the pointer can take the focus from the field.
    if phase == Phase::Idle {
        drag_end();
        if let Some(w) = window() {
            w.set_shown(false);
            platform::update_spec(w.window(), |spec| spec.keyboard = KeyboardInteractivity::None);
            let _ = w.hide();
        }
        return;
    }
    let spec = layer_spec_for(&screen, spot);
    // Only a text ready to edit is typed in.
    let keyboard = if editing { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None };
    let w = window().unwrap_or_else(|| {
        let made = with_spec(spec.clone(), || DictationWindow::new().expect("dictation window"));
        let room = made.global::<crate::Shadow>().get_room() as i32;
        platform::update_spec(made.window(), |s| s.room = (room, room, room, room));
        made.on_resized(move_window);
        windows::add("dictation", windows::Win::Dictation(made.clone_strong()));
        with(|s| s.view.window = Some(made.clone_strong()));
        made
    });
    platform::update_spec(w.window(), |s| (s.anchor, s.margin, s.keyboard, s.output) = (spec.anchor, spec.margin, keyboard, spec.output));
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
        let key = (s.shown.phase, s.shown.model);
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
    let (Some(w), height) = (window(), card_height()) else { return };
    let (from, screen) = with(|s| (s.view.spot.map_or_else(|| dock(&s.output, height), |spot| on_screen(spot, &s.output, height)), s.output.clone()));
    let (sw, _) = platform::screen_size((!screen.is_empty()).then_some(&screen));
    let corner = (sw - from.0 - CARD_WIDTH, from.1 + if bar::at_top() { bar::keeps() } else { 0 });
    let follow = platform::follow_pointer(w.window(), corner, drag_move);
    with(|s| s.view.drag = follow.map(|follow| (from, follow)));
}

/// Takes the card along with the pointer, as far as the screen goes, and says how far that was.
fn drag_move((dx, dy): (i32, i32)) -> (i32, i32) {
    let height = card_height();
    let Some(((right, top), next, moved)) = with(|s| {
        let from = s.view.drag.as_ref()?.0;
        let next = on_screen((from.0 - dx, from.1 + dy), &s.output, height);
        Some((from, next, s.view.spot.replace(next) != Some(next)))
    }) else {
        return (0, 0);
    };
    if moved {
        move_window();
    }
    (right - next.0, next.1 - top)
}

fn drag_end() {
    let height = card_height();
    let Some(spot) = with(|s| {
        let (start, _) = s.view.drag.take()?;
        let (r, t) = s.view.spot.unwrap_or(start);
        let (dock_r, dock_t) = dock(&s.output, height);
        let near = r.abs_diff(dock_r) < DOCK_SNAP && t.abs_diff(dock_t) < DOCK_SNAP;
        s.view.spot = (!near).then_some((r, t));
        Some(s.view.spot)
    }) else {
        return;
    };
    save_spot(spot);
    move_window();
}

pub(super) fn start() {
    with(|s| s.view.spot = load_spot());
    // The bar it docks to can move, or go.
    settings::on_change(|_| move_window());
    windows::publish("dictation.actions", |w| {
        crate::slint_set!(w.global::<crate::Dictation>(),
            on_stop => stop, on_cancel => cancel, on_copy => copy_text, on_type_out => type_out,
            on_set_text => |t| with(|s| if s.shown.phase == Phase::Ready { s.text = t; }),
            on_set_editing => |ed| if with(|s| { let n = ed && s.shown.phase == Phase::Ready; std::mem::replace(&mut s.shown.editing, n) != n }) { publish(); },
            on_drag_start => drag_start, on_drag_end => drag_end,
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
