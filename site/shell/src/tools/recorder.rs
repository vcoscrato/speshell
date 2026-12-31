//! A page can't record the screen.
use std::time::SystemTime;

pub const PROGRAM: &str = "gpu-screen-recorder";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Take {
    Recording,
    Clips,
}

impl Take {
    pub fn since(self) -> Option<SystemTime> {
        None
    }

    pub fn paused(self) -> bool {
        false
    }
}

/// There are none.
pub enum Active {}

pub fn find() {}

pub fn tend() {}

pub fn stop(_: Take) -> bool {
    false
}
