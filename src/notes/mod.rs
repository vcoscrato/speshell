//! Markdown notes as `.txt` files under `<dataDir>/notes`: tabs, in-place Markdown/TeX
//! preview & editor, 700 ms atomic autosave, 5 s trash-backed delete Undo, external edit
//! tracking via inotify, and flush on exit.

mod markdown;

use std::{cell::RefCell, fs, os::unix::fs::PermissionsExt, path::PathBuf, rc::Rc, time::Duration};

use slint::{ModelRc, SharedString, VecModel};

use crate::NoteBlock;
use crate::bar::panels;
use crate::core::{files, ipc, launch, paths, watch, windows};
use crate::platform;

const SAVE_DELAY: Duration = Duration::from_millis(700);
const UNDO_DELAY: Duration = Duration::from_secs(5);
const MAX_NAME_CHARS: usize = 60;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Ready,
    Unreadable,
}

#[derive(Default)]
struct State {
    phase: Phase,
    tabs: Vec<String>,
    current: String,
    text: String,
    saved_text: String,
    error: String,
    pending_delete: Option<(String, usize)>,
    edit_epoch: i32,
    open_epoch: i32,
    save_timer: slint::Timer,
    undo_timer: slint::Timer,
}

impl State {
    fn dirty(&self) -> bool {
        self.text != self.saved_text
    }
    fn management_enabled(&self) -> bool {
        matches!(self.phase, Phase::Ready | Phase::Unreadable)
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static TABS: Rc<VecModel<SharedString>> = Rc::new(VecModel::default());
    static BLOCKS: Rc<VecModel<NoteBlock>> = Rc::new(VecModel::default());
}

fn notes_dir() -> PathBuf {
    paths::data_dir().join("notes")
}
fn trash_dir() -> PathBuf {
    notes_dir().join(".trash")
}
fn note_path(name: &str) -> PathBuf {
    notes_dir().join(format!("{name}.txt"))
}
fn trash_path(name: &str) -> PathBuf {
    trash_dir().join(format!("{name}.txt"))
}

fn truncate_chars(s: &str, max: usize) -> &str {
    s.char_indices().nth(max).map_or(s, |(i, _)| &s[..i])
}

fn unique_note_name(raw: &str, existing: &[String], pending: Option<&str>) -> String {
    let cleaned: String = raw.chars().map(|c| if c.is_control() || c == '/' { '_' } else { c }).collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let base = truncate_chars(&collapsed, MAX_NAME_CHARS).trim();
    let base = if base.is_empty() || base == "." || base == ".." { "Note" } else { base };
    let taken = |c: &str| existing.iter().any(|n| n == c) || pending == Some(c);
    if !taken(base) {
        return base.into();
    }
    for n in 1usize.. {
        let suffix = format!(" ({n})");
        let cand = format!("{}{suffix}", truncate_chars(base, MAX_NAME_CHARS.saturating_sub(suffix.len())).trim());
        if !taken(&cand) {
            return cand;
        }
    }
    unreachable!()
}

fn list_disk() -> Vec<String> {
    let Ok(read) = fs::read_dir(notes_dir()) else { return Vec::new() };
    let mut names: Vec<String> = read
        .flatten()
        .filter_map(|e| {
            if !e.path().is_file() {
                return None;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let stem = name.strip_suffix(".txt")?;
            (!stem.is_empty()).then(|| stem.to_string())
        })
        .collect();
    names.sort_by_key(|a| a.to_lowercase());
    names.dedup();
    names
}

fn prepare_dir() -> std::io::Result<Vec<String>> {
    let (dir, trash) = (notes_dir(), trash_dir());
    fs::create_dir_all(&dir)?;
    fs::create_dir_all(&trash)?;
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    let _ = fs::set_permissions(&trash, fs::Permissions::from_mode(0o700));
    if let Ok(entries) = fs::read_dir(&trash) {
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().ends_with(".txt") && e.path().is_file() {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    let mut list = list_disk();
    if list.is_empty() {
        files::write_new(&note_path("Scratchpad"), "")?;
        list.push("Scratchpad".into());
    }
    Ok(list)
}

fn publish(update_blocks: bool) {
    let (loaded, mgmt, can_del, cur, text, err, pending, edit_ep, open_ep, tabs, blocks) = STATE.with(|s| {
        let st = s.borrow();
        (
            st.phase == Phase::Ready,
            st.management_enabled(),
            st.tabs.len() > 1 && st.management_enabled(),
            SharedString::from(st.current.as_str()),
            SharedString::from(st.text.as_str()),
            SharedString::from(st.error.as_str()),
            SharedString::from(st.pending_delete.as_ref().map_or("", |(n, _)| n.as_str())),
            st.edit_epoch,
            st.open_epoch,
            st.tabs.iter().map(|t| SharedString::from(t.as_str())).collect::<Vec<_>>(),
            update_blocks.then(|| markdown::render_blocks(&st.text)),
        )
    });
    TABS.with(|m| crate::components::sync_rows(m, tabs));
    if let Some(b) = blocks {
        BLOCKS.with(|m| m.set_vec(b));
    }
    windows::publish("notes.state", move |w| {
        let g = w.global::<crate::Notes>();
        g.set_loaded(loaded);
        g.set_management_enabled(mgmt);
        g.set_can_delete(can_del);
        g.set_current(cur.clone());
        g.set_text(text.clone());
        g.set_error(err.clone());
        g.set_pending_delete(pending.clone());
        g.set_edit_epoch(edit_ep);
        g.set_open_epoch(open_ep);
    });
}

fn load_note(name: &str, remember: bool) {
    if remember {
        let _ = files::write_atomic(&notes_dir().join(".active"), name);
    }
    let read = fs::read_to_string(note_path(name));
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.save_timer.stop();
        st.current = name.into();
        st.edit_epoch = st.edit_epoch.wrapping_add(1);
        match read {
            Ok(content) => {
                st.text = content.clone();
                st.saved_text = content;
                st.phase = Phase::Ready;
                st.error.clear();
            }
            Err(_) => {
                st.text.clear();
                st.saved_text.clear();
                st.phase = Phase::Unreadable;
                st.error = format!("Could not read {name}. Your other notes were not changed.");
            }
        }
    });
    publish(true);
}

fn ensure_loaded() {
    if STATE.with(|s| s.borrow().phase != Phase::Idle) {
        return;
    }
    match prepare_dir() {
        Ok(list) => {
            let rem = fs::read_to_string(notes_dir().join(".active")).unwrap_or_default().trim().to_string();
            let pref = if list.iter().any(|n| n == &rem) { rem.clone() } else { list[0].clone() };
            STATE.with(|s| s.borrow_mut().tabs = list);
            load_note(&pref, pref != rem);
            watch::matching(&notes_dir(), |n| n.as_encoded_bytes().ends_with(b".txt"), on_fs_change);
        }
        Err(e) => {
            STATE.with(|s| s.borrow_mut().error = format!("Could not prepare the notes directory. {e}"));
            publish(false);
        }
    }
}

fn on_fs_change() {
    let disk_list = list_disk();
    enum Act {
        None,
        Publish,
        Switch(String),
        Reload(String),
    }
    let act = STATE.with(|s| {
        let mut st = s.borrow_mut();
        if st.phase == Phase::Idle {
            return Act::None;
        }
        let tabs_diff = st.tabs != disk_list;
        st.tabs = disk_list;
        if !st.tabs.contains(&st.current) {
            if st.dirty() {
                let current = st.current.clone();
                st.tabs.push(current);
                st.error = "The active note was removed outside Speshell; your unsaved text is still open.".into();
                return Act::Publish;
            }
            if st.tabs.is_empty() {
                st.tabs.push("Scratchpad".into());
                let _ = files::write_new(&note_path("Scratchpad"), "");
            }
            return Act::Switch(st.tabs[0].clone());
        }
        if st.phase == Phase::Ready
            && let Ok(disk) = fs::read_to_string(note_path(&st.current))
        {
            if disk == st.saved_text {
                return if tabs_diff { Act::Publish } else { Act::None };
            }
            if disk == st.text {
                st.saved_text = disk;
                return if tabs_diff { Act::Publish } else { Act::None };
            }
            if st.dirty() {
                st.error = format!("{} changed outside Speshell. Your unsaved text is still open and will replace that change when saved.", st.current);
                return Act::Publish;
            }
            return Act::Reload(disk);
        }
        if tabs_diff { Act::Publish } else { Act::None }
    });
    match act {
        Act::None => {}
        Act::Publish => publish(false),
        Act::Switch(name) => load_note(&name, true),
        Act::Reload(disk) => {
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.save_timer.stop();
                st.text = disk.clone();
                st.saved_text = disk;
                st.error.clear();
                st.edit_epoch = st.edit_epoch.wrapping_add(1);
            });
            publish(true);
        }
    }
}

