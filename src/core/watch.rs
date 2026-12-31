//! Following a file through inotify on the shell's loop.

use std::{
    ffi::{CString, OsStr},
    fs::File,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::ffi::OsStrExt,
    },
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use async_io::Async;
use futures_lite::AsyncReadExt;

const MASK: u32 = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM | libc::IN_CREATE | libc::IN_DELETE;

/// Runs `changed` once a burst of changes to any entry in `dir` matching `pred` has settled.
pub fn matching(dir: &Path, pred: impl Fn(&OsStr) -> bool + 'static, changed: impl Fn() + 'static) {
    if let Some(task) = matching_task(dir, pred, changed) {
        std::mem::forget(task);
    }
}

/// Runs `changed` once a burst of changes to the file at `path` has settled.
pub fn file(path: &Path, changed: impl Fn() + 'static) {
    if let Some(task) = file_task(path, changed) {
        std::mem::forget(task);
    }
}

/// Like `file`, returning a `Task` handle that cancels the watch on drop.
pub fn file_task(path: &Path, changed: impl Fn() + 'static) -> Option<super::Task> {
    let name = path.file_name()?.to_os_string();
    matching_task(path.parent()?, move |n| n == name, changed)
}

/// Like `matching`, returning a `Task` handle that cancels the watch on drop.
pub fn matching_task(dir: &Path, pred: impl Fn(&OsStr) -> bool + 'static, changed: impl Fn() + 'static) -> Option<super::Task> {
    let dir: PathBuf = dir.to_path_buf();
    let mut watch = open_watch(&dir)?;
    let changed = Rc::new(changed);
    let settle = Rc::new(slint::Timer::default());
    Some(super::spawn(async move {
        let mut buf = vec![0u8; 4096];
        loop {
            let Ok(n) = watch.read(&mut buf).await else { return };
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
            if ignored && !add_watch(&watch, &dir) {
                return;
            }
        }
    }))
}

fn add_watch(watch: &impl AsRawFd, dir: &Path) -> bool {
    CString::new(dir.as_os_str().as_bytes()).is_ok_and(|path| unsafe { libc::inotify_add_watch(watch.as_raw_fd(), path.as_ptr(), MASK) } >= 0)
}

fn open_watch(dir: &Path) -> Option<Async<File>> {
    let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    if fd < 0 {
        return None;
    }
    // SAFETY: inotify_init1 returned a new descriptor that nothing else owns.
    let watch = unsafe { File::from_raw_fd(fd) };
    add_watch(&watch, dir).then(|| Async::new(watch).ok())?
}

fn events(buf: &[u8]) -> impl Iterator<Item = (u32, Option<&OsStr>)> {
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
