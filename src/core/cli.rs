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

pub enum Mode {
    Shell { no_duplicate: bool },
    Greeter,
    Exit(i32),
}

pub fn dispatch(args: &[String]) -> Mode {
    let program = args.first().and_then(|a| Path::new(a).file_name()).map(|n| n.to_string_lossy().into_owned());
    let _ = NAME.set(program.filter(|n| n.starts_with("speshell")).unwrap_or_else(|| "speshell".into()));
    if std::env::var_os("SPESHELL_SOCKET").is_some_and(|s| !Path::new(&s).is_absolute()) {
        eprintln!("{}: SPESHELL_SOCKET must be an absolute path", name());
        return Mode::Exit(2);
    }
    let words: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    let Some((&command, rest)) = words.split_first() else { return Mode::Shell { no_duplicate: false } };
    Mode::Exit(match command {
        "help" | "-h" | "--help" => {
            println!("{}", help());
            0
        }
        "msg" => message(&rest.join(" ")),
        "system" => {
            let script = paths::system_manager();
            let e = Command::new(&script).args(rest).exec();
            eprintln!("{}: could not run {}: {e}", name(), script.display());
            1
        }
        "relaunch" if rest.is_empty() => relaunch(),
        "--greeter" if rest.is_empty() => return Mode::Greeter,
        _ if command.starts_with('-') => {
            let (mut no_duplicate, mut daemonize) = (false, false);
            for word in words {
                match word {
                    "--no-duplicate" => no_duplicate = true,
                    "-d" | "--daemonize" => daemonize = true,
                    _ => return Mode::Exit(refuse(&format!("unexpected option: {word}"))),
                }
            }
            if !daemonize {
                return Mode::Shell { no_duplicate };
            }
            i32::from(!spawn_shell(no_duplicate))
        }
        _ => match ipc::COMMANDS.iter().find(|c| c.name == command) {
            Some(ipc::Command { usage, alone: Some(alone), .. }) => call(command, usage, if rest.is_empty() { std::slice::from_ref(alone) } else { rest }),
            _ => refuse(&format!("unknown command: {command}")),
        },
    })
}

fn help() -> String {
    let bin = name();
    let mut lines = vec![format!("usage: {bin} [--no-duplicate] [--daemonize]")];
    lines.extend(["--greeter", "help", "msg [COMMAND...]", "system [COMMAND...]"].map(|line| format!("       {bin} {line}")));
    lines.extend(ipc::COMMANDS.iter().filter(|c| c.alone.is_some()).map(|c| format!("       {bin} {} {}", c.name, c.usage).trim_end().to_string()));
    lines.join("\n")
}

fn refuse(why: &str) -> i32 {
    eprintln!("{}: {why}\n{}", name(), help());
    2
}

/// The shell has another working directory, so it needs whole paths.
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

/// Sends `command` and prints the answer to a question. What was done shows on screen.
fn call(command: &str, usage: &str, words: &[&str]) -> i32 {
    let line = match (command, words) {
        ("wallpaper", ["set", path]) => format!("wallpaper set {}", absolute(path, &std::env::current_dir().unwrap_or_default())),
        _ => format!("{command} {}", words.join(" ")),
    };
    let Some(reply) = ipc_call(command, &line) else { return 1 };
    if let Some(why) = reply.strip_prefix("error: ") {
        eprintln!("{}: {why}", name());
        return 1;
    }
    if reply.starts_with("usage: ") {
        eprintln!("{}", format!("usage: {} {command} {usage}", name()).trim_end());
        return 2;
    }
    if matches!(words[0], "" | "get" | "list" | "status") && !matches!(reply.as_str(), "" | "ok") {
        println!("{reply}");
    }
    0
}

/// Sends `line` as it is and prints whatever comes back.
fn message(line: &str) -> i32 {
    match UnixStream::connect(ipc::socket_path()).and_then(|stream| ipc::exchange(stream, line, Duration::from_secs(120))) {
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
    fn paths_become_whole() {
        assert_eq!(absolute("../walls/./sea.jpg", Path::new("/home/tester/pictures")), "/home/tester/walls/sea.jpg");
        assert_eq!(absolute("/srv/sea.jpg", Path::new("/home/tester")), "/srv/sea.jpg");
    }
}
