//! Following a file through inotify, on the shell's loop: its directory is watched, so a
//! file an editor replaces (writing another and renaming it over) is followed too.

use std::{
    ffi::{CString, OsStr, OsString},
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
    path::Path,
    rc::Rc,
    time::Duration,
};

use async_io::Async;

/// Runs `changed` once a burst of changes to any entry in `dir` matching `pred` (written,
/// replaced, made, or removed) has settled. Nothing happens if the directory isn't there.
pub fn matching(dir: &Path, pred: impl Fn(&OsStr) -> bool + 'static, changed: impl Fn() + 'static) {
    let Some(fd) = watch(dir) else { return };
    let changed = Rc::new(changed);
    let settle = Rc::new(slint::Timer::default());
    let _ = slint::spawn_local(async move {
        let mut buf = vec![0u8; 4096];
        loop {
            let read = fd
                .read_with(|fd| {
                    let n = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
                    if n < 0 { Err(io::Error::last_os_error()) } else { Ok(n as usize) }
                })
                .await;
            let Ok(n) = read else { return };
            if names(&buf[..n]).any(&pred) {
                let changed = changed.clone();
                settle.start(slint::TimerMode::SingleShot, Duration::from_millis(100), move || changed());
            }
        }
    });
}

/// Runs `changed` once a burst of changes to `dir`/`name` (written, replaced, made, or
/// removed) has settled. Nothing happens if the directory isn't there.
pub fn file(dir: &Path, name: OsString, changed: impl Fn() + 'static) {
    matching(dir, move |n| n == name, changed);
}

fn watch(dir: &Path) -> Option<Async<OwnedFd>> {
    let path = CString::new(dir.as_os_str().as_bytes()).ok()?;
    let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    if fd < 0 {
        return None;
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let mask = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM | libc::IN_CREATE | libc::IN_DELETE;
    if unsafe { libc::inotify_add_watch(fd.as_raw_fd(), path.as_ptr(), mask) } < 0 {
        return None;
    }
    Async::new(fd).ok()
}

/// The file names of the events in `buf`.
fn names(buf: &[u8]) -> impl Iterator<Item = &OsStr> {
    const HEADER: usize = std::mem::size_of::<libc::inotify_event>();
    let mut at = 0;
    std::iter::from_fn(move || {
        while at + HEADER <= buf.len() {
            let len = u32::from_ne_bytes(buf[at + 12..at + 16].try_into().unwrap()) as usize;
            let name = &buf[(at + HEADER).min(buf.len())..(at + HEADER + len).min(buf.len())];
            at += HEADER + len;
            if len > 0 {
                let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
                return Some(OsStr::from_bytes(&name[..end]));
            }
        }
        None
    })
}
