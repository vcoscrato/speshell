//! The `speshell` CLI: grammar, IPC socket client, and shell launch/relaunch.

use std::{
    io::ErrorKind,
    os::{
        fd::AsRawFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    time::Duration,
};

use crate::core::{ipc, paths};

static NAME: OnceLock<String> = OnceLock::new();

fn name() -> &'static str {
    NAME.get().map_or("speshell", String::as_str)
}

const USAGE: &str = "usage: speshell [--no-duplicate] [--daemonize]
       speshell --greeter
       speshell help
       speshell msg [COMMAND...]
       speshell relaunch
       speshell launcher [open | close | toggle]
       speshell notes [open | close | toggle | new]
       speshell lock
       speshell panel [list | open NAME | toggle NAME | close]
       speshell timer [get | start LENGTH [NAME] | add LENGTH [NAME] | pause|resume|toggle|stop [NAME]]
       speshell activity [list | set ID STATE LABEL [DETAIL] [ICON] [TONE] | clear ID | refresh]
       speshell tool [list | NAME [MODE]]
       speshell brightness [get | up | down | set PERCENT | keyboard]
       speshell awake|touchpad|airplane|nightlight [get | on | off | toggle]
       speshell theme [get | list | set ID | shuffle [ID] | rescan | open | close | toggle]
       speshell wallpaper [get | set PATH | open | toggle]
       speshell clipboard [list | open | close | toggle | clear]
       speshell system [COMMAND...]   (speshell system help)";

pub enum Mode {
    Shell { no_duplicate: bool },
    Greeter,
    Exit(i32),
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Shell { no_duplicate: bool, daemonize: bool },
    Greeter,
    Help,
    Usage { command: String, why: Option<String> },
    Msg(Vec<String>),
    System(Vec<String>),
    Relaunch,
    Refresh,
    Call { target: String, line: String, print: bool },
}

