//! std's Path reaches the disk on its own, so the build renames those calls to these.
use crate::fs::{self, DirEntry, File, Metadata};
use ::std::{
    io,
    path::{Path, PathBuf},
};

pub trait WebPath {
    fn web_metadata(&self) -> io::Result<Metadata>;

    fn web_symlink_metadata(&self) -> io::Result<Metadata> {
        self.web_metadata()
    }
    fn web_exists(&self) -> bool {
        self.web_metadata().is_ok()
    }
    fn web_is_file(&self) -> bool {
        self.web_metadata().is_ok_and(|m| m.is_file())
    }
    fn web_is_dir(&self) -> bool {
        self.web_metadata().is_ok_and(|m| m.is_dir())
    }
    fn web_is_absolute(&self) -> bool
    where
        Self: AsRef<Path>,
    {
        self.as_ref().has_root()
    }
    fn web_canonicalize(&self) -> io::Result<PathBuf>
    where
        Self: AsRef<Path>,
    {
        fs::canonicalize(self)
    }
}

impl WebPath for Path {
    fn web_metadata(&self) -> io::Result<Metadata> {
        fs::metadata(self)
    }
}

impl WebPath for DirEntry {
    fn web_metadata(&self) -> io::Result<Metadata> {
        fs::metadata(self.path())
    }
}

impl WebPath for File {
    fn web_metadata(&self) -> io::Result<Metadata> {
        self.metadata()
    }
}

impl WebPath for Metadata {
    fn web_metadata(&self) -> io::Result<Metadata> {
        Ok(self.clone())
    }
}
