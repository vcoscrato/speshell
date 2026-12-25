//! Follow config.ini and publish validated changes. Startup waits for a valid file.
//! On subsequent errors the last good settings stay in effect.

mod schema;

use std::{
    cell::RefCell,
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
};

use crate::core::{Listeners, Task, files, paths, watch};
pub use schema::*;
use schema::{Line, parse, parse_line, trim};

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
    source: String,
    errors: Vec<Diagnostic>,
    feedback: (String, Tone),
    target_watch: Option<(PathBuf, Task)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        phase: Phase::Loading,
        settings: Rc::new(Settings::default()),
        source: String::new(),
        errors: Vec::new(),
        feedback: (String::new(), Tone::Neutral),
        target_watch: None,
    });
    static CHANGED: Listeners<dyn Fn(&Settings)> = const { Listeners::new() };
    static PHASE_LISTENERS: Listeners = const { Listeners::new() };
    static VALID_ONCE: RefCell<Vec<Box<dyn FnOnce()>>> = const { RefCell::new(Vec::new()) };
}

pub fn path() -> PathBuf {
    paths::config_dir().join("config.ini")
}

pub fn get() -> Rc<Settings> {
    STATE.with(|s| s.borrow().settings.clone())
}

pub fn phase() -> Phase {
    STATE.with(|s| s.borrow().phase)
}

pub fn feedback() -> (String, Tone) {
    STATE.with(|s| s.borrow().feedback.clone())
}

pub fn set_feedback(text: impl Into<String>, tone: Tone) {
    STATE.with(|s| s.borrow_mut().feedback = (text.into(), tone));
    notify_phase();
}

pub fn on_change(f: impl Fn(&Settings) + 'static) {
    CHANGED.with(|l| l.add(Rc::new(f)));
}

pub fn on_phase(f: impl Fn() + 'static) {
    PHASE_LISTENERS.with(|l| l.add(Rc::new(f)));
}

pub fn when_valid(f: impl FnOnce() + 'static) {
    if phase() == Phase::Valid {
        f();
    } else {
        VALID_ONCE.with(|l| l.borrow_mut().push(Box::new(f)));
    }
}

fn notify_phase() {
    PHASE_LISTENERS.with(Listeners::notify);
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
        CHANGED.with(|l| l.each(|f| f(&settings)));
    }
}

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
        .map_err(|e| vec![Diagnostic::new(0, format!("{}: Could not read the configuration file: {e}.", path.display()))])?;
    Ok((parse(&text)?, text))
}

/// Ensures any symlink target of `config.ini` is watched, even if created/relinked after startup.
fn sync_target_watch() {
    let path = path();
    let target = fs::canonicalize(&path).ok().filter(|t| *t != path);
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.target_watch.as_ref().map(|(p, _)| p) == target.as_ref() {
            return;
        }
        s.target_watch = target.and_then(|t| {
            let (dir, name) = (t.parent()?, t.file_name()?);
            watch::file_task(dir, name.to_os_string(), changed_outside).map(|task| (t, task))
        });
    });
}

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
                for f in VALID_ONCE.with(|l| std::mem::take(&mut *l.borrow_mut())) {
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
    sync_target_watch();
    notify_phase();
}

