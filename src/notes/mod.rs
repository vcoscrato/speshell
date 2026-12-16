//! Markdown notes as `.txt` files under `<dataDir>/notes`: tabs, in-place Markdown/TeX
//! preview & editor, 700 ms atomic autosave, 5 s in-memory delete Undo, external edit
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

struct PendingDelete {
    name: String,
    content: String,
    idx: usize,
}

#[derive(Default)]
struct State {
    phase: Phase,
    tabs: Vec<String>,
    current: String,
    text: String,
    saved_text: String,
    error: String,
    pending_delete: Option<PendingDelete>,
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

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}
fn notes_dir() -> PathBuf {
    paths::data_dir().join("notes")
}
fn note_path(name: &str) -> PathBuf {
    notes_dir().join(format!("{name}.txt"))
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
            name.strip_suffix(".txt").filter(|s| !s.is_empty()).map(str::to_string)
        })
        .collect();
    names.sort_by_key(|a| a.to_lowercase());
    names.dedup();
    names
}

fn prepare_dir() -> std::io::Result<Vec<String>> {
    let dir = notes_dir();
    fs::create_dir_all(&dir)?;
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    let mut list = list_disk();
    if list.is_empty() {
        files::write_new(&note_path("Scratchpad"), "")?;
        list.push("Scratchpad".into());
    }
    Ok(list)
}