pub fn dispatch(args: &[String]) -> Mode {
    let program = args.first().and_then(|a| Path::new(a).file_name()).map(|n| n.to_string_lossy().into_owned());
    let _ = NAME.set(program.filter(|n| n.starts_with("speshell")).unwrap_or_else(|| "speshell".into()));
    if std::env::var_os("SPESHELL_SOCKET").is_some_and(|s| !Path::new(&s).is_absolute()) {
        eprintln!("{}: SPESHELL_SOCKET must be an absolute path", name());
        return Mode::Exit(2);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
    Mode::Exit(match parse(args.get(1..).unwrap_or_default(), &cwd) {
        Action::Shell { no_duplicate, daemonize: false } => return Mode::Shell { no_duplicate },
        Action::Shell { no_duplicate, daemonize: true } => i32::from(!spawn_shell(no_duplicate)),
        Action::Greeter => return Mode::Greeter,
        Action::Help => {
            println!("{}", usage(""));
            0
        }
        Action::Usage { command, why } => {
            if let Some(why) = why {
                eprintln!("{}: {why}", name());
            }
            eprintln!("{}", usage(&command));
            2
        }
        Action::Msg(words) => {
            match UnixStream::connect(ipc::socket_path()).and_then(|stream| ipc::exchange(stream, &words.join(" "), Duration::from_secs(120))) {
                Ok(reply) => {
                    print!("{reply}");
                    0
                }
                Err(e) => {
                    eprintln!("{}: cannot send command: {e}", name());
                    1
                }
            }
        }
        Action::System(words) => {
            let script = paths::system_manager();
            let e = Command::new(&script).args(words).exec();
            eprintln!("{}: could not run {}: {e}", name(), script.display());
            1
        }
        Action::Relaunch => relaunch(),
        Action::Refresh => {
            let _ = ask("activity refresh");
            0
        }
        Action::Call { target, line, print } => call(&target, &line, print),
    })
}

fn usage(command: &str) -> String {
    let text = USAGE.replace("speshell", name());
    if command.is_empty() {
        return text;
    }
    let prefix = format!("{} ", name());
    text.lines()
        .map(|l| l.trim_start().trim_start_matches("usage: "))
        .filter(|l| l.strip_prefix(&prefix).and_then(|rest| rest.split(' ').next()).is_some_and(|words| words.split('|').any(|w| w == command)))
        .map(|l| format!("usage: {l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn quote(word: &str) -> String {
    let mut out = String::from('"');
    for c in word.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn absolute(path: &str, cwd: &Path) -> String {
    let mut out = PathBuf::from("/");
    for part in cwd.join(path).components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(p) => out.push(p),
            _ => {}
        }
    }
    out.display().to_string()
}

fn parse(args: &[String], cwd: &Path) -> Action {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some((&command, rest)) = words.split_first() else {
        return Action::Shell { no_duplicate: false, daemonize: false };
    };
    let usage = || Action::Usage { command: command.to_string(), why: None };
    let call = |line: String, print: bool| Action::Call { target: command.to_string(), line, print };
    match (command, rest) {
        ("help" | "-h" | "--help", _) => Action::Help,
        ("msg", rest) => Action::Msg(rest.iter().map(|s| (*s).to_string()).collect()),
        ("--greeter", []) => Action::Greeter,
        ("--greeter", _) => Action::Usage { command: String::new(), why: Some("--greeter takes nothing more".into()) },
        (c, _) if c.starts_with('-') => {
            let (mut no_duplicate, mut daemonize) = (false, false);
            for &flag in &words {
                match flag {
                    "--no-duplicate" => no_duplicate = true,
                    "-d" | "--daemonize" => daemonize = true,
                    other => return Action::Usage { command: String::new(), why: Some(format!("unknown option: {other}")) },
                }
            }
            Action::Shell { no_duplicate, daemonize }
        }
        ("relaunch", []) => Action::Relaunch,
        ("lock", []) => call("lock".into(), false),
        ("notes", []) => call("notes open".into(), false),
        ("notes", [a @ ("open" | "close" | "toggle" | "new")]) => call(format!("notes {a}"), false),
        ("launcher", []) => call("launcher open".into(), false),
        ("launcher", [a @ ("open" | "close" | "toggle")]) => call(format!("launcher {a}"), false),
        ("panel", [] | ["list"]) => call("panel list".into(), true),
        ("panel", ["close"]) => call("panel close".into(), false),
        ("panel", [a @ ("open" | "toggle"), target]) => call(format!("panel {a} {target}"), false),
        ("timer", [] | ["get"]) => call("timer get".into(), true),
        ("timer", [a @ ("start" | "add"), tail @ ..]) if !tail.is_empty() => call(format!("timer {a} {}", tail.join(" ")), false),
        ("timer", [a @ ("pause" | "resume" | "toggle" | "stop"), tail @ ..]) => {
            call(if tail.is_empty() { format!("timer {a}") } else { format!("timer {a} {}", tail.join(" ")) }, false)
        }
        ("activity", [] | ["list"]) => call("activity list".into(), true),
        ("activity", ["refresh"]) => Action::Refresh,
        ("activity", ["clear", id]) => call(format!("activity clear {}", quote(id)), false),
        ("activity", ["set", id, state, label, opt @ ..]) if opt.len() <= 3 => {
            let word = |i: usize, default: &'static str| opt.get(i).copied().filter(|w| !w.is_empty()).unwrap_or(default);
            let parts = [*id, *state, *label, word(0, ""), word(1, "info"), word(2, "neutral")];
            call(format!("activity set {}", parts.map(quote).join(" ")), false)
        }
        ("tool", [] | ["list"]) => call("tool list".into(), true),
        ("tool", [tool]) | ("tool", [tool, _]) if *tool == "list" || tool.is_empty() => usage(),
        ("tool", [tool]) => call(format!("tool {tool}"), false),
        ("tool", [tool, mode]) => call(format!("tool {tool} {mode}"), false),
        ("brightness", [] | ["get"]) => call("brightness get".into(), true),
        ("brightness", [a @ ("up" | "down" | "keyboard")]) => call(format!("brightness {a}"), false),
        ("brightness", ["set", pct]) if !pct.is_empty() && pct.bytes().all(|b| b.is_ascii_digit()) => call(format!("brightness set {pct}"), false),
        ("awake" | "touchpad" | "airplane" | "nightlight", [] | ["get"]) => call(format!("{command} get"), true),
        ("awake" | "touchpad" | "airplane" | "nightlight", [a @ ("on" | "off" | "toggle")]) => call(format!("{command} {a}"), false),
        ("theme", [] | ["get"]) => call("theme get".into(), true),
        ("theme", ["list"]) => call("theme list".into(), true),
        ("theme", [a @ ("rescan" | "open" | "close" | "toggle" | "shuffle")]) => call(format!("theme {a}"), false),
        ("theme", [a @ ("set" | "shuffle"), id]) => call(format!("theme {a} {id}"), false),
        ("wallpaper", [] | ["get"]) => call("wallpaper get".into(), true),
        ("wallpaper", ["set", path]) => call(format!("wallpaper set {}", absolute(path, cwd)), false),
        ("wallpaper", [a @ ("open" | "toggle")]) => call(format!("wallpaper {a}"), false),
        ("clipboard", [] | ["list"]) => call("clipboard list".into(), true),
        ("clipboard", [a @ ("open" | "close" | "toggle" | "clear")]) => call(format!("clipboard {a}"), false),
        ("system", rest) => Action::System(rest.iter().enumerate().filter(|(i, w)| *i > 0 || !w.is_empty()).map(|(_, w)| (*w).to_string()).collect()),
        (
            "relaunch" | "lock" | "launcher" | "notes" | "panel" | "timer" | "activity" | "tool" | "brightness" | "awake" | "touchpad" | "airplane"
            | "nightlight" | "theme" | "wallpaper" | "clipboard",
            _,
        ) => usage(),
        _ => Action::Usage { command: String::new(), why: Some(format!("unknown command: {command}")) },
    }
}

// ── Talking to the shell ──

enum Reply {
    Answer(String),
    Failed(std::io::Error),
    Missing,
    Down,
    Frozen(Option<u32>),
}

fn ask(line: &str) -> Reply {
    let Ok(stream) = UnixStream::connect(ipc::socket_path()) else { return Reply::Down };
    let pid = listener(&stream);
    match ipc::exchange(stream, line, Duration::from_secs(3)) {
        Ok(out) if out.starts_with("unknown command: ") => Reply::Missing,
        Ok(mut out) => {
            out.pop();
            Reply::Answer(out)
        }
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Reply::Frozen(pid),
        Err(e) => Reply::Failed(e),
    }
}

fn listener(stream: &UnixStream) -> Option<u32> {
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let rc = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len) };
    (rc == 0 && cred.pid > 0).then_some(cred.pid as u32)
}

