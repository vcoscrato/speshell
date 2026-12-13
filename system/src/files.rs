//! Atomic writes for modules, home links and the per-machine journal.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::Path,
};

pub fn valid_target(path: &Path) -> bool {
    path.is_absolute()
        && path.file_name().is_some()
        && path.as_os_str().as_encoded_bytes().split(|&b| b == b'/').skip(1).all(|p| !matches!(p, b"" | b"." | b"..") && !p.contains(&0))
}

pub fn hash(path: &Path) -> Result<String> {
    let mut digest = Sha256::new();
    io::copy(&mut fs::File::open(path).with_context(|| path.display().to_string())?, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}

pub fn linked(target: &Path, source: &Path) -> bool {
    matches!((target.metadata(),source.metadata()),(Ok(a),Ok(b)) if (a.dev(),a.ino())==(b.dev(),b.ino()))
}

pub fn managed(path: &Path, config: &Path) -> bool {
    fs::read_link(path).ok().is_some_and(|link| {
        let link = path.parent().unwrap().join(link);
        std::path::absolute(link).is_ok_and(|p| p.starts_with(config) && !p.components().any(|v| v == std::path::Component::ParentDir))
    })
}

pub fn link(source: &Path, target: &Path) -> Result<()> {
    let dir = target.parent().context("missing parent")?;
    fs::create_dir_all(dir)?;
    let tmp = tempfile::tempdir_in(dir)?;
    let staged = tmp.path().join("link");
    symlink(source, &staged)?;
    fs::rename(staged, target).with_context(|| target.display().to_string())
}

pub fn write(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let parent = path.parent().context("missing parent")?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().set_permissions(fs::Permissions::from_mode(mode))?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

pub fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let path = path.canonicalize()?;
    ensure!(path.is_file(), "{} is not a file", path.display());
    write(&path, bytes, path.metadata()?.mode() & 0o777)
}