fn save() -> bool {
    let todo = STATE.with(|s| {
        let st = s.borrow();
        (st.phase == Phase::Ready && st.dirty()).then(|| (st.current.clone(), st.text.clone()))
    });
    let Some((name, text)) = todo else { return true };
    match files::write_atomic(&note_path(&name), &text) {
        Ok(()) => {
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                if st.current == name {
                    st.saved_text = text;
                    st.error.clear();
                }
            });
            publish(true);
            true
        }
        Err(_) => {
            STATE.with(|s| s.borrow_mut().error = format!("Could not save {name}. Your text remains open."));
            publish(false);
            false
        }
    }
}

pub fn flush() -> bool {
    STATE.with(|s| s.borrow().save_timer.stop());
    let ok = save();
    publish(true);
    ok
}

fn set_text(next: String, update_blocks: bool) {
    let changed = STATE.with(|s| {
        let mut st = s.borrow_mut();
        if st.phase != Phase::Ready || st.text == next {
            return false;
        }
        st.text = next;
        if st.dirty() {
            st.save_timer.start(slint::TimerMode::SingleShot, SAVE_DELAY, || {
                save();
            });
        } else {
            st.save_timer.stop();
        }
        true
    });
    if changed {
        publish(update_blocks);
    }
}

fn select_note(name: &str) -> bool {
    ensure_loaded();
    let ok = STATE.with(|s| {
        let st = s.borrow();
        st.management_enabled() && !name.is_empty() && (name != st.current || st.phase == Phase::Unreadable) && st.tabs.iter().any(|t| t == name)
    });
    if !ok || !flush() {
        return false;
    }
    load_note(name, true);
    true
}

