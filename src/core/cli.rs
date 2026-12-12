//! The `speshell` command: Speshell's grammar, with its output and exit codes, answered over
//! the shell's IPC socket, which starts the shell when none runs and starts it over when it
//! froze. Run with no command it is the shell; `--greeter` makes it
//! the login screen, and `msg` speaks the IPC verbs as they are.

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

/// What the command is called by: `speshell` once installed under that name.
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
       speshell lock
       speshell panel [list | open NAME | toggle NAME | close]
       speshell timer [get | start LENGTH [NAME] | add LENGTH [NAME] | pause|resume|toggle|stop [NAME]]
       speshell activity [list | set ID STATE LABEL [DETAIL] [ICON] [TONE] | clear ID | refresh]
       speshell tool [list | NAME [MODE]]
       speshell brightness [get | up | down | set PERCENT | keyboard]
       speshell awake|touchpad|airplane|nightlight [get | on | off | toggle]
       speshell theme [get | list | set ID | shuffle [ID] | rescan | open | close | toggle]
       speshell wallpaper [get | set PATH | open | toggle]
       speshell system [COMMAND...]   (speshell system help)";

/// What `main` goes on to do.
pub enum Mode {
    Shell { no_duplicate: bool },
    Greeter,
    Exit(i32),
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Shell {
        no_duplicate: bool,
        daemonize: bool,
    },
    Greeter,
    Help,
    /// The usage of a command (all of it for ""), after a word on what was wrong.
    Usage {
        command: String,
        why: Option<String>,
    },
    Msg(Vec<String>),
    System(Vec<String>),
    Relaunch,
    /// `activity refresh`: asked of a running shell only.
    Refresh,
    /// An IPC line for the part `target`; its reply printed when `print`.
    Call {
        target: String,
        line: String,
        print: bool,
    },
}

/// Reads the command line and does what it asks, but for running the shell or the login
/// screen, which it leaves to `main`.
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
            let script = paths::shell_dir().join("system/speshell-system");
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

/// The usage of `command`, or all of it.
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

/// A word for `activity`'s parser, which takes double quotes and backslashes; IPC is a line.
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

/// `path` made absolute without following links, as `realpath -s`.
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

/// The command line after the program's name.
fn parse(args: &[String], cwd: &Path) -> Action {
    let Some(command) = args.first().map(String::as_str) else { return Action::Shell { no_duplicate: false, daemonize: false } };
    let usage = || Action::Usage { command: command.to_string(), why: None };
    let call = |line: String, print: bool| Action::Call { target: command.to_string(), line, print };
    match command {
        "help" | "-h" | "--help" => return Action::Help,
        "msg" => return Action::Msg(args[1..].to_vec()),
        "--greeter" if args.len() == 1 => return Action::Greeter,
        "--greeter" => return Action::Usage { command: String::new(), why: Some("--greeter takes nothing more".into()) },
        c if c.starts_with('-') => {
            let (mut no_duplicate, mut daemonize) = (false, false);
            for flag in args {
                match flag.as_str() {
                    "--no-duplicate" => no_duplicate = true,
                    "-d" | "--daemonize" => daemonize = true,
                    other => return Action::Usage { command: String::new(), why: Some(format!("unknown option: {other}")) },
                }
            }
            return Action::Shell { no_duplicate, daemonize };
        }
        _ => {}
    }
    // The command's action, "" when none (or empty), and how many words follow it.
    let action = args.get(1).map_or("", String::as_str);
    let rest = args.get(2..).unwrap_or_default();
    let takes = |least: usize, most: usize| (least..=most).contains(&rest.len());
    let or = |default: &'static str| if action.is_empty() { default } else { action };
    match command {
        "relaunch" if action.is_empty() => Action::Relaunch,
        "lock" if action.is_empty() => call("lock".into(), false),
        "launcher" if takes(0, 0) => match or("open") {
            a @ ("open" | "close" | "toggle") => call(format!("launcher {a}"), false),
            _ => usage(),
        },
        "panel" => match or("list") {
            "list" if takes(0, 0) => call("panel list".into(), true),
            "close" if takes(0, 0) => call("panel close".into(), false),
            a @ ("open" | "toggle") if takes(1, 1) => call(format!("panel {a} {}", rest[0]), false),
            _ => usage(),
        },
        "timer" => match or("get") {
            "get" if takes(0, 0) => call("timer get".into(), true),
            a @ ("start" | "add") if !rest.is_empty() => call(format!("timer {a} {}", rest.join(" ")), false),
            a @ ("pause" | "resume" | "toggle" | "stop") => call(format!("timer {a} {}", rest.join(" ")).trim_end().to_string(), false),
            _ => usage(),
        },
        "activity" => match or("list") {
            "list" if takes(0, 0) => call("activity list".into(), true),
            "set" if takes(3, 6) => {
                let word = |i: usize, default: &str| rest.get(i).filter(|w| !w.is_empty()).map_or(default.to_string(), String::clone);
                let words = [rest[0].clone(), rest[1].clone(), rest[2].clone(), word(3, ""), word(4, "info"), word(5, "neutral")];
                call(format!("activity set {}", words.map(|w| quote(&w)).join(" ")), false)
            }
            "clear" if takes(1, 1) => call(format!("activity clear {}", quote(&rest[0])), false),
            "refresh" if takes(0, 0) => Action::Refresh,
            _ => usage(),
        },
        "tool" => match or("list") {
            "list" if takes(0, 0) => call("tool list".into(), true),
            "list" => usage(),
            tool if takes(0, 1) => call(format!("tool {tool} {}", rest.first().map_or("", String::as_str)).trim_end().to_string(), false),
            _ => usage(),
        },
        "brightness" => match or("get") {
            "get" if takes(0, 0) => call("brightness get".into(), true),
            a @ ("up" | "down" | "keyboard") if takes(0, 0) => call(format!("brightness {a}"), false),
            "set" if takes(1, 1) && !rest[0].is_empty() && rest[0].bytes().all(|b| b.is_ascii_digit()) => call(format!("brightness set {}", rest[0]), false),
            _ => usage(),
        },
        "awake" | "touchpad" | "airplane" | "nightlight" if takes(0, 0) => match or("get") {
            "get" => call(format!("{command} get"), true),
            a @ ("on" | "off" | "toggle") => call(format!("{command} {a}"), false),
            _ => usage(),
        },
        "theme" => match or("get") {
            a @ ("get" | "list") if takes(0, 0) => call(format!("theme {a}"), true),
            a @ ("rescan" | "open" | "close" | "toggle") if takes(0, 0) => call(format!("theme {a}"), false),
            "set" if takes(1, 1) => call(format!("theme set {}", rest[0]), false),
            "shuffle" if takes(0, 1) => call(format!("theme shuffle {}", rest.first().map_or("", String::as_str)).trim_end().to_string(), false),
            _ => usage(),
        },
        "wallpaper" => match or("get") {
            "get" if takes(0, 0) => call("wallpaper get".into(), true),
            "set" if takes(1, 1) => call(format!("wallpaper set {}", absolute(&rest[0], cwd)), false),
            a @ ("open" | "toggle") if takes(0, 0) => call(format!("wallpaper {a}"), false),
            _ => usage(),
        },
        "system" => Action::System(args[1..].iter().enumerate().filter(|(i, w)| *i > 0 || !w.is_empty()).map(|(_, w)| w.clone()).collect()),
        "relaunch" | "lock" | "launcher" | "awake" | "touchpad" | "airplane" | "nightlight" => usage(),
        _ => Action::Usage { command: String::new(), why: Some(format!("unknown command: {command}")) },
    }
}