fn has_display() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty())
}

fn config_invalid() -> bool {
    if !matches!(ask("config status"), Reply::Answer(s) if s == "invalid") {
        return false;
    }
    eprintln!("{}: config.ini is invalid, so Speshell is stopped until it is fixed: {}", name(), paths::config_dir().join("config.ini").display());
    true
}

fn ipc_call(target: &str, line: &str) -> Option<String> {
    let fail = |msg: String| {
        eprintln!("{}: {msg}", name());
        None
    };
    let first = ask(line);
    match first {
        Reply::Answer(reply) => return Some(reply),
        Reply::Failed(e) => return fail(format!("{target}: {e}")),
        Reply::Frozen(pid) => {
            if matches!(ask("config status"), Reply::Answer(_)) {
                return fail(format!("Speshell took too long to answer {target}"));
            }
            if !has_display() {
                return fail("Speshell stopped responding".into());
            }
            let _ = start(Some(pid));
        }
        _ if config_invalid() => return None,
        Reply::Missing => {}
        Reply::Down if !has_display() => return fail("Speshell is not running, and there is no display to start it on".into()),
        Reply::Down => drop(start(None)),
    }
    for _ in 0..60 {
        match ask(line) {
            Reply::Answer(reply) => return Some(reply),
            Reply::Down | Reply::Missing => std::thread::sleep(Duration::from_millis(50)),
            Reply::Frozen(_) | Reply::Failed(_) => break,
        }
    }
    if config_invalid() {
        return None;
    }
    if matches!(first, Reply::Missing) && matches!(ask("config status"), Reply::Answer(s) if s == "valid") {
        fail(format!("the running Speshell has no {target} target; restart it if it predates an update"))
    } else {
        fail(format!("failed to contact IPC target {target}"))
    }
}