fn create_note(raw: &str) -> Option<String> {
    ensure_loaded();
    if !STATE.with(|s| s.borrow().management_enabled()) || !flush() {
        return None;
    }
    let name = STATE.with(|s| {
        let st = s.borrow();
        unique_note_name(raw, &st.tabs, st.pending_delete.as_ref().map(|(n, _)| n.as_str()))
    });
    if let Err(e) = files::write_new(&note_path(&name), "") {
        STATE.with(|s| s.borrow_mut().error = format!("Could not create {name}. {e}"));
        publish(false);
        return None;
    }
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if !st.tabs.iter().any(|t| t == &name) {
            st.tabs.push(name.clone());
        }
    });
    load_note(&name, true);
    Some(name)
}

fn purge_pending() {
    if let Some((name, _)) = STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.undo_timer.stop();
        st.pending_delete.take()
    }) {
        let _ = fs::remove_file(trash_path(&name));
        publish(false);
    }
}

fn delete_note(name: &str) -> bool {
    ensure_loaded();
    let info = STATE.with(|s| {
        let st = s.borrow();
        (st.management_enabled() && st.tabs.len() > 1).then(|| st.tabs.iter().position(|t| t == name).map(|i| (i, st.current == name))).flatten()
    });
    let Some((idx, is_cur)) = info else { return false };
    if is_cur && !flush() {
        return false;
    }
    if let Some((old, _)) = STATE.with(|s| s.borrow_mut().pending_delete.take()) {
        let _ = fs::remove_file(trash_path(&old));
    }
    let _ = fs::create_dir_all(trash_dir());
    if let Err(e) = fs::rename(note_path(name), trash_path(name)) {
        STATE.with(|s| s.borrow_mut().error = format!("Could not delete {name}. {e}"));
        publish(false);
        return false;
    }
    let next = STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.tabs.retain(|t| t != name);
        st.pending_delete = Some((name.into(), idx));
        st.error.clear();
        st.undo_timer.start(slint::TimerMode::SingleShot, UNDO_DELAY, purge_pending);
        is_cur.then(|| st.tabs[idx.min(st.tabs.len() - 1)].clone())
    });
    if let Some(n) = next {
        load_note(&n, true);
    } else {
        publish(false);
    }
    true
}

fn undo_delete() -> bool {
    let Some((name, idx)) = STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.undo_timer.stop();
        st.pending_delete.take()
    }) else {
        return false;
    };
    // A new note with the same name may have appeared during the undo period.
    // Linking within the notes directory fails cleanly if the destination exists.
    if let Err(e) = fs::hard_link(trash_path(&name), note_path(&name)) {
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.pending_delete = Some((name.clone(), idx));
            st.error = format!("Could not restore {name}. {e}");
        });
        publish(false);
        return false;
    }
    let _ = fs::remove_file(trash_path(&name));
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.tabs.retain(|t| t != &name);
        let at = idx.min(st.tabs.len());
        st.tabs.insert(at, name);
        st.error.clear();
    });
    publish(false);
    true
}