// ── Talking to the shell ──

enum Reply {
    Answer(String),
    Failed(std::io::Error),
    /// The shell runs, without that command: its part isn't up, as before config.ini is valid.
    Missing,
    /// Nothing listens on the socket.
    Down,
    /// It took the connection and never answered; the process that listens, when known.
    Frozen(Option<u32>),
}

/// Asks the shell, giving it three seconds.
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

/// The process listening on the socket: the kernel answers for it even while it is frozen.
fn listener(stream: &UnixStream) -> Option<u32> {
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: SO_PEERCRED fills a ucred of the length given.
    let rc = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len) };
    (rc == 0 && cred.pid > 0).then_some(cred.pid as u32)
}

fn has_display() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty())
}

/// Says so when the running shell has stopped on an invalid config.ini.
fn config_invalid() -> bool {
    if !matches!(ask("config status"), Reply::Answer(s) if s == "invalid") {
        return false;
    }
    eprintln!("{}: config.ini is invalid, so Speshell is stopped until it is fixed: {}", name(), paths::config_dir().join("config.ini").display());
    true
}

/// Asks the shell, starting it when none runs or it froze, and waiting for the command when
/// its part isn't up yet; says why when there is no answer.
fn ipc_call(target: &str, line: &str) -> Option<String> {
    let first = ask(line);
    match first {
        Reply::Answer(reply) => return Some(reply),
        Reply::Failed(e) => {
            eprintln!("{}: {target}: {e}", name());
            return None;
        }
        Reply::Frozen(pid) => {
            // A busy shell may answer a moment later: ask it something harmless once more
            // before starting it over, rather than send the call twice.
            if matches!(ask("config status"), Reply::Answer(_)) {
                eprintln!("{}: Speshell took too long to answer {target}", name());
                return None;
            }
            // From a console there is no display to start one on.
            if !has_display() {
                eprintln!("{}: Speshell stopped responding", name());
                return None;
            }
            let _ = start(Some(pid));
        }
        _ if config_invalid() => return None,
        // It runs, and its parts come once config.ini has loaded: wait for them.
        Reply::Missing => {}
        Reply::Down if !has_display() => {
            eprintln!("{}: Speshell is not running, and there is no display to start it on", name());
            return None;
        }
        Reply::Down => {
            let _ = start(None);
        }
    }
    for _ in 0..60 {
        match ask(line) {
            Reply::Answer(reply) => return Some(reply),
            Reply::Down | Reply::Missing => {}
            // It may already have run. Never repeat a toggle or start on a lost reply.
            Reply::Frozen(_) | Reply::Failed(_) => break,
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if config_invalid() {
        return None;
    }
    if matches!(first, Reply::Missing) && matches!(ask("config status"), Reply::Answer(s) if s == "valid") {
        eprintln!("{}: the running Speshell has no {target} target; restart it if it predates an update", name());
    } else {
        eprintln!("{}: failed to contact IPC target {target}", name());
    }
    None
}

/// Prints the reply when asked to; a reply of "error: WHY" fails with WHY.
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

/// Has the running shell relaunch itself, as from the Power panel; starts one over when it
/// froze, or one when none runs.
fn relaunch() -> i32 {
    let frozen = match ask("relaunch") {
        Reply::Answer(_) => return 0,
        Reply::Failed(e) => {
            eprintln!("{}: relaunch: {e}", name());
            return 1;
        }
        Reply::Missing => {
            eprintln!("{}: the running Speshell has no relaunch; restart it if it predates an update", name());
            return 1;
        }
        _ if !has_display() => {
            eprintln!("{}: Speshell is not running or stopped responding, and there is no display to start it on", name());
            return 1;
        }
        Reply::Frozen(pid) => Some(pid),
        Reply::Down => None,
    };
    i32::from(!start(frozen))
}

/// Whether speshell.service runs this shell: the installed one, on its own socket, with the
/// unit running, starting or failed rather than never started.
fn runs_as_unit() -> bool {
    let installed = std::env::current_exe().is_ok_and(|e| e.starts_with("/usr/"));
    if !installed || std::env::var_os("SPESHELL_SOCKET").is_some() {
        return false;
    }
    let state = Command::new("systemctl").args(["--user", "show", "-P", "ActiveState", "speshell.service"]).stderr(Stdio::null()).output();
    state.is_ok_and(|o| o.status.success() && !matches!(String::from_utf8_lossy(&o.stdout).trim(), "" | "inactive"))
}

/// Starts the shell, or starts it over when it froze (`frozen`, with the process that
/// stopped answering): through the unit when that runs it, which stops a frozen one itself,
/// else as a process of its own.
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

/// A moment for a frozen shell to exit, then SIGKILL.
fn stop(pid: libc::pid_t) {
    // SAFETY: plain signals to a process id.
    unsafe {
        if libc::kill(pid, libc::SIGTERM) != 0 {
            return;
        }
        for _ in 0..40 {
            if libc::kill(pid, 0) != 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        libc::kill(pid, libc::SIGKILL);
        // Its lock goes with it: a moment, so the shell started next can take it.
        for _ in 0..20 {
            if libc::kill(pid, 0) != 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Starts the shell in a session of its own, its output in a log beside its socket; with
/// `no_duplicate`, none when one runs already, whose log stays as it is.
fn spawn_shell(no_duplicate: bool) -> bool {
    if no_duplicate && instance_lock().is_some_and(|lock| !lock_free(&lock)) {
        return true;
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    let log = std::fs::File::create(ipc::beside_socket("log")).map_or_else(|_| Stdio::null(), Stdio::from);
    let mut shell = Command::new(exe);
    shell.args(no_duplicate.then_some("--no-duplicate")).stdin(Stdio::null()).stdout(Stdio::null()).stderr(log);
    // SAFETY: setsid is async-signal-safe; the shell outlives the command that started it.
    unsafe {
        shell.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    shell.spawn().is_ok()
}

/// Takes the shell's lock for as long as it runs. False when another shell holds it and
/// this one is not to run beside it.
pub fn take_instance(no_duplicate: bool) -> bool {
    let Some(lock) = instance_lock() else { return true };
    if lock_free(&lock) {
        // Held until the process ends.
        std::mem::forget(lock);
        return true;
    }
    !no_duplicate
}

fn instance_lock() -> Option<std::fs::File> {
    std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(ipc::beside_socket("lock")).ok()
}

/// Takes `lock` when no other shell holds it, for as long as the file stays open.
fn lock_free(lock: &std::fs::File) -> bool {
    // SAFETY: flock on a descriptor of our own.
    unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The grammar: each command line, and the IPC line it sends, whether its
    /// reply prints, or the usage it fails with.
    #[test]
    fn reads_speshells_grammar() {
        let cwd = Path::new("/home/tester/pictures");
        let parse = |line: &str| parse(&line.split(' ').filter(|w| !w.is_empty()).map(String::from).collect::<Vec<_>>(), cwd);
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
            assert_eq!(parse(line), expected, "{line}");
        }
        assert_eq!(usage("awake"), "usage: speshell awake|touchpad|airplane|nightlight [get | on | off | toggle]");
        assert_eq!(usage("lock"), "usage: speshell lock");
        assert_eq!(quote("say \"hi\"\\"), r#""say \"hi\"\\""#);
    }
}
