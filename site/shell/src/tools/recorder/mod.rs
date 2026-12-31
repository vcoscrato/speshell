//! A page can't record the screen.
use std::time::SystemTime;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Take {
    Recording,
    Clips,
}

impl Take {
    pub fn since(self) -> Option<SystemTime> {
        None
    }
}

pub fn start() {}

pub fn stop(_: Take) -> bool {
    false
}