fn changed_outside() {
    sync_target_watch();
    match phase() {
        Phase::Loading => {}
        Phase::Invalid => load(),
        Phase::Valid => {
            let Ok(text) = fs::read_to_string(path()) else { return };
            if trim(&text).is_empty() {
                return;
            }
            if STATE.with(|s| s.borrow().source == text) {
                // Nothing new, or a mistake undone.
                return set_feedback("", Tone::Neutral);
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

pub fn describe() -> String {
    match phase() {
        Phase::Loading => "loading".into(),
        Phase::Valid => format!("valid: {}", path().display()),
        Phase::Invalid => error_report(),
    }
}

pub fn open_config() {
    set_feedback("", Tone::Neutral);
    crate::core::launch::edit(&path());
}

fn set_ini_property(text: &str, section_name: &str, key_name: &str, new_value: &str) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<&str> = text.lines().collect();
    if text.ends_with('\n') {
        lines.push("");
    }
    let mut section_start: Option<usize> = None;
    let mut section_end = lines.len();
    for (i, line) in lines.iter().enumerate() {
        if let Line::Section(Ok(name)) = parse_line(line) {
            if section_start.is_some() {
                section_end = i;
                break;
            }
            if name == section_name {
                section_start = Some(i);
            }
        }
    }
    let clean_val: String = new_value.replace(['\r', '\n'], " ");
    let clean_val = clean_val.trim();
    let replacement = if clean_val.is_empty() { format!("{key_name} =") } else { format!("{key_name} = {clean_val}") };
    if let Some(start) = section_start {
        for entry in &mut lines[start + 1..section_end] {
            if matches!(parse_line(entry), Line::Entry(Ok((k, _))) if k == key_name) {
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

pub fn set_property(section: &str, key: &str, value: &str) -> Result<(), String> {
    if phase() != Phase::Valid {
        return Err("Configuration is not valid.".into());
    }
    let (parsed, text) = edit_file(&path(), section, key, value)?;
    set_feedback("", Tone::Neutral);
    apply(parsed, text);
    Ok(())
}

fn edit_file(path: &Path, section: &str, key: &str, value: &str) -> Result<(Settings, String), String> {
    let read_error = |e| format!("Could not read config.ini: {e}");
    let target = path.canonicalize().map_err(read_error)?;
    let base = fs::read_to_string(&target).map_err(read_error)?;
    if trim(&base).is_empty() {
        return Err("The configuration file is empty.".into());
    }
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

pub const COMMAND: crate::core::ipc::Command = crate::core::ipc::Command::new("config", "[status]", |args| {
    Some(match (args, phase()) {
        ("", _) => describe(),
        ("status", Phase::Loading) => "loading".into(),
        ("status", Phase::Valid) => "valid".into(),
        ("status", Phase::Invalid) => "invalid".into(),
        _ => return None,
    })
})
.early();

pub fn start() {
    let dir = paths::config_dir();
    let _ = fs::create_dir_all(&dir);
    load();
    watch::file(&dir, "config.ini".into(), changed_outside);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_reads_valid() {
        let example = include_str!("../../../shell/config.example.ini");
        assert!(parse(example).is_ok(), "{:?}", parse(example).err().map(|e| e.iter().map(|d| d.text()).collect::<Vec<_>>()));
    }

    #[test]
    fn launcher_commands_preserve_arguments_and_reject_invalid_programs() {
        let settings = parse("[Launcher.Commands]\nWatch logs = journalctl -f -u 'two words'").unwrap();
        let (label, command) = &settings.launcher.commands[0];
        assert_eq!(label, "Watch logs");
        assert_eq!(shlex::split(command).unwrap(), ["journalctl", "-f", "-u", "two words"]);
        for invalid in ["", "''", "-e", "echo 'unfinished", "echo \0"] {
            assert!(parse(&format!("[Launcher.Commands]\nTest = {invalid}")).is_err());
        }
    }

    #[test]
    fn bar_widgets_are_grouped_and_each_has_one_place() {
        use BarWidget::*;
        let bar = |text: &str| parse(&format!("[Bar]\n{text}")).map(|s| s.bar.widgets);
        // One moved to the left leaves its usual group, and an empty part is empty.
        let widgets = bar("left = launcher | clock, network |\ncenter =").unwrap();
        assert_eq!(widgets.left, [vec![Launcher], vec![Clock, Network]]);
        assert!(widgets.center.is_empty());
        assert_eq!(widgets.right[2], [Bluetooth]);
        for (invalid, line) in [("left = clock clock", 2), ("left = clock\ncenter = media clock", 3), ("right = clok", 2)] {
            assert_eq!(bar(invalid).unwrap_err()[0].line, line);
        }
    }

    #[test]
    fn a_removed_model_is_an_error_and_an_empty_leftover_key_is_not() {
        let error = parse("[Tools]\ndictationModel = whisper").unwrap_err();
        assert!(error[0].text().starts_with("line 2: Expected gemini, parakeet or nothing."), "{}", error[0].text());
        assert!(parse("[Tools]\ndictationLanguages = en").is_err());
        assert!(parse("[Tools]\ndictationLanguages =").is_ok());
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
