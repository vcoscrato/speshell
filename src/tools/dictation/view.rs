//! Floating dictation editor, keyboard focus and persisted placement.
use std::{fs, time::Duration};

use serde_json::Value;
use slint::{ComponentHandle, SharedString};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::DictationWindow;
use crate::core::{Listeners, files, launch, paths, settings, windows};
use crate::platform::{self, LayerSpec, with_spec};

use super::{LISTENERS, Phase, ServerState, cancel, copy_text, keep_text, stop, type_now, type_out, with};

const CARD_WIDTH: i32 = 400;
const DOCK_SNAP: u32 = 24;
const SPACING_SMALL: i32 = 8;

#[derive(Default)]
pub(super) struct View {
    window: Option<DictationWindow>,
    spot: Option<(i32, i32)>,
    drag_start: Option<(i32, i32)>,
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

fn dock_coords(screen: &str) -> (i32, i32, bool) {
    let (sw, sh) = platform::screen_size((!screen.is_empty()).then_some(screen));
    let bar = &settings::get().bar;
    let dock_right = ((sw as f32) * (100 - bar.width) as f32 / 200.0).round().max(SPACING_SMALL as f32) as i32;
    let top = bar.position != settings::BarPosition::Bottom;
    let dock_top = if top { SPACING_SMALL } else { (sh - bar.height as i32 - 200 - SPACING_SMALL).max(SPACING_SMALL) };
    (dock_right, dock_top, top)
}

fn layer_spec_for(screen: &str, spot: Option<(i32, i32)>, keyboard: KeyboardInteractivity) -> LayerSpec {
    let (sw, sh) = platform::screen_size((!screen.is_empty()).then_some(screen));
    let (dock_right, _, bar_at_top) = dock_coords(screen);
    let (anchor, margin) = match spot {
        Some((r, t)) => (Anchor::TOP | Anchor::RIGHT, (t.clamp(0, (sh - 120).max(0)), r.clamp(0, (sw - CARD_WIDTH).max(0)), 0, 0)),
        None if bar_at_top => (Anchor::TOP | Anchor::RIGHT, (SPACING_SMALL, dock_right, 0, 0)),
        None => (Anchor::BOTTOM | Anchor::RIGHT, (0, dock_right, SPACING_SMALL, 0)),
    };
    LayerSpec {
        namespace: "speshell-dictation".into(),
        layer: Layer::Overlay,
        anchor,
        margin,
        keyboard,
        output: (!screen.is_empty()).then_some(screen.to_string()),
        ..Default::default()
    }
}

fn wanted_keyboard(phase: Phase, editing: bool) -> KeyboardInteractivity {
    if phase == Phase::Releasing || (phase == Phase::Ready && editing) { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None }
}

fn move_window() {
    let (window, screen, spot) = with(|s| (s.view.window.as_ref().map(ComponentHandle::clone_strong), s.output.clone(), s.view.spot));
    if let Some(w) = window {
        let spec = layer_spec_for(&screen, spot, KeyboardInteractivity::None);
        platform::update_spec(w.window(), |s| (s.anchor, s.margin) = (spec.anchor, spec.margin));
    }
}

fn sync_window() {
    let (phase, editing, screen, spot, kb, cur) = with(|s| {
        (s.phase, s.editing, s.output.clone(), s.view.spot, wanted_keyboard(s.phase, s.editing), s.view.window.as_ref().map(ComponentHandle::clone_strong))
    });
    if !phase.wanted() {
        if let Some(w) = cur {
            w.set_shown(false);
            platform::update_spec(w.window(), |spec| spec.keyboard = KeyboardInteractivity::None);
            let _ = w.hide();
        }
        return;
    }
    let spec = layer_spec_for(&screen, spot, kb);
    let w = cur.unwrap_or_else(|| {
        let made = with_spec(spec.clone(), || DictationWindow::new().expect("dictation window"));
        windows::add("dictation", windows::Win::Dictation(made.clone_strong()));
        with(|s| s.view.window = Some(made.clone_strong()));
        made
    });
    platform::update_spec(w.window(), |s| (s.anchor, s.margin, s.keyboard, s.output) = (spec.anchor, spec.margin, spec.keyboard, spec.output));
    if !w.window().is_visible() {
        w.set_shown(false);
        let _ = w.show();
        slint::Timer::single_shot(Duration::from_millis(25), || {
            if let Some(w) = with(|s| s.phase.wanted().then(|| s.view.window.as_ref().map(ComponentHandle::clone_strong)).flatten()) {
                w.set_shown(true);
            }
        });
    } else {
        w.set_shown(true);
    }
    if phase == Phase::Releasing {
        w.invoke_focus_key_catcher();
    } else if editing {
        w.invoke_focus_editor();
    }
}

pub(super) fn publish() {
    let (phase, prep, prog, settled, pending, text, level, editing, epoch) = with(|s| {
        let live = matches!(s.phase, Phase::Listening | Phase::Finishing);
        let (prep, prog) = match (live, &s.server.state) {
            (true, ServerState::Downloading(p)) => ("downloading", *p),
            (true, ServerState::Starting) => ("loading", 0.0),
            _ => ("", 0.0),
        };
        let has_text = matches!(s.phase, Phase::Ready | Phase::Releasing | Phase::Typing);
        (
            s.phase.as_str(),
            prep,
            prog,
            SharedString::from(if live { s.settled.as_str() } else { "" }),
            SharedString::from(if live { s.pending.as_str() } else { "" }),
            SharedString::from(if has_text { s.text.as_str() } else { "" }),
            if s.phase == Phase::Listening { s.level } else { 0.0 },
            s.phase == Phase::Ready && s.editing,
            s.edit_epoch,
        )
    });
    let can_copy = platform::data_control_supported() || launch::has_command("wl-copy");
    windows::publish("dictation.state", move |w| {
        crate::slint_set!(w.global::<crate::Dictation>(),
            set_phase => phase.into(), set_preparing => prep.into(), set_download_progress => prog,
            set_settled => settled.clone(), set_pending => pending.clone(), set_text => text.clone(),
            set_level => level, set_editing => editing, set_edit_epoch => epoch, set_can_copy => can_copy,
        );
    });
    sync_window();
    LISTENERS.with(Listeners::notify);
}

pub(super) fn publish_level(level: f32) {
    if let Some(w) = with(|s| {
        (s.phase == Phase::Listening && (s.level - level).abs() >= 0.005).then(|| {
            s.level = level;
            s.view.window.as_ref().map(ComponentHandle::clone_strong)
        })
    })
    .flatten()
    {
        w.global::<crate::Dictation>().set_level(level);
    }
}

fn drag_start() {
    with(|s| {
        let (right, top, _) = dock_coords(&s.output);
        s.view.drag_start = Some(s.view.spot.unwrap_or((right, top)));
    });
}

fn drag_move(dx: f32, dy: f32) {
    if with(|s| {
        let Some((right, top)) = s.view.drag_start else { return false };
        let (w, h) = platform::screen_size((!s.output.is_empty()).then_some(s.output.as_str()));
        let next = ((right - dx.round() as i32).clamp(0, (w - CARD_WIDTH).max(0)), (top + dy.round() as i32).clamp(0, (h - 120).max(0)));
        s.view.spot.replace(next) != Some(next)
    }) {
        move_window();
    }
}

fn drag_end() {
    let Some(spot) = with(|s| {
        let start = s.view.drag_start.take()?;
        let (r, t) = s.view.spot.unwrap_or(start);
        let (dock_r, dock_t, _) = dock_coords(&s.output);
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
    windows::publish("dictation.actions", |w| {
        crate::slint_set!(w.global::<crate::Dictation>(),
            on_stop => stop, on_cancel => cancel, on_copy => copy_text, on_type_out => type_out, on_keep_text => keep_text,
            on_set_text => |t| with(|s| if s.phase == Phase::Ready { s.text = t.into(); }),
            on_set_editing => |ed| if with(|s| { let n = ed && s.phase == Phase::Ready; std::mem::replace(&mut s.editing, n) != n }) { publish(); },
            on_keys_down => || with(|s| if s.phase == Phase::Releasing { s.quiet_timer.stop(); }),
            on_keys_up => || if with(|s| s.phase == Phase::Releasing) { type_now(); },
            on_drag_start => drag_start,
            on_drag_move => drag_move, on_drag_end => drag_end,
        );
    });
    publish();
    platform::on_closed(|closed| {
        if with(|s| s.view.window.as_ref().is_some_and(|w| std::ptr::eq(w.window(), closed)) && s.phase.wanted()) {
            with(|s| s.output.clear());
            sync_window();
        }
    });
}