fn call(target: &str, line: &str, print: bool) -> i32 {
    let Some(reply) = ipc_call(target, line) else { return 1 };
    if let Some(why) = reply.strip_prefix("error: ") {
        eprintln!("{}: {why}", name());
        return 1;
    }
    if print && !reply.is_empty() {
        println!("{reply}");
    }
    0
}

fn relaunch() -> i32 {
    let err = |msg: String| {
        eprintln!("{}: {msg}", name());
        1
    };
    let frozen = match ask("relaunch") {
        Reply::Answer(_) => return 0,
        Reply::Failed(e) => return err(format!("relaunch: {e}")),
        Reply::Missing => return err("the running Speshell has no relaunch; restart it if it predates an update".into()),
        _ if !has_display() => return err("Speshell is not running or stopped responding, and there is no display to start it on".into()),
        Reply::Frozen(pid) => Some(pid),
        Reply::Down => None,
    };
    i32::from(!start(frozen))
}

fn runs_as_unit() -> bool {
    let installed = std::env::current_exe().is_ok_and(|e| e.starts_with("/usr/"));
    if !installed || std::env::var_os("SPESHELL_SOCKET").is_some() {
        return false;
    }
    let state = Command::new("systemctl").args(["--user", "show", "-P", "ActiveState", "speshell.service"]).stderr(Stdio::null()).output();
    state.is_ok_and(|o| o.status.success() && !matches!(String::from_utf8_lossy(&o.stdout).trim(), "" | "inactive"))
}

fn start(frozen: Option<Option<u32>>) -> bool {
    if runs_as_unit() {
        let _ = Command::new("systemctl").args(["--user", "reset-failed", "speshell.service"]).stderr(Stdio::null()).status();
        return Command::new("systemctl").args(["--user", "restart", "speshell.service"]).status().is_ok_and(|s| s.success());
    }
    if let Some(Some(pid)) = frozen {
        eprintln!("{}: instance {pid} stopped responding; restarting it", name());
        stop(pid as libc::pid_t);
    }
    spawn_shell(true)
}

