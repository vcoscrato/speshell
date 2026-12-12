//! Follow config.ini and publish validated changes. Startup waits for a valid file.
//! On subsequent errors the last good settings stay in effect.

mod schema;

use std::{
    cell::RefCell,
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
};

use crate::core::{files, paths, watch};
pub use schema::*;
use schema::{parse, trim};

/// Where the settings stand: "loading" until the first read ends, then valid or invalid,
/// kept through the reads that follow until one finds the file fixed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Loading,
    Valid,
    Invalid,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tone {
    #[default]
    Neutral,
    Success,
    Error,
}

struct State {
    phase: Phase,
    settings: Rc<Settings>,
    /// config.ini's text as last read valid.
    source: String,
    errors: Vec<Diagnostic>,
    feedback: (String, Tone),
}

type OnChange = Rc<dyn Fn(&Settings)>;

#[derive(Default)]
struct Listeners {
    changed: Vec<OnChange>,
    phase: Vec<Rc<dyn Fn()>>,
    valid: Vec<Box<dyn FnOnce()>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        phase: Phase::Loading,
        settings: Rc::new(Settings::default()),
        source: String::new(),
        errors: Vec::new(),
        feedback: (String::new(), Tone::Neutral),
    });
    static LISTENERS: RefCell<Listeners> = RefCell::default();
}

pub fn path() -> PathBuf {
    paths::config_dir().join("config.ini")
}

/// The settings in force: config.ini as last read valid, or the defaults before it is.
pub fn get() -> Rc<Settings> {
    STATE.with(|s| s.borrow().settings.clone())
}

pub fn phase() -> Phase {
    STATE.with(|s| s.borrow().phase)
}

/// What the last copy or reload says, with its tone.
pub fn feedback() -> (String, Tone) {
    STATE.with(|s| s.borrow().feedback.clone())
}

pub fn set_feedback(text: impl Into<String>, tone: Tone) {
    STATE.with(|s| s.borrow_mut().feedback = (text.into(), tone));
    notify_phase();
}

/// Runs `f` with the settings whenever they change after start.
pub fn on_change(f: impl Fn(&Settings) + 'static) {
    LISTENERS.with(|l| l.borrow_mut().changed.push(Rc::new(f)));
}

/// Runs `f` when the phase, the errors or the feedback change.
pub fn on_phase(f: impl Fn() + 'static) {
    LISTENERS.with(|l| l.borrow_mut().phase.push(Rc::new(f)));
}

/// Runs `f` once config.ini reads valid: now if it does.
pub fn when_valid(f: impl FnOnce() + 'static) {
    if phase() == Phase::Valid {
        f();
    } else {
        LISTENERS.with(|l| l.borrow_mut().valid.push(Box::new(f)));
    }
}

fn notify_phase() {
    for f in LISTENERS.with(|l| l.borrow().phase.clone()) {
        f();
    }
}

fn apply(settings: Settings, source: String) {
    let changed = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.source = source;
        let changed = *s.settings != settings;
        if changed {
            s.settings = Rc::new(settings);
        }
        changed
    });
    if changed {
        let settings = get();
        for f in LISTENERS.with(|l| l.borrow().changed.clone()) {
            f(&settings);
        }
    }
}

/// Seed once. A dangling link is an existing config and must be reported.
fn read_or_seed(path: &Path, example: &Path) -> io::Result<String> {
    if !path.symlink_metadata().is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        return fs::read_to_string(path);
    }
    let text = fs::read_to_string(example)?;
    match files::write_new(path, &text) {
        Ok(()) => Ok(text),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => fs::read_to_string(path),
        Err(e) => {
            eprintln!("speshell: could not create {}: {e}. Using the shipped defaults.", path.display());
            Ok(text)
        }
    }
}

fn read() -> Result<(Settings, String), Vec<Diagnostic>> {
    let path = path();
    let text = read_or_seed(&path, &paths::shell_dir().join("config.example.ini"))
        .map_err(|e| vec![Diagnostic::new(path.display().to_string(), 0, format!("Could not read the configuration file: {e}."))])?;
    Ok((parse(&text)?, text))
}

/// Reads config.ini again, from scratch.
pub fn load() {
    let was = phase();
    match read() {
        Ok((settings, text)) => {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.phase = Phase::Valid;
                s.errors.clear();
                s.feedback = Default::default();
            });
            apply(settings, text);
            if was != Phase::Valid {
                for f in LISTENERS.with(|l| std::mem::take(&mut l.borrow_mut().valid)) {
                    f();
                }
            }
        }
        Err(errors) => {
            for e in &errors {
                eprintln!("speshell: config.ini: {}", e.text());
            }
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.phase = Phase::Invalid;
                s.errors = errors;
                s.feedback = Default::default();
            });
        }
    }
    notify_phase();
}

