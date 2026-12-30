//! Markdown notes as `.txt` files under `<dataDir>/notes`: tabs, in-place Markdown/TeX
//! preview & editor, 700 ms atomic autosave, 5 s in-memory delete Undo, external edit
//! tracking via inotify, and flush on exit.

mod drawer;
mod markdown;
mod tex;

pub(crate) use drawer::{close, follow, open, placed, shown};
use std::{cell::RefCell, collections::BTreeSet, fs, os::unix::fs::PermissionsExt, path::PathBuf, time::Duration};

use slint::SharedString;

use crate::core::{files, ipc, paths, watch};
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
    content: Vec<u8>,
    preview: bool,
    idx: usize,
}

#[derive(Default)]
struct State {
    phase: Phase,
    tabs: Vec<String>,
    previews: BTreeSet<String>,
    current: String,
    text: SharedString,
    saved_text: SharedString,
    error: String,
    pending_delete: Option<PendingDelete>,
    save_timer: slint::Timer,
    undo_timer: slint::Timer,
}

impl State {
    fn dirty(&self) -> bool {
        self.text != self.saved_text
    }
    fn has(&self, name: &str) -> bool {
        self.tabs.iter().any(|t| t == name)
    }

    fn add(&mut self, name: &str) {
        self.tabs.push(name.into());
        self.tabs.sort_by_key(|n| n.to_lowercase());
    }

    fn save_previews(&self) {
        let data = serde_json::to_vec(&self.previews).expect("note names serialize");
        if let Err(e) = files::write_atomic(&notes_dir().join(".preview.json"), data) {
            eprintln!("speshell: could not remember note views: {e}");
        }
    }

