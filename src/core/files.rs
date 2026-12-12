//! Small state files. Readers (including inotify clients) only see complete writes.

use std::{
    fs,
    io::{self, Write},
    path::Path,
};

use tempfile::NamedTempFile;

/// Stage beside the destination so the final rename stays on one filesystem.
/// The file starts private and is removed automatically on any error.
pub fn stage(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<NamedTempFile> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let mut file = NamedTempFile::new_in(dir)?;
    file.write_all(bytes.as_ref())?;
    Ok(file)
}

pub fn write_atomic(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    stage(path, bytes)?.persist(path)?;
    Ok(())
}

/// Seed a missing file without replacing one another writer just created.
pub fn write_new(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    stage(path, bytes)?.persist_noclobber(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn private_replacements_do_not_overwrite_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes/one.txt");
        write_new(&path, "first").unwrap();
        let sibling = path.with_extension("part");
        fs::write(&sibling, "unrelated").unwrap();
        let before = fs::File::open(&path).unwrap();
        write_atomic(&path, "second").unwrap();
        assert_eq!(io::read_to_string(before).unwrap(), "first");
        assert_eq!(fs::read_to_string(&path).unwrap(), "second");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::read_to_string(sibling).unwrap(), "unrelated");
    }

    #[test]
    fn failed_creation_does_not_replace_or_leave_a_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.ini");
        write_new(&path, "mine").unwrap();
        assert_eq!(write_new(&path, "example").unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