/// A change made outside: invalid, it is read again from scratch; valid, a fixed file
/// applies, and a broken one leaves the previous settings in force.
fn changed_outside() {
    match phase() {
        Phase::Loading => {}
        Phase::Invalid => load(),
        Phase::Valid => {
            let Ok(text) = std::fs::read_to_string(path()) else { return };
            if trim(&text).is_empty() || STATE.with(|s| s.borrow().source == text) {
                return;
            }
            match parse(&text) {
                Ok(settings) => {
                    apply(settings, text);
                    set_feedback("", Tone::Neutral);
                    eprintln!("speshell: applied config.ini changes");
                }
                Err(errors) => {
                    let message = format!("config.ini has errors, so the previous settings stay active. {}", errors[0].text());
                    eprintln!("speshell: {message}");
                    set_feedback(message, Tone::Error);
                }
            }
        }
    }
}

/// The report the error window shows and copies.
pub fn error_report() -> String {
    STATE.with(|s| {
        let s = s.borrow();
        if s.phase != Phase::Invalid || s.errors.is_empty() {
            return String::new();
        }
        let mut lines = vec![
            "Speshell configuration error".to_string(),
            format!("Version: {}", env!("SPESHELL_VERSION")),
            format!("File: {}", path().display()),
            String::new(),
        ];
        lines.extend(s.errors.iter().enumerate().map(|(i, e)| format!("{}. {}", i + 1, e.text())));
        lines.join("\n")
    })
}

/// Where the settings stand, for `msg config`.
pub fn describe() -> String {
    match phase() {
        Phase::Loading => "loading".into(),
        Phase::Valid => format!("valid: {}", path().display()),
        Phase::Invalid => error_report(),
    }
}

/// Opens config.ini in the user's editor, in its own systemd scope.
pub fn open_config() {
    set_feedback("", Tone::Neutral);
    let edit = paths::shell_dir().join("core/terminal.sh");
    crate::core::launch::run("editor", &[edit.display().to_string(), "--edit".into(), path().display().to_string()], None);
}

/// Update one value while retaining comments and line endings.
fn set_ini_property(text: &str, section_name: &str, key_name: &str, new_value: &str) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<&str> = text.lines().collect();
    if text.ends_with('\n') {
        lines.push("");
    }
    let mut section_start: Option<usize> = None;
    let mut section_end = lines.len();
    for (i, line) in lines.iter().enumerate() {
        let trimmed = trim(line);
        if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')).filter(|s| !s.contains(']')) {
            if section_start.is_some() {
                section_end = i;
                break;
            }
            if trim(inner) == section_name {
                section_start = Some(i);
            }
        }
    }
    let clean_val: String = new_value.replace(['\r', '\n'], " ");
    let clean_val = clean_val.trim();
    let replacement = if clean_val.is_empty() { format!("{key_name} =") } else { format!("{key_name} = {clean_val}") };
    if let Some(start) = section_start {
        for entry in &mut lines[start + 1..section_end] {
            if let Some((k, _)) = entry.split_once('=')
                && trim(k) == key_name
            {
                *entry = &replacement;
                return lines.join(newline);
            }
        }
        let mut insert_at = section_end;
        while insert_at > start + 1 && trim(lines[insert_at - 1]).is_empty() {
            insert_at -= 1;
        }
        lines.insert(insert_at, &replacement);
        return lines.join(newline);
    }
    if lines.last().is_some_and(|l| !trim(l).is_empty()) {
        lines.push("");
    }
    let header = format!("[{section_name}]");
    lines.push(&header);
    lines.push(&replacement);
    if text.ends_with('\n') {
        lines.push("");
    }
    lines.join(newline)
}

/// Sets `key` in `[section]` and writes `config.ini` atomically, keeping comments and
/// outside edits; applies the validated settings immediately.
pub fn set_property(section: &str, key: &str, value: &str) -> Result<(), String> {
    if phase() != Phase::Valid {
        return Err("Configuration is not valid.".into());
    }
    let (parsed, text) = edit_file(&path(), section, key, value)?;
    set_feedback("", Tone::Neutral);
    apply(parsed, text);
    Ok(())
}

