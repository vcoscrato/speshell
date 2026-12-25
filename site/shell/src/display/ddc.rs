//! The page's one screen takes no commands over a cable.
use std::io;

#[derive(Clone, Debug, PartialEq)]
pub struct Wire;

impl Wire {
    pub fn read(&self) -> io::Result<(u32, u32)> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn write(&self, _: u32) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

pub fn find(_: &str) -> Option<(Wire, u32, u32)> {
    None
}