fn handle_ipc(args: &str) -> String {
    let (cmd, rest) = args.trim().split_once(char::is_whitespace).map_or((args.trim(), ""), |(c, r)| (c, r.trim()));
    match cmd {
        "" | "panel" => {
            panels::toggle_on_focused("notes");
            if panels::showing() == "notes" { "open" } else { "closed" }.into()
        }
        "list" => {
            ensure_loaded();
            STATE.with(|s| {
                let st = s.borrow();
                st.tabs.iter().map(|t| if t == &st.current { format!("*{t}") } else { t.clone() }).collect::<Vec<_>>().join("\n")
            })
        }
        "get" => {
            ensure_loaded();
            if rest.is_empty() {
                STATE.with(|s| s.borrow().text.clone())
            } else if !STATE.with(|s| s.borrow().tabs.iter().any(|name| name == rest)) {
                format!("error: no such note: {rest}")
            } else {
                fs::read_to_string(note_path(rest)).unwrap_or_else(|_| format!("error: no such note: {rest}"))
            }
        }
        "set" => {
            ensure_loaded();
            if !STATE.with(|s| s.borrow().phase == Phase::Ready) {
                return "error: note is not editable".into();
            }
            set_text(rest.into(), true);
            if flush() { "ok" } else { "error: save failed" }.into()
        }
        "select" if !rest.is_empty() => if select_note(rest) { "ok" } else { "error: cannot select note" }.into(),
        "create" if !rest.is_empty() => create_note(rest).unwrap_or_else(|| "error: cannot create note".into()),
        "delete" if !rest.is_empty() => if delete_note(rest) { "ok" } else { "error: cannot delete note" }.into(),
        "undo" => if undo_delete() { "ok" } else { "error: nothing to undo" }.into(),
        _ => "notes [panel|list|get [NAME]|set TEXT|select NAME|create NAME|delete NAME|undo]".into(),
    }
}

pub fn start() {
    let (tabs, blocks) = (TABS.with(Rc::clone), BLOCKS.with(Rc::clone));
    windows::publish("notes", move |w| {
        let (tabs, blocks) = (tabs.clone(), blocks.clone());
        let g = w.global::<crate::Notes>();
        g.set_tabs(ModelRc::from(tabs));
        g.set_blocks(ModelRc::from(blocks));
        g.on_select(|n| {
            select_note(&n);
        });
        g.on_create(|n| {
            create_note(&n);
        });
        g.on_delete(|n| {
            delete_note(&n);
        });
        g.on_undo_delete(|| {
            undo_delete();
        });
        g.on_set_text(|t| set_text(t.into(), false));
        g.on_flush(|| {
            flush();
        });
        g.on_copy_current(|| {
            crate::clipboard::copy_text(&STATE.with(|s| s.borrow().text.clone()));
        });
        g.on_open_link(|u| {
            if !u.is_empty() {
                launch::run("xdg-open", &["xdg-open".into(), u.into()], None);
            }
        });
    });
    publish(false);
    panels::register("notes", |shown| {
        if shown {
            ensure_loaded();
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.open_epoch = st.open_epoch.wrapping_add(1);
                st.edit_epoch = st.edit_epoch.wrapping_add(1);
            });
            publish(true);
        } else {
            flush();
        }
    });
    platform::on_exit(|| {
        flush();
    });
    ipc::register("notes", "[panel|list|get [NAME]|set TEXT|select NAME|create NAME|delete NAME|undo]", handle_ipc);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_note_name_sanitizes_and_deduplicates() {
        let existing = vec!["Scratchpad".into(), "Work".into(), "Work (1)".into()];
        assert_eq!(unique_note_name("  ", &existing, None), "Note");
        assert_eq!(unique_note_name("..", &existing, None), "Note");
        assert_eq!(unique_note_name("a/b\x07  c", &existing, None), "a_b_ c");
        assert_eq!(unique_note_name("Work", &existing, None), "Work (2)");
        assert_eq!(unique_note_name("Work", &existing, Some("Work (2)")), "Work (3)");
        assert_eq!(unique_note_name(&"a".repeat(80), &[], None).chars().count(), 60);
    }
}
