//! Launching apps in isolated systemd scopes and locating binaries/terminals.

use std::{ffi::OsString, os::unix::fs::PermissionsExt, path::Path, process::Stdio, sync::OnceLock};

// Applications must inherit the session environment from before GL vendor selection.
static START_ENV: OnceLock<Vec<(OsString, OsString)>> = OnceLock::new();

pub fn keep_start_env() {
    START_ENV.get_or_init(|| std::env::vars_os().collect());
}

pub fn start_env() -> Option<&'static [(OsString, OsString)]> {
    START_ENV.get().map(Vec::as_slice)
}

pub fn run(name: &str, argv: &[String], dir: Option<&str>) {
    let safe: String = name.chars().take(160).map(|c| if c.is_ascii_alphanumeric() || "_.:".contains(c) { c } else { '_' }).collect();
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mut command = std::process::Command::new("systemd-run");
    command.args(["--user", "--scope", "--quiet", "--collect", &format!("--unit=app-speshell-{safe}-{nanos:x}"), "--"]).args(argv);
    if let Some(env) = START_ENV.get() {
        command.env_clear().envs(env.iter().cloned());
    }
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    if let Err(e) = detach(command, true) {
        eprintln!("speshell: could not start {name}: {e}");
    }
}

pub fn open(target: &str) {
    run("xdg-open", &["xdg-open".into(), target.into()], None);
}

pub fn detach(mut command: std::process::Command, quiet: bool) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    // Double-fork so the event loop reaps only the intermediate child.
    // SAFETY: only async-signal-safe calls run between fork and exec.
    unsafe {
        command.pre_exec(|| match libc::fork() {
            -1 => Err(std::io::Error::last_os_error()),
            0 => Ok(()),
            _ => libc::_exit(0),
        });
    }
    let mut command = super::adopt(command);
    command.stdin(Stdio::null());
    if quiet {
        command.stdout(Stdio::null()).stderr(Stdio::null());
    }
    command.spawn().map(drop)
}

pub fn has_command(name: &str) -> bool {
    if name.contains('/') {
        return executable(Path::new(name));
    }
    let path =
        START_ENV.get().and_then(|env| env.iter().find(|(k, _)| k == "PATH").map(|(_, v)| v.clone())).or_else(|| std::env::var_os("PATH")).unwrap_or_default();
    std::env::split_paths(&path).any(|dir| executable(&dir.join(name)))
}

fn executable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn terminal(preferred: &str, installed: impl Fn(&str) -> bool) -> Option<Vec<String>> {
    if let Some(mut cmd) = shlex::split(preferred)
        && let Some(prog) = cmd.first().filter(|name| installed(name))
    {
        let base = Path::new(prog).file_name().and_then(|n| n.to_str()).unwrap_or(prog);
        let has_sep = cmd.last().is_some_and(|a| matches!(a.as_str(), "-e" | "--" | "-x"));
        if !has_sep {
            match base {
                "xdg-terminal-exec" => {}
                "wezterm" if cmd.len() == 1 => cmd.extend(["start".into(), "--".into()]),
                "gnome-terminal" | "kgx" => cmd.push("--".into()),
                _ => cmd.push("-e".into()),
            }
        }
        return Some(cmd);
    }
    for prefix in ["xdg-terminal-exec", "kitty", "foot", "ghostty -e", "alacritty -e", "wezterm start --", "konsole -e", "gnome-terminal --", "xterm -e"] {
        if installed(prefix.split_whitespace().next()?) {
            return Some(prefix.split_whitespace().map(String::from).collect());
        }
    }
    None
}

pub fn in_terminal(name: &str, args: &[String], dir: Option<&str>) {
    if !try_terminal(name, args, dir) {
        crate::notifications::toast("No terminal found", "Set $TERMINAL or install a terminal emulator.", &[], None);
    }
}

fn try_terminal(name: &str, args: &[String], dir: Option<&str>) -> bool {
    let Some(mut argv) = terminal(&std::env::var("TERMINAL").unwrap_or_default(), has_command) else {
        return false;
    };
    argv.extend_from_slice(args);
    run(name, &argv, dir);
    true
}

pub fn edit(path: &Path) {
    let file = path.display().to_string();
    for key in ["VISUAL", "EDITOR"] {
        if let Ok(value) = std::env::var(key)
            && let Some(mut args) = shlex::split(&value)
            && args.first().is_some_and(|program| has_command(program))
        {
            args.push(file.clone());
            if try_terminal("editor", &args, None) {
                return;
            }
            break;
        }
    }
    open(&file);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_preserves_arguments_and_falls_back_to_installed_programs() {
        assert_eq!(terminal("foot --title 'A B'", |_| true).unwrap(), ["foot", "--title", "A B", "-e"]);
        assert_eq!(terminal("foot -e", |_| true).unwrap(), ["foot", "-e"]);
        assert_eq!(terminal("wezterm", |_| true).unwrap(), ["wezterm", "start", "--"]);
        assert_eq!(terminal("gnome-terminal", |_| true).unwrap(), ["gnome-terminal", "--"]);
        assert_eq!(terminal("xdg-terminal-exec", |_| true).unwrap(), ["xdg-terminal-exec"]);
        assert_eq!(terminal("missing", |t| t == "wezterm").unwrap(), ["wezterm", "start", "--"]);
        assert_eq!(terminal("", |_| true).unwrap(), ["xdg-terminal-exec"]);
        assert_eq!(terminal("", |_| false), None);
    }
}