fn publish(update_blocks: bool) {
    let (loaded, mgmt, can_del, cur, text, err, pending, edit_ep, open_ep, tabs, blocks) = with(|st| {
        (
            st.phase == Phase::Ready,
            st.management_enabled(),
            st.tabs.len() > 1 && st.management_enabled(),
            SharedString::from(st.current.as_str()),
            SharedString::from(st.text.as_str()),
            SharedString::from(st.error.as_str()),
            SharedString::from(st.pending_delete.as_ref().map_or("", |d| d.name.as_str())),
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
        crate::slint_set!(w.global::<crate::Notes>(),
            set_loaded => loaded, set_management_enabled => mgmt, set_can_delete => can_del,
            set_current => cur.clone(), set_text => text.clone(), set_error => err.clone(),
            set_pending_delete => pending.clone(), set_edit_epoch => edit_ep, set_open_epoch => open_ep,
        );
    });
}

fn load_note(name: &str, remember: bool) {
    if remember {
        let _ = files::write_atomic(&notes_dir().join(".active"), name);
    }
    let read = fs::read_to_string(note_path(name));
    with(|st| {
        st.save_timer.stop();
        (st.current, st.edit_epoch) = (name.into(), st.edit_epoch.wrapping_add(1));
        match read {
            Ok(content) => {
                (st.text, st.saved_text, st.phase) = (content.clone(), content, Phase::Ready);
                st.error.clear();
            }
            Err(_) => {
                st.text.clear();
                st.saved_text.clear();
                (st.phase, st.error) = (Phase::Unreadable, format!("Could not read {name}. Your other notes were not changed."));
            }
        }
    });
    publish(true);
}

fn ensure_loaded() {
    if with(|st| st.phase != Phase::Idle) {
        return;
    }
    match prepare_dir() {
        Ok(list) => {
            let rem = fs::read_to_string(notes_dir().join(".active")).unwrap_or_default().trim().to_string();
            let pref = if list.iter().any(|n| n == &rem) { rem.clone() } else { list[0].clone() };
            with(|st| st.tabs = list);
            load_note(&pref, pref != rem);
            watch::matching(&notes_dir(), |n| n.as_encoded_bytes().ends_with(b".txt"), on_fs_change);
        }
        Err(e) => {
            with(|st| st.error = format!("Could not prepare the notes directory. {e}"));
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
    let act = with(|st| {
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
        if matches!(st.phase, Phase::Ready | Phase::Unreadable)
            && let Ok(disk) = fs::read_to_string(note_path(&st.current))
        {
            if st.phase == Phase::Unreadable {
                return Act::Reload(disk);
            }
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
            with(|st| {
                st.save_timer.stop();
                st.error.clear();
                (st.phase, st.text, st.saved_text, st.edit_epoch) = (Phase::Ready, disk.clone(), disk, st.edit_epoch.wrapping_add(1));
            });
            publish(true);
        }
    }
}

fn save() -> bool {
    let Some((name, text)) = with(|st| (st.phase == Phase::Ready && st.dirty()).then(|| (st.current.clone(), st.text.clone()))) else { return true };
    match files::write_atomic(&note_path(&name), &text) {
        Ok(()) => {
            with(|st| {
                if st.current == name {
                    st.saved_text = text;
                    st.error.clear();
                }
            });
            publish(true);
            true
        }
        Err(_) => {
            with(|st| st.error = format!("Could not save {name}. Your text remains open."));
            publish(false);
            false
        }
    }
}

pub fn flush() -> bool {
    with(|st| st.save_timer.stop());
    let ok = save();
    publish(true);
    ok
}

fn set_text(next: String, update_blocks: bool) {
    let changed = with(|st| {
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
    let ok =
        with(|st| st.management_enabled() && !name.is_empty() && (name != st.current || st.phase == Phase::Unreadable) && st.tabs.iter().any(|t| t == name));
    if !ok || !flush() {
        return false;
    }
    load_note(name, true);
    true
}

fn create_note(raw: &str) -> Option<String> {
    ensure_loaded();
    if !with(|st| st.management_enabled()) || !flush() {
        return None;
    }
    let name = with(|st| unique_note_name(raw, &st.tabs, st.pending_delete.as_ref().map(|d| d.name.as_str())));
    if let Err(e) = files::write_new(&note_path(&name), "") {
        with(|st| st.error = format!("Could not create {name}. {e}"));
        publish(false);
        return None;
    }
    with(|st| {
        if !st.tabs.iter().any(|t| t == &name) {
            st.tabs.push(name.clone());
        }
    });
    load_note(&name, true);
    Some(name)
}

fn purge_pending() {
    if with(|st| {
        st.undo_timer.stop();
        st.pending_delete.take().is_some()
    }) {
        publish(false);
    }
}

fn delete_note(name: &str) -> bool {
    ensure_loaded();
    let Some((idx, is_cur)) =
        with(|st| (st.management_enabled() && st.tabs.len() > 1).then(|| st.tabs.iter().position(|t| t == name).map(|i| (i, st.current == name))).flatten())
    else {
        return false;
    };
    if is_cur && !flush() {
        return false;
    }
    let path = note_path(name);
    let content = fs::read_to_string(&path).unwrap_or_else(|_| with(|st| if is_cur { st.text.clone() } else { String::new() }));
    if let Err(e) = fs::remove_file(&path) {
        with(|st| st.error = format!("Could not delete {name}. {e}"));
        publish(false);
        return false;
    }
    let next = with(|st| {
        st.tabs.retain(|t| t != name);
        st.pending_delete = Some(PendingDelete { name: name.into(), content, idx });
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
    let Some(del) = with(|st| {
        st.undo_timer.stop();
        st.pending_delete.take()
    }) else {
        return false;
    };
    if let Err(e) = files::write_new(&note_path(&del.name), &del.content) {
        with(|st| (st.error, st.pending_delete) = (format!("Could not restore {}. {e}", del.name), Some(del)));
        publish(false);
        return false;
    }
    with(|st| {
        st.tabs.retain(|t| t != &del.name);
        let at = del.idx.min(st.tabs.len());
        st.tabs.insert(at, del.name);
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
            with(|st| st.tabs.iter().map(|t| if t == &st.current { format!("*{t}") } else { t.clone() }).collect::<Vec<_>>().join("\n"))
        }
        "get" => {
            ensure_loaded();
            if rest.is_empty() {
                with(|st| st.text.clone())
            } else if !with(|st| st.tabs.iter().any(|name| name == rest)) {
                format!("error: no such note: {rest}")
            } else {
                fs::read_to_string(note_path(rest)).unwrap_or_else(|_| format!("error: no such note: {rest}"))
            }
        }
        "set" => {
            ensure_loaded();
            if with(|st| st.phase != Phase::Ready) {
                return "error: note is not editable".into();
            }
            with(|st| st.edit_epoch = st.edit_epoch.wrapping_add(1));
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
        crate::slint_set!(w.global::<crate::Notes>(),
            set_tabs => ModelRc::from(tabs.clone()), set_blocks => ModelRc::from(blocks.clone()),
            on_select => |n| { select_note(&n); }, on_create => |n| { create_note(&n); },
            on_delete => |n| { delete_note(&n); }, on_undo_delete => || { undo_delete(); },
            on_set_text => |t| set_text(t.into(), false), on_flush => || { flush(); },
            on_copy_current => || { crate::clipboard::copy_text(&with(|st| st.text.clone())); },
            on_open_link => |u| if !u.is_empty() { launch::run("xdg-open", &["xdg-open".into(), u.into()], None); },
        );
    });
    publish(false);
    panels::register("notes", |shown| {
        if shown {
            ensure_loaded();
            with(|st| (st.open_epoch, st.edit_epoch) = (st.open_epoch.wrapping_add(1), st.edit_epoch.wrapping_add(1)));
            publish(true);
        } else {
            flush();
        }
    });
    platform::on_exit(|| {
        let _ = flush();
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
