//! Following files through inotify on the shell's loop.

use std::{
    ffi::{CString, OsStr, OsString},
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use async_io::Async;

const MASK: u32 = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM | libc::IN_CREATE | libc::IN_DELETE;

/// Runs `changed` once a burst of changes to any entry in `dir` matching `pred` has settled.
pub fn matching(dir: &Path, pred: impl Fn(&OsStr) -> bool + 'static, changed: impl Fn() + 'static) {
    if let Some(task) = watch_task(dir, pred, changed) {
        std::mem::forget(task);
    }
}

/// Like `matching`, returning a `Task` handle that cancels the watch on drop.
pub fn file_task(dir: &Path, name: OsString, changed: impl Fn() + 'static) -> Option<super::Task> {
    watch_task(dir, move |n| n == name, changed)
}

/// Runs `changed` once a burst of changes to `dir`/`name` has settled.
pub fn file(dir: &Path, name: OsString, changed: impl Fn() + 'static) {
    matching(dir, move |n| n == name, changed);
}

fn watch_task(dir: &Path, pred: impl Fn(&OsStr) -> bool + 'static, changed: impl Fn() + 'static) -> Option<super::Task> {
    let dir: PathBuf = dir.to_path_buf();
    let fd = inotify().filter(|fd| add(fd, &dir, MASK))?;
    let changed = Rc::new(changed);
    let settle = Rc::new(slint::Timer::default());
    Some(super::spawn(async move {
        let mut buf = vec![0u8; 4096];
        while let Some(n) = read(&fd, &mut buf).await {
            let (mut hit, mut ignored) = (false, false);
            for (mask, name) in events(&buf[..n]) {
                if mask & libc::IN_Q_OVERFLOW != 0 || name.is_some_and(&pred) {
                    hit = true;
                }
                if mask & libc::IN_IGNORED != 0 {
                    ignored = true;
                }
            }
            if hit {
                let changed = changed.clone();
                settle.start(slint::TimerMode::SingleShot, Duration::from_millis(100), move || changed());
            }
            if ignored && !add(&fd, &dir, MASK) {
                return;
            }
        }
    }))
}

/// Asks an inotify instance for `mask` events on `path`.
pub fn add(fd: &Async<OwnedFd>, path: &Path, mask: u32) -> bool {
    CString::new(path.as_os_str().as_bytes()).ok().is_some_and(|path| unsafe { libc::inotify_add_watch(fd.as_raw_fd(), path.as_ptr(), mask) } >= 0)
}

/// A new inotify instance on the shell's loop, watching nothing yet.
pub fn inotify() -> Option<Async<OwnedFd>> {
    let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    if fd < 0 {
        return None;
    }
    Async::new(unsafe { OwnedFd::from_raw_fd(fd) }).ok()
}

/// Waits for the next batch of events into `buf`, giving its length; None once the instance fails.
pub async fn read(fd: &Async<OwnedFd>, buf: &mut [u8]) -> Option<usize> {
    loop {
        match fd.read_with(|fd| take(fd, buf)).await {
            Ok(n) => return Some(n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
}

/// The events already queued, into `buf` without waiting: their length, zero when there are none.
pub fn queued(fd: &Async<OwnedFd>, buf: &mut [u8]) -> usize {
    take(fd.get_ref(), buf).unwrap_or(0)
}

fn take(fd: &OwnedFd, buf: &mut [u8]) -> io::Result<usize> {
    let n = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
    if n < 0 { Err(io::Error::last_os_error()) } else { Ok(n as usize) }
}

/// A batch's events: each one's mask and, for an entry of a watched directory, its name.
pub fn events(buf: &[u8]) -> impl Iterator<Item = (u32, Option<&OsStr>)> {
    const HEADER: usize = std::mem::size_of::<libc::inotify_event>();
    let mut at = 0;
    std::iter::from_fn(move || {
        if at + HEADER > buf.len() {
            return None;
        }
        let mask = u32::from_ne_bytes(buf[at + 4..at + 8].try_into().unwrap());
        let len = u32::from_ne_bytes(buf[at + 12..at + 16].try_into().unwrap()) as usize;
        let name = &buf[(at + HEADER).min(buf.len())..(at + HEADER + len).min(buf.len())];
        at += HEADER + len;
        let name = (len > 0).then(|| {
            let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
            OsStr::from_bytes(&name[..end])
        });
        Some((mask, name))
    })
}