fn stop(pid: libc::pid_t) {
    let wait = |ticks: usize| {
        for _ in 0..ticks {
            if unsafe { libc::kill(pid, 0) } != 0 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    };
    if unsafe { libc::kill(pid, libc::SIGTERM) } == 0 && !wait(40) {
        unsafe { libc::kill(pid, libc::SIGKILL) };
        wait(20);
    }
}

fn spawn_shell(no_duplicate: bool) -> bool {
    if no_duplicate && instance_lock().is_some_and(|lock| lock.try_lock().is_err()) {
        return true;
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    let log = std::fs::File::create(ipc::beside_socket("log")).map_or_else(|_| Stdio::null(), Stdio::from);
    let mut shell = Command::new(exe);
    shell.args(no_duplicate.then_some("--no-duplicate")).stdin(Stdio::null()).stdout(Stdio::null()).stderr(log);
    unsafe {
        shell.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    shell.spawn().is_ok()
}

pub fn take_instance(no_duplicate: bool) -> bool {
    let Some(lock) = instance_lock() else { return true };
    if lock.try_lock().is_ok() {
        std::mem::forget(lock);
        return true;
    }
    !no_duplicate
}

fn instance_lock() -> Option<std::fs::File> {
    std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(ipc::beside_socket("lock")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_speshells_grammar() {
        let cwd = Path::new("/home/tester/pictures");
        let parse_line = |line: &str| parse(&line.split(' ').filter(|w| !w.is_empty()).map(String::from).collect::<Vec<_>>(), cwd);
        let sends = |target: &str, line: &str, print: bool| Action::Call { target: target.into(), line: line.into(), print };
        let invalid = |command: &str| Action::Usage { command: command.into(), why: None };
        for (line, expected) in [
            ("", Action::Shell { no_duplicate: false, daemonize: false }),
            ("--no-duplicate --daemonize", Action::Shell { no_duplicate: true, daemonize: true }),
            ("--greeter", Action::Greeter),
            ("help", Action::Help),
            ("relaunch", Action::Relaunch),
            ("relaunch now", invalid("relaunch")),
            ("launcher", sends("launcher", "launcher open", false)),
            ("launcher toggle", sends("launcher", "launcher toggle", false)),
            ("launcher open now", invalid("launcher")),
            ("notes", sends("notes", "notes open", false)),
            ("notes toggle", sends("notes", "notes toggle", false)),
            ("notes new", sends("notes", "notes new", false)),
            ("notes delete", invalid("notes")),
            ("lock", sends("lock", "lock", false)),
            ("panel", sends("panel", "panel list", true)),
            ("panel open clock", sends("panel", "panel open clock", false)),
            ("panel open", invalid("panel")),
            ("timer", sends("timer", "timer get", true)),
            ("timer start 10 pasta", sends("timer", "timer start 10 pasta", false)),
            ("timer start", invalid("timer")),
            ("timer pause", sends("timer", "timer pause", false)),
            ("activity set bk busy Backing", sends("activity", r#"activity set "bk" "busy" "Backing" "" "info" "neutral""#, false)),
            ("activity set bk", invalid("activity")),
            ("activity refresh", Action::Refresh),
            ("tool", sends("tool", "tool list", true)),
            ("tool record screen", sends("tool", "tool record screen", false)),
            ("tool list all", invalid("tool")),
            ("brightness set 40", sends("brightness", "brightness set 40", false)),
            ("brightness set 4o", invalid("brightness")),
            ("nightlight", sends("nightlight", "nightlight get", true)),
            ("awake toggle", sends("awake", "awake toggle", false)),
            ("airplane maybe", invalid("airplane")),
            ("theme set water", sends("theme", "theme set water", false)),
            ("theme shuffle", sends("theme", "theme shuffle", false)),
            ("wallpaper set ../walls/./sea.jpg", sends("wallpaper", "wallpaper set /home/tester/walls/sea.jpg", false)),
            ("msg config status", Action::Msg(vec!["config".into(), "status".into()])),
            ("system apply", Action::System(vec!["apply".into()])),
            ("frobnicate", Action::Usage { command: String::new(), why: Some("unknown command: frobnicate".into()) }),
        ] {
            assert_eq!(parse_line(line), expected, "{line}");
        }
        // Explicit empty args and extra args must be rejected.
        assert_eq!(parse(&["relaunch".into(), "".into(), "foo".into()], cwd), invalid("relaunch"));
        assert_eq!(parse(&["lock".into(), "".into(), "foo".into()], cwd), invalid("lock"));
        assert_eq!(parse(&["panel".into(), "".into()], cwd), invalid("panel"));
        assert_eq!(usage("awake"), "usage: speshell awake|touchpad|airplane|nightlight [get | on | off | toggle]");
        assert_eq!(usage("lock"), "usage: speshell lock");
        for label in ["", "a b", "it's fine", "#42", r#"say "hi"\"#] {
            assert_eq!(shlex::split(&quote(label)).unwrap(), [label]);
        }
        assert_eq!(quote("say \"hi\"\\"), r#""say \"hi\"\\""#);
    }
}
