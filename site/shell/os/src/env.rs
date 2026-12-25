//! The environment of a session that isn't there.
pub use ::std::env::VarError;
use ::std::{
    ffi::{OsStr, OsString},
    io,
    path::PathBuf,
};

const VARS: &[(&str, &str)] = &[
    ("HOME", crate::fs::HOME),
    ("HYPRLAND_INSTANCE_SIGNATURE", "page"),
    ("LANG", "en_GB.UTF-8"),
    ("PATH", "/usr/bin"),
    ("SPESHELL_DIR", "/speshell"),
    ("TERMINAL", "terminal"),
    ("XDG_CURRENT_DESKTOP", "Hyprland"),
    ("XDG_RUNTIME_DIR", "/run/user/1000"),
];

pub fn var(name: impl AsRef<OsStr>) -> Result<String, VarError> {
    VARS.iter().find(|(n, _)| name.as_ref() == *n).map(|(_, v)| v.to_string()).ok_or(VarError::NotPresent)
}

pub fn var_os(name: impl AsRef<OsStr>) -> Option<OsString> {
    var(name).ok().map(OsString::from)
}

pub fn vars_os() -> impl Iterator<Item = (OsString, OsString)> {
    VARS.iter().map(|(name, value)| (name.into(), value.into()))
}

pub fn args_os() -> impl Iterator<Item = OsString> {
    ["speshell".into()].into_iter()
}

pub fn current_exe() -> io::Result<PathBuf> {
    Ok("/usr/bin/speshell".into())
}

pub fn split_paths(paths: &(impl AsRef<OsStr> + ?Sized)) -> impl Iterator<Item = PathBuf> {
    paths.as_ref().to_string_lossy().split(':').map(PathBuf::from).collect::<Vec<_>>().into_iter()
}