/// Always edit the current file. Replaying a cached copy after a read failure
/// could destroy an external edit or replace a broken symbolic link.
fn edit_file(path: &Path, section: &str, key: &str, value: &str) -> Result<(Settings, String), String> {
    let read_error = |e| format!("Could not read config.ini: {e}");
    let target = path.canonicalize().map_err(read_error)?;
    let base = fs::read_to_string(&target).map_err(read_error)?;
    if trim(&base).is_empty() {
        return Err("The configuration file is empty.".into());
    }
    // Check the original too. A panel must not hide a typo in the very key it edits.
    let validate = |text: &str| parse(text).map_err(|errs| errs[0].text());
    validate(&base)?;
    let next = set_ini_property(&base, section, key, value);
    let parsed = validate(&next)?;
    if next != base {
        let save_error = |e| format!("Could not save settings to config.ini: {e}");
        let permissions = target.metadata().map_err(read_error)?.permissions();
        let staged = files::stage(&target, &next).map_err(save_error)?;
        staged.as_file().set_permissions(permissions).map_err(save_error)?;
        staged.persist(&target).map_err(|e| save_error(e.error))?;
    }
    Ok((parsed, next))
}

/// Reads config.ini and follows changes to it, and to the file it links to.
pub fn start() {
    crate::core::ipc::register("config", "[status]", |args| match args {
        // As `speshell` asks, to tell why a part's command is missing.
        "status" => match phase() {
            Phase::Loading => "loading",
            Phase::Valid => "valid",
            Phase::Invalid => "invalid",
        }
        .into(),
        _ => describe(),
    });
    load();
    let path = path();
    let watched = |p: &std::path::Path| p.parent().zip(p.file_name()).map(|(d, n)| (d.to_path_buf(), n.to_os_string()));
    let mut places: Vec<_> = watched(&path).into_iter().collect();
    if let Some(target) = std::fs::canonicalize(&path).ok().filter(|t| *t != path).and_then(|t| watched(&t)) {
        places.push(target);
    }
    for (dir, name) in places {
        watch::file(&dir, name, changed_outside);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shipped example, which a first run reads, holds only keys the shell knows, each valid.
    #[test]
    fn example_reads_valid() {
        let example = include_str!("../../../shell/config.example.ini");
        assert!(parse(example).is_ok(), "{:?}", parse(example).err().map(|e| e.iter().map(|d| d.text()).collect::<Vec<_>>()));
    }

    #[test]
    fn set_ini_property_replaces_existing_key() {
        let ini = "# comment\n[Power]\nmode = balanced\nsaverOnBattery = true\n";
        let out = set_ini_property(ini, "Power", "mode", "saver");
        assert_eq!(out, "# comment\n[Power]\nmode = saver\nsaverOnBattery = true\n");
    }

    #[test]
    fn set_ini_property_inserts_into_existing_section_before_blank_lines() {
        let ini = "[Power]\nsaverOnBattery = true\n\n[Bar]\nheight = 32\n";
        let out = set_ini_property(ini, "Power", "mode", "maximum");
        assert_eq!(out, "[Power]\nsaverOnBattery = true\nmode = maximum\n\n[Bar]\nheight = 32\n");
    }

    #[test]
    fn set_ini_property_appends_missing_section() {
        let ini = "[Bar]\nheight = 32";
        let out = set_ini_property(ini, "Power", "mode", "saver");
        assert_eq!(out, "[Bar]\nheight = 32\n\n[Power]\nmode = saver");
    }

    #[test]
    fn edits_preserve_target_permissions_comments_and_line_endings() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("settings");
        let path = dir.path().join("config.ini");
        fs::write(&target, "# mine\r\n[Power]\r\nmode = balanced\r\n").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
        symlink(&target, &path).unwrap();
        edit_file(&path, "Power", "mode", "saver").unwrap();
        assert!(path.is_symlink());
        assert_eq!(fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o640);
        assert_eq!(fs::read_to_string(target).unwrap(), "# mine\r\n[Power]\r\nmode = saver\r\n");
    }

    #[test]
    fn broken_links_and_unreadable_edits_are_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.ini");
        let target = dir.path().join("settings");
        std::os::unix::fs::symlink(&target, &path).unwrap();
        let edit = || edit_file(&path, "Power", "mode", "maximum");
        assert!(read_or_seed(&path, Path::new("shell/config.example.ini")).is_err());
        assert!(edit().is_err());
        assert!(path.is_symlink());
        for bad in [b"".as_slice(), b"\xff", b"[Bar]\nheight = bad\n", b"[Power]\nmode = bad\n"] {
            fs::write(&target, bad).unwrap();
            assert!(edit().is_err());
            assert_eq!(fs::read(&target).unwrap(), bad);
        }
    }

    #[test]
    fn diagnostics_are_in_source_order_and_reject_overflow() {
        let errors = parse("[Bar]\nheight = 999999999999999999999999\nwidth = 55.5\nwidth = 60\nunknown = x\n[Other]").unwrap_err();
        assert_eq!(errors.iter().map(|d| d.line).collect::<Vec<_>>(), [2, 3, 4, 5, 6]);
    }
}
