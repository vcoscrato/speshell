//! Where Speshell's files are.

use std::{os::unix::fs::DirBuilderExt, path::PathBuf};

fn env_dir(var: &str, home_rel: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(home_rel))
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

pub fn config_home() -> PathBuf {
    env_dir("XDG_CONFIG_HOME", ".config")
}

pub fn config_dir() -> PathBuf {
    config_home().join("speshell")
}

fn data_home() -> PathBuf {
    env_dir("XDG_DATA_HOME", ".local/share")
}

/// Desktop resources in lookup order, with the user's overrides first.
pub fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![data_home()];
    let system = std::env::var_os("XDG_DATA_DIRS").filter(|s| !s.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(std::env::split_paths(&system).filter(|p| p.is_absolute()));
    dirs
}

pub fn data_dir() -> PathBuf {
    data_home().join("speshell")
}

/// The shell's own files (themes, icons, scripts): SPESHELL_DIR at run time; else where
/// SPESHELL_DIR pointed at build time, as the package bakes /usr/share/speshell; else the
/// checkout's shell/.
pub fn shell_dir() -> PathBuf {
    std::env::var_os("SPESHELL_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(option_env!("SPESHELL_DIR").unwrap_or(concat!(env!("CARGO_MANIFEST_DIR"), "/shell"))))
}

/// Development builds keep the manager beside the shell. A standalone install
/// can also be found on PATH.
pub fn system_manager() -> PathBuf {
    let name = "speshell-system";
    std::env::current_exe().map(|exe| exe.with_file_name(name)).ok().filter(|p| p.is_file()).unwrap_or_else(|| name.into())
}

/// The tool script `name`.sh, in shell_dir()'s tools/.
pub fn tool_script(name: &str) -> PathBuf {
    shell_dir().join("tools").join(format!("{name}.sh"))
}

/// The file a file:// URL names, its %-escapes decoded; None for another kind of URL.
pub fn from_file_url(url: &str) -> Option<PathBuf> {
    let url = url.strip_prefix("file://")?.as_bytes();
    let hex = |i: usize| url.get(i).and_then(|&b| (b as char).to_digit(16));
    let mut bytes = Vec::with_capacity(url.len());
    let mut i = 0;
    while i < url.len() {
        match (url[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                bytes.push((high * 16 + low) as u8);
                i += 3;
            }
            (b, ..) => {
                bytes.push(b);
                i += 1;
            }
        }
    }
    Some(<std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(bytes).into())
}

/// The user's runtime directory: XDG_RUNTIME_DIR, or logind's /run/user/UID, never a shared
/// one like /tmp, where another user could make the directories the socket, the clipboard
/// history and the dictation logs go in, and read or replace them.
pub fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| {
        // SAFETY: getuid has no preconditions.
        PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() }))
    })
}

/// Speshell's folder in the runtime directory, for the user alone, made when missing: the IPC
/// socket, the clipboard history, the tools' recordings and logs, the touchpad's state.
pub fn own_runtime_dir() -> PathBuf {
    let dir = runtime_dir().join("speshell");
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
    dir
}
