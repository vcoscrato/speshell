//! The environment of a session that isn't there.
pub use ::std::env::VarError;
use ::std::{
    ffi::{OsStr, OsString},
    io,
    path::PathBuf,
};

const VARS: &[(&str, &str)] = &[
    ("HOME", crate::fs::HOME),
    ("LANG", "en_GB.UTF-8"),
    ("SPESHELL_DIR", "/speshell"),
    ("XDG_CURRENT_DESKTOP", "Hyprland"),
    ("XDG_RUNTIME_DIR", "/run/user/1000"),
];

pub fn var(name: impl AsRef<OsStr>) -> Result<String, VarError> {
    VARS.iter().find(|(n, _)| name.as_ref() == *n).map(|(_, v)| v.to_string()).ok_or(VarError::NotPresent)
}

pub fn var_os(name: impl AsRef<OsStr>) -> Option<OsString> {
    var(name).ok().map(OsString::from)
}

pub fn current_exe() -> io::Result<PathBuf> {
    Ok("/usr/bin/speshell".into())
}

pub fn split_paths(paths: &(impl AsRef<OsStr> + ?Sized)) -> impl Iterator<Item = PathBuf> {
    paths.as_ref().to_string_lossy().split(':').map(PathBuf::from).collect::<Vec<_>>().into_iter()
}
