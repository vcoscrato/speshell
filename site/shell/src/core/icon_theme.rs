//! The apps' icons: drawings of the site's own, among its files.
use std::path::{Path, PathBuf};

use super::pictures::{self, Decoded};

pub fn start() {}

pub fn find(name: &str, _: u32, _: Option<&Path>) -> Option<PathBuf> {
    let path = if name.starts_with('/') { name.into() } else { Path::new("/usr/share/icons").join(format!("{name}.svg")) };
    std::fs::metadata(&path).is_ok().then_some(path)
}

pub fn load(name: &str, size: u32, extra: Option<&Path>, max: u32) -> Option<Decoded> {
    pictures::decode_file(&find(name, size, extra)?, max)
}
