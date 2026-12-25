//! Programs, whose answers `desktop` has ready.
use std::{ffi::OsStr, process::Command};

pub fn command(program: impl AsRef<OsStr>) -> Command {
    Command::new(program)
}

pub fn adopt(command: Command) -> Command {
    command
}

pub fn with_pdeathsig(command: Command) -> Command {
    command
}

/// None of them runs on.
pub async fn exited(_: i32) {}

pub fn writer(stdin: std::process::ChildStdin) -> Option<std::fs::File> {
    stdin.into_inner().ok().map(Into::into)
}

pub fn pss_kb() -> u64 {
    0
}
