//! Where Speshell's files are.

use std::{os::unix::fs::DirBuilderExt, path::PathBuf};

fn env_dir(var: &str, home_rel: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(home_rel))
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| "/".into())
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

pub fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![data_home()];
    let system = std::env::var_os("XDG_DATA_DIRS").filter(|s| !s.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(std::env::split_paths(&system).filter(|p| p.is_absolute()));
    dirs
}

pub fn data_dir() -> PathBuf {
    data_home().join("speshell")
}

pub fn shell_dir() -> PathBuf {
    std::env::var_os("SPESHELL_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(option_env!("SPESHELL_DIR").unwrap_or(concat!(env!("CARGO_MANIFEST_DIR"), "/shell"))))
}

pub fn system_manager() -> PathBuf {
    let name = "speshell-system";
    std::env::current_exe().map(|exe| exe.with_file_name(name)).ok().filter(|p| p.is_file()).unwrap_or_else(|| name.into())
}

/// The local file a `file://` URL names, its %-escapes decoded; None for non-local URLs.
pub fn from_file_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    if !path.starts_with('/') {
        return None;
    }
    let raw = path.as_bytes();
    let hex = |i: usize| raw.get(i).and_then(|&b| (b as char).to_digit(16));
    let mut bytes = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        match (raw[i], hex(i + 1), hex(i + 2)) {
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

pub fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })))
}

/// `text` as a part of a web address.
pub fn url_encoded(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

pub fn own_runtime_dir() -> PathBuf {
    let dir = runtime_dir().join("speshell");
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_local_file_urls() {
        assert_eq!(from_file_url("file:///home/a%20b/icon.png?v=1#top"), Some(PathBuf::from("/home/a b/icon.png")));
        assert_eq!(from_file_url("file://localhost/tmp/x.png"), Some(PathBuf::from("/tmp/x.png")));
        assert_eq!(from_file_url("file://remote/tmp/x.png"), None);
        assert_eq!(from_file_url("https://example.com/a.png"), None);
    }
}
