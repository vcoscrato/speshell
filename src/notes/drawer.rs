//! One right-anchored surface. Keep the editor alive between visits, and only
//! keep a caret and scroll offsets for each of the other open files.
use std::{
    cell::{OnceCell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::{
    NoteMatch, NotePosition, NotesWindow, bar,
    core::{behind, compositor, launch, settings, windows},
    platform,
};

const GAP: i32 = 8;

thread_local! {
    static WINDOW: OnceCell<NotesWindow> = const { OnceCell::new() };
    static POSITIONS: RefCell<HashMap<String, NotePosition>> = RefCell::default();
    static TABS: Rc<VecModel<SharedString>> = Rc::new(VecModel::default());
}

fn window() -> Option<NotesWindow> {
    WINDOW.with(|w| w.get().map(ComponentHandle::clone_strong))
}

fn make() -> NotesWindow {
    let w = platform::with_spec(
        platform::LayerSpec {
            namespace: "speshell-notes".into(),
            layer: Layer::Overlay,
            anchor: Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM,
            exclusive_zone: -1,
            ..Default::default()
        },
        || NotesWindow::new().expect("notes drawer"),
    );
    windows::add("notes", windows::Win::Notes(w.clone_strong()));
    crate::slint_set!(w,
        set_tabs => ModelRc::from(TABS.with(Rc::clone)),
        on_dismiss => close,
        on_escape => || {
            close();
            bar::panels::left_alone();
        },
        on_exited => || {
            if let Some(w) = window().filter(|w| !w.get_entered()) { let _ = w.hide(); }
        },
        on_select => |name| { super::select_note(&name); },
        on_create => || { super::create_note(""); },
        on_rename => |name| super::rename(&name).err().unwrap_or_default().into(),
        on_delete => |name| { super::delete_note(&name); },
        on_undo_delete => || { super::undo_delete(); },
        on_edited => super::set_text,
        on_remember_preview => |preview| super::with(|st| {
            if preview {
                st.previews.insert(st.current.clone());
            } else {
                st.previews.remove(&st.current);
            }
            st.save_previews();
        }),
        on_preview => || super::with(|st| ModelRc::new(VecModel::from(super::markdown::render_blocks(&st.text)))),
        on_filter => |query| {
            let query = query.trim().to_lowercase();
            super::with(|st| ModelRc::new(st.tabs.iter().filter(|n| n.to_lowercase().contains(&query)).map(SharedString::from).collect::<VecModel<_>>()))
        },
        on_find => |query| super::with(|st| ModelRc::new(VecModel::from(matches(&st.text, &query)))),
        on_copy_current => || super::with(|st| crate::clipboard::copy_text(&st.text)),
        on_indent => || {
            if let Some(w) = window() {
                platform::clipboard::paste_local("    ", || w.invoke_paste());
            }
        },
        on_open_link => |url| {
            if !url.is_empty() {
                close();
                launch::open(&url);
            }
        },
    );
    w
}

// Slint selects UTF-8 byte ranges. Lowercasing a character can change its
// encoded length, so the offsets must always come from the original text.
fn matches(text: &str, query: &str) -> Vec<NoteMatch> {
    let query = query.to_lowercase();
    let mut hits = Vec::new();
    let mut end = 0;
    if query.is_empty() {
        return hits;
    }
    for (start, _) in text.char_indices() {
        if start < end {
            continue;
        }
        let mut wanted = query.chars();
        for (offset, c) in text[start..].char_indices() {
            if !c.to_lowercase().all(|ch| Some(ch) == wanted.next()) {
                break;
            }
            if wanted.as_str().is_empty() {
                end = start + offset + c.len_utf8();
                hits.push(NoteMatch { start: start as i32, end: end as i32 });
                break;
            }
        }
    }
    hits
}

pub(super) fn write_at(byte: usize) {
    if let Some(w) = window() {
        w.invoke_write_at(byte as i32);
    }
}

pub(super) fn dirty(value: bool) {
    if let Some(w) = window() {
        w.set_dirty(value);
    }
}

pub(super) fn update(reload: bool) {
    let Some(w) = window() else { return };
    let old = w.get_current();
    let position = w.invoke_position();
    let (text, saved, listed) = super::with(|st| {
        let saved = POSITIONS.with_borrow_mut(|positions| {
            if reload && old != st.current.as_str() && st.has(&old) {
                positions.insert(old.to_string(), position.clone());
            }
            positions.retain(|name, _| st.has(name));
            positions.remove(&st.current)
        });
        let tabs: Vec<_> = st.tabs.iter().map(SharedString::from).collect();
        let listed = TABS.with(|m| !m.iter().eq(tabs.iter().cloned()));
        TABS.with(|m| crate::components::sync_rows(m, tabs));
        crate::slint_set!(w,
            set_loaded => st.phase == super::Phase::Ready, set_dirty => st.dirty(),
            set_current => st.current.as_str().into(), set_error => st.error.as_str().into(),
            set_pending_delete => st.pending_delete.as_ref().map_or("", |d| &d.name).into(),
            set_index => st.tabs.iter().position(|n| *n == st.current).unwrap_or(0) as i32,
        );
        (reload.then(|| (st.text.clone(), st.phase == super::Phase::Ready && st.previews.contains(&st.current))), saved, listed)
    });
    // The events show which have a note.
    if listed {
        crate::clock::publish();
    }
    if let Some((text, preview)) = text {
        let pos = if old == w.get_current() { position } else { saved.unwrap_or(NotePosition { caret: i32::MAX, ..Default::default() }) };
        w.invoke_load(text, pos, preview);
    }
}

fn width(screen: i32, percent: i64) -> i32 {
    ((screen * percent as i32 + 50) / 100).max(320).min((screen - GAP * 2).max(1))
}

fn place(w: &NotesWindow) {
    let screen = w.get_screen().to_string();
    let (sw, sh) = platform::screen_size(Some(&screen));
    let width = width(sw, settings::get().notes.width);
    let (top, bottom) = if bar::at_top() { (bar::reach() + GAP, GAP) } else { (GAP, bar::reach() + GAP) };
    let room = w.global::<crate::Shadow>().get_room() as i32;
    w.set_screen_x((sw - GAP - width - room) as f32);
    w.set_screen_y((top - room) as f32);
    let output = (!screen.is_empty()).then_some(screen);
    // Catch outside clicks without darkening the application behind the editor.
    behind::put("notes", Some([0.0; 4]), output.clone(), Some((sw - width - GAP, top, width, sh - top - bottom)));
    let keyboard = if behind::is_last("notes") { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None };
    platform::update_spec(w.window(), |s| {
        s.output = output;
        s.size = (width as u32, 0);
        s.margin = (top, GAP, bottom, 0);
        s.room = (room, room, room, room);
        s.keyboard = keyboard;
        s.input = true;
    });
}

pub(crate) fn placed() -> Option<(String, (f32, f32))> {
    let w = window().filter(|w| w.get_entered())?;
    Some((w.get_screen().to_string(), (w.get_screen_x(), w.get_screen_y())))
}

pub(crate) fn shown() -> bool {
    window().is_some_and(|w| w.get_entered())
}

pub(crate) fn open(screen: &str, name: &str) {
    if crate::lock::engaged() {
        return;
    }
    if !bar::panels::dashboard_on(screen) {
        bar::panels::close();
    }
    crate::launcher::close();
    super::ensure_loaded();
    if !name.is_empty() {
        super::select_note(name);
    }
    let w = window().unwrap_or_else(|| {
        let w = WINDOW.with(|slot| slot.get_or_init(make).clone_strong());
        update(true);
        w
    });
    w.set_screen(if screen.is_empty() { compositor::focused_output().into() } else { screen.into() });
    place(&w);
    let _ = w.show();
    w.invoke_enter();
    bar::panels::follow();
    come_forward();
}

/// Clicked or asked for again, they have the keyboard, and the dashboard no longer.
fn come_forward() {
    if behind::raise("notes") {
        follow();
        bar::panels::follow();
    }
}

/// The bar, the dashboard or the screens changed: it takes its place again.
pub(crate) fn follow() {
    if let Some(w) = window().filter(|w| w.get_entered()) {
        place(&w);
    }
}

pub(crate) fn close() {
    let Some(w) = window().filter(|w| w.get_entered()) else { return };
    if !super::flush() {
        crate::notifications::toast("Note not saved", "Your edits are still in Notes. Reopen it to retry or copy the text.", &[], None);
    }
    bar::tooltip::hide_for(w.window());
    behind::remove("notes");
    // Give the keyboard back immediately, even while sliding out.
    platform::update_spec(w.window(), |s| {
        s.keyboard = KeyboardInteractivity::None;
        s.input = false;
    });
    w.invoke_leave();
    bar::panels::follow();
}

pub(super) fn start() {
    platform::on_dim_clicked(close);
    platform::on_clicked(|clicked| {
        if window().is_some_and(|w| std::ptr::eq(w.window(), clicked)) {
            come_forward();
        }
    });
    platform::on_closed(|closed| {
        if window().is_some_and(|w| std::ptr::eq(w.window(), closed)) {
            close();
        }
    });
    platform::on_outputs_changed(follow);
    settings::on_change(|_| follow());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_fits_small_outputs_and_preserves_margins() {
        assert_eq!(width(1920, 20), 384);
        assert_eq!(width(1280, 20), 320);
        assert_eq!(width(2560, 30), 768);
        assert_eq!(width(300, 20), 284);
        assert_eq!(width(960, 100), 944);
    }

    #[test]
    fn find_uses_original_byte_offsets() {
        let text = "🍃 OLÁ Olá Kiwi";
        let words = |q| matches(text, q).into_iter().map(|m| &text[m.start as usize..m.end as usize]).collect::<Vec<_>>();
        assert_eq!(words("olá"), ["OLÁ", "Olá"]);
        assert_eq!(words("kiwi"), ["Kiwi"]);
        assert!(words("").is_empty());
        assert_eq!(matches("aaa", "aa").len(), 1);
    }
}
