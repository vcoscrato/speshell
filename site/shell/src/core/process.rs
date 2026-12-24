//! Programs, whose answers `desktop` has ready.
use std::{ffi::OsStr, process::Command};

pub fn command(program: impl AsRef<OsStr>) -> Command {
    Command::new(program)
}