    fn prune_previews(&mut self) {
        let count = self.previews.len();
        self.previews.retain(|name| self.tabs.contains(name));
        if count != self.previews.len() {
            self.save_previews();
        }
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}
/// Shows `error` in the drawer. False, for the caller to return.
fn fail(error: String) -> bool {
    with(|st| st.error = error);
    drawer::update(false);
    false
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

/// The name a note about that has.
fn note_name(raw: &str) -> String {
    let cleaned: String = raw.chars().map(|c| if c.is_control() || c == '/' { '_' } else { c }).collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let base = truncate_chars(&collapsed, MAX_NAME_CHARS).trim();
    if base.is_empty() || base == "." || base == ".." { "Note" } else { base }.into()
}

fn unique_note_name(raw: &str, existing: &[String], pending: Option<&str>) -> String {
    let base = note_name(raw);
    let taken = |c: &str| existing.iter().any(|n| n == c) || pending == Some(c);
    if !taken(&base) {
        return base;
    }
    for n in 1usize.. {
        let suffix = format!(" ({n})");
        let cand = format!("{}{suffix}", truncate_chars(&base, MAX_NAME_CHARS.saturating_sub(suffix.len())).trim());
        if !taken(&cand) {
            return cand;
        }
    }
    unreachable!()
}

// Launcher search only needs names. Do not create a directory or start
// watching files until someone actually opens a note.
pub(super) fn titles() -> Vec<String> {
    with(|st| if st.phase == Phase::Idle { list_disk() } else { st.tabs.clone() })
}

/// Whether one of these notes is about something of that title.
pub(super) fn about(title: &str, notes: &[String]) -> bool {
    notes.contains(&note_name(title))
}

/// Opens the note about something, a new one the first time.
pub(super) fn open_about(screen: &str, title: &str) {
    let name = note_name(title);
    if !titles().contains(&name) {
        create_note(&name);
    }
    open(screen, &name);
}

/// A line of a note, as it is written and without its Markdown.
#[derive(Clone)]
pub(super) struct Line {
    pub note: String,
    pub said: String,
    text: String,
}

impl Line {
    fn new(note: &str, text: &str) -> Option<Self> {
        let marks = |c: char| matches!(c, '#' | '>' | '-' | '*' | '+') || c.is_whitespace();
        let bare = text.trim_start_matches(marks);
        let bare = ["[ ]", "[x]", "[X]"].iter().find_map(|done| bare.strip_prefix(done)).unwrap_or(bare);
        let said = bare.replace("**", "").replace('`', "").trim().to_string();
        // Its title finds the note itself.
        (!said.is_empty() && said != note).then(|| Self { note: note.into(), said, text: text.into() })
    }
}

/// What the notes say, line by line.
pub(super) fn lines() -> impl Iterator<Item = Line> {
    titles().into_iter().flat_map(|note| {
        let text = fs::read_to_string(note_path(&note)).unwrap_or_default();
        text.lines().filter_map(|line| Line::new(&note, line)).collect::<Vec<_>>()
    })
}

/// Opens a note to write on at the end of that line.
pub(super) fn open_line(screen: &str, line: &Line) {
    open(screen, &line.note);
    let end = with(|st| {
        let mut next = 0;
        let mut lines = st.text.split_inclusive('\n').map(|text| {
            let start = next;
            next += text.len();
            (start, text.trim_end())
        });
        lines.find(|(_, text)| *text == line.text.trim_end()).filter(|_| st.current == line.note).map(|(at, text)| at + text.len())
    });
    if let Some(end) = end {
        drawer::write_at(end);
    }
}

fn list_disk() -> Vec<String> {
    list_disk_in(&notes_dir())
}

fn list_disk_in(dir: &std::path::Path) -> Vec<String> {
    let Ok(read) = fs::read_dir(dir) else { return Vec::new() };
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

fn load_note(name: &str, remember: bool) {
    if remember {
        let _ = files::write_atomic(&notes_dir().join(".active"), name);
    }
    let read = fs::read_to_string(note_path(name));
    with(|st| {
        st.save_timer.stop();
        st.current = name.into();
        match read {
            Ok(content) => {
                st.text = content.into();
                (st.saved_text, st.phase) = (st.text.clone(), Phase::Ready);
                st.error.clear();
            }
            Err(_) => {
                (st.text, st.saved_text) = Default::default();
                (st.phase, st.error) = (Phase::Unreadable, format!("Could not read {name}. Your other notes were not changed."));
            }
        }
    });
    drawer::update(true);
}

/// Loads the notes on first use. False when their directory can't be used.
fn ensure_loaded() -> bool {
    if with(|st| st.phase != Phase::Idle) {
        return true;
    }
    match prepare_dir() {
        Ok(list) => {
            let rem = fs::read_to_string(notes_dir().join(".active")).unwrap_or_default().trim().to_string();
            let pref = if list.iter().any(|n| n == &rem) { rem.clone() } else { list[0].clone() };
            with(|st| {
                st.tabs = list;
                st.previews = fs::read(notes_dir().join(".preview.json")).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default();
                st.prune_previews();
            });
            load_note(&pref, pref != rem);
            watch::matching(&notes_dir(), |n| n.as_encoded_bytes().ends_with(b".txt"), on_fs_change);
            true
        }
        Err(e) => fail(format!("Could not prepare the notes directory. {e}")),
    }
}

fn on_fs_change() {
    let disk_list = list_disk();
    enum Act {
        None,
        Publish,
        Switch(String),
        Reload(SharedString),
    }
    let act = with(|st| {
        if st.phase == Phase::Idle {
            return Act::None;
        }
        let tabs_diff = st.tabs != disk_list;
        st.tabs = disk_list;
        if tabs_diff {
            st.prune_previews();
        }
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
        if let Ok(disk) = fs::read_to_string(note_path(&st.current)).map(SharedString::from) {
            if st.phase == Phase::Unreadable {
                return Act::Reload(disk);
            }
            if disk == st.saved_text {
                return if tabs_diff { Act::Publish } else { Act::None };
            }
            if disk == st.text {
                st.saved_text = disk;
                return Act::Publish;
            }
            if st.dirty() {
                st.error = format!("{} changed outside Speshell. Your edits will be saved separately.", st.current);
                return Act::Publish;
            }
            return Act::Reload(disk);
        }
        if tabs_diff { Act::Publish } else { Act::None }
    });
    match act {
        Act::None => {}
        Act::Publish => drawer::update(false),
        Act::Switch(name) => load_note(&name, true),
        Act::Reload(disk) => {
            with(|st| {
                st.save_timer.stop();
                st.error.clear();
                (st.phase, st.text, st.saved_text) = (Phase::Ready, disk.clone(), disk);
            });
            drawer::update(true);
        }
    }
}

// A close or tab switch can beat the file watcher. Check the last saved version
// just before replacing the file, keeping our draft separately if it moved on.
fn save_draft(dir: &std::path::Path, name: &str, base: &str, draft: &str, reserved: Option<&str>) -> std::io::Result<Option<String>> {
    let path = dir.join(format!("{name}.txt"));
    let staged = files::stage(&path, draft)?;
    match fs::read(&path) {
        Ok(bytes) if bytes == draft.as_bytes() => return Ok(None),
        Ok(bytes) if bytes == base.as_bytes() => {
            staged.persist(path)?;
            return Ok(None);
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let suffix = " (conflict)";
    let stem = format!("{}{suffix}", truncate_chars(name, MAX_NAME_CHARS - suffix.len()));
    let copy = unique_note_name(&stem, &list_disk_in(dir), reserved);
    staged.persist_noclobber(dir.join(format!("{copy}.txt")))?;
    Ok(Some(copy))
}

fn save() -> bool {
    let Some((name, base, text, reserved)) = with(|st| {
        (st.phase == Phase::Ready && st.dirty())
            .then(|| (st.current.clone(), st.saved_text.clone(), st.text.clone(), st.pending_delete.as_ref().map(|d| d.name.clone())))
    }) else {
        return true;
    };
    match save_draft(&notes_dir(), &name, &base, &text, reserved.as_deref()) {
        Ok(copy) => {
            with(|st| {
                st.saved_text = text;
                st.error.clear();
                if let Some(copy) = copy {
                    st.tabs = list_disk();
                    let _ = files::write_atomic(&notes_dir().join(".active"), &copy);
                    st.error = format!("{name} changed outside Speshell. Your edits are in {copy}.");
                    st.current = copy;
                }
            });
            drawer::update(false);
            true
        }
        Err(_) => fail(format!("Could not save {name}. Your text remains open.")),
    }
}

fn flush() -> bool {
    with(|st| st.save_timer.stop());
    save()
}

// Runs on every keystroke, so it compares the whole note only once.
fn set_text(next: SharedString) {
    let dirty = with(|st| {
        if st.phase != Phase::Ready {
            return false;
        }
        st.text = next;
        let dirty = st.dirty();
        if dirty {
            st.save_timer.start(slint::TimerMode::SingleShot, SAVE_DELAY, || {
                save();
            });
        } else {
            st.save_timer.stop();
        }
        dirty
    });
    drawer::dirty(dirty);
}

fn select_note(name: &str) -> bool {
    ensure_loaded();
    if !with(|st| st.has(name) && (name != st.current || st.phase == Phase::Unreadable)) || !flush() {
        return false;
    }
    load_note(name, true);
    true
}

fn create_note(raw: &str) -> Option<String> {
    if !ensure_loaded() || !flush() {
        return None;
    }
    let name = with(|st| unique_note_name(raw, &st.tabs, st.pending_delete.as_ref().map(|d| d.name.as_str())));
    if let Err(e) = files::write_new(&note_path(&name), "") {
        fail(format!("Could not create {name}. {e}"));
        return None;
    }
    with(|st| {
        if !st.has(&name) {
            st.add(&name);
        }
    });
    load_note(&name, true);
    Some(name)
}

// Keep a concurrent external edit or creation at the destination intact.
fn rename_file(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    use std::ffi::CString;
    let from = CString::new(from.as_os_str().as_encoded_bytes())?;
    let to = CString::new(to.as_os_str().as_encoded_bytes())?;
    // SAFETY: both paths are live NUL-terminated strings for this call.
    if unsafe { libc::renameat2(libc::AT_FDCWD, from.as_ptr(), libc::AT_FDCWD, to.as_ptr(), libc::RENAME_NOREPLACE) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

fn rename(raw: &str) -> Result<(), String> {
    if !ensure_loaded() {
        return Err("The notes directory can't be used.".into());
    }
    let name = raw.trim();
    if with(|st| name == st.current) {
        return Ok(());
    }
    if !flush() {
        return Err("Could not save the current note.".into());
    }
    let old = with(|st| st.current.clone());
    if name.is_empty() || matches!(name, "." | "..") || name.contains('/') || name.chars().any(char::is_control) || name.chars().count() > MAX_NAME_CHARS {
        return Err("Use 1–60 characters without slashes or line breaks.".into());
    }
    if with(|st| st.pending_delete.as_ref().is_some_and(|d| d.name == name)) {
        return Err("That name is reserved for Undo.".into());
    }
    rename_file(&note_path(&old), &note_path(name)).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists { "That name is already taken.".into() } else { format!("Could not rename {old}. {e}") }
    })?;
    let _ = files::write_atomic(&notes_dir().join(".active"), name);
    with(|st| {
        st.tabs.retain(|n| n != &old);
        if st.previews.remove(&old) {
            st.previews.insert(name.into());
            st.save_previews();
        }
        st.current = name.into();
        st.add(name);
        if st.phase == Phase::Ready {
            st.error.clear();
        }
    });
    drawer::update(false);
    Ok(())
}

fn purge_pending() {
    if with(|st| {
        st.undo_timer.stop();
        st.pending_delete.take().is_some()
    }) {
        drawer::update(false);
    }
}

fn delete_note(name: &str) -> bool {
    ensure_loaded();
    let (idx, is_cur) = match with(|st| (st.tabs.iter().position(|t| t == name), st.tabs.len(), st.current == name)) {
        (Some(idx), 2.., is_cur) => (idx, is_cur),
        _ => return false,
    };
    if is_cur && (!flush() || with(|st| st.current != name)) {
        return false;
    }
    let path = note_path(name);
    // Undo has to bring back exactly what goes, so what can't be read isn't deleted.
    let content = match fs::read(&path).and_then(|content| fs::remove_file(&path).map(|()| content)) {
        Ok(content) => content,
        Err(e) => return fail(format!("Could not delete {name}. {e}")),
    };
    let next = with(|st| {
        st.tabs.retain(|t| t != name);
        let preview = st.previews.remove(name);
        if preview {
            st.save_previews();
        }
        st.pending_delete = Some(PendingDelete { name: name.into(), content, preview, idx });
        st.error.clear();
        st.undo_timer.start(slint::TimerMode::SingleShot, UNDO_DELAY, purge_pending);
        is_cur.then(|| st.tabs[idx.min(st.tabs.len() - 1)].clone())
    });
    if let Some(n) = next {
        load_note(&n, true);
    } else {
        drawer::update(false);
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
        drawer::update(false);
        return false;
    }
    with(|st| {
        st.tabs.retain(|t| t != &del.name);
        if del.preview {
            st.previews.insert(del.name.clone());
            st.save_previews();
        }
        let at = del.idx.min(st.tabs.len());
        st.tabs.insert(at, del.name);
        st.error.clear();
    });
    drawer::update(false);
    true
}

fn handle_ipc(args: &str) -> Option<String> {
    let (cmd, rest) = args.trim().split_once(char::is_whitespace).map_or((args.trim(), ""), |(c, r)| (c, r.trim()));
    Some(match cmd {
        "" | "toggle" | "open" | "new" if rest.is_empty() && crate::lock::engaged() => crate::lock::REFUSAL.into(),
        "" | "toggle" | "open" | "close" | "new" if rest.is_empty() => {
            if cmd == "close" || (matches!(cmd, "" | "toggle") && drawer::shown()) {
                close();
                return Some("closed".into());
            }
            open("", "");
            if cmd == "new" && create_note("").is_none() { "error: cannot create note" } else { "open" }.into()
        }
        "rename" if !rest.is_empty() => rename(rest).map_or_else(|e| format!("error: {e}"), |()| "ok".into()),
        "list" => {
            ensure_loaded();
            with(|st| st.tabs.iter().map(|t| if t == &st.current { format!("*{t}") } else { t.clone() }).collect::<Vec<_>>().join("\n"))
        }
        "get" => {
            ensure_loaded();
            if rest.is_empty() || with(|st| st.current == rest && st.phase == Phase::Ready) {
                with(|st| st.text.to_string())
            } else if !with(|st| st.has(rest)) {
                format!("error: no such note: {rest}")
            } else {
                fs::read_to_string(note_path(rest)).unwrap_or_else(|_| format!("error: no such note: {rest}"))
            }
        }
        "set" => {
            ensure_loaded();
            if with(|st| st.phase != Phase::Ready) {
                return Some("error: note is not editable".into());
            }
            set_text(rest.into());
            drawer::update(true);
            if flush() { "ok" } else { "error: save failed" }.into()
        }
        "select" if !rest.is_empty() => if select_note(rest) { "ok" } else { "error: cannot select note" }.into(),
        "create" if !rest.is_empty() => create_note(rest).unwrap_or_else(|| "error: cannot create note".into()),
        "delete" if !rest.is_empty() => if delete_note(rest) { "ok" } else { "error: cannot delete note" }.into(),
        "undo" => if undo_delete() { "ok" } else { "error: nothing to undo" }.into(),
        _ => return None,
    })
}

pub const COMMAND: ipc::Command = ipc::Command::new(
    "notes",
    "[open | close | toggle | new | list | get [NAME] | set TEXT | select NAME | create NAME | rename NAME | delete NAME | undo]",
    handle_ipc,
)
.public("open");

pub fn start() {
    drawer::start();
    platform::on_exit(|| {
        let _ = flush();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_keep_external_edits_deletions_and_existing_copies() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let path = dir.join("Plan.txt");
        fs::write(&path, "base").unwrap();
        let save = |draft| save_draft(dir, "Plan", "base", draft, None).unwrap();
        assert_eq!(save("external"), None);
        assert_eq!(save("external"), None);
        assert_eq!(save("local"), Some("Plan (conflict)".into()));
        assert_eq!(fs::read_to_string(&path).unwrap(), "external");
        fs::remove_file(&path).unwrap();
        assert_eq!(save("another"), Some("Plan (conflict) (1)".into()));
        assert!(!path.exists());
        assert_eq!(fs::read_to_string(dir.join("Plan (conflict).txt")).unwrap(), "local");
        assert_eq!(fs::read_to_string(dir.join("Plan (conflict) (1).txt")).unwrap(), "another");
    }

    #[test]
    fn rename_never_replaces_an_existing_note() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("A.txt");
        let b = dir.path().join("B.txt");
        fs::write(&a, "first").unwrap();
        fs::write(&b, "second").unwrap();
        assert_eq!(rename_file(&a, &b).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&b).unwrap(), "second");
        let c = dir.path().join("Plan ✨.txt");
        rename_file(&a, &c).unwrap();
        assert_eq!(fs::read_to_string(&c).unwrap(), "first");
        assert!(!a.exists());
    }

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
