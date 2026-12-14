//! Starting the apps the user opens, each in a systemd scope of its own as
//! Shell.appCommand does (as the shell's children they would land in its unit), and
//! whether a command is installed.

use std::{ffi::OsString, os::unix::fs::PermissionsExt, path::Path, process::Stdio, sync::OnceLock};

/// The environment the shell started with: the shell steers its own driver loading with
/// variables (gl::pick_vendor) that the apps it starts mustn't get.
static START_ENV: OnceLock<Vec<(OsString, OsString)>> = OnceLock::new();

/// Keeps the environment as it is now, for the apps; called before anything changes it.
pub fn keep_start_env() {
    START_ENV.get_or_init(|| std::env::vars_os().collect());
}

/// The environment captured at startup, before GL vendor selection altered it.
pub fn start_env() -> Option<&'static [(OsString, OsString)]> {
    START_ENV.get().map(Vec::as_slice)
}

/// Runs argv as an app of its own, in a systemd scope named for `name` (its desktop entry,
/// or what it opens), in the environment the shell started with: Shell.appCommand.
pub fn run(name: &str, argv: &[String], dir: Option<&str>) {
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "_.:".contains(c) { c } else { '_' }).collect();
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

/// Double-fork so the event loop reaps only the short-lived intermediate process.
/// Disconnect stdin and, when `quiet`, discard stdout and stderr too.
pub fn detach(mut command: std::process::Command, quiet: bool) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    // SAFETY: fork and _exit are async-signal-safe, as a hook between fork and exec must be.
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

/// Whether `name` is executable on the session’s original PATH.
pub fn has_command(name: &str) -> bool {
    let path =
        START_ENV.get().and_then(|env| env.iter().find(|(k, _)| k == "PATH").map(|(_, v)| v.clone())).or_else(|| std::env::var_os("PATH")).unwrap_or_default();
    std::env::split_paths(&path).any(|dir| executable(&dir.join(name)))
}

fn executable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Resolve a terminal without passing application arguments through a shell.
fn terminal(preferred: &str, installed: impl Fn(&str) -> bool) -> Option<Vec<String>> {
    if let Some(mut cmd) = shlex::split(preferred)
        && cmd.first().is_some_and(|name| installed(name))
    {
        cmd.push("-e".into());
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
    run("xdg-open", &["xdg-open".into(), file], None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_preserves_arguments_and_falls_back_to_installed_programs() {
        assert_eq!(terminal("foot --title 'A B'", |_| true).unwrap(), ["foot", "--title", "A B", "-e"]);
        assert_eq!(terminal("missing", |t| t == "wezterm").unwrap(), ["wezterm", "start", "--"]);
        assert_eq!(terminal("", |_| true).unwrap(), ["xdg-terminal-exec"]);
        assert_eq!(terminal("", |_| false), None);
    }
}
