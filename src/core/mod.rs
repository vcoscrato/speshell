//! What every part stands on.
pub mod bus;
pub mod cli;
pub mod config_error;
pub mod files;
pub mod http;
pub mod hyprland;
pub mod icon_theme;
pub mod ipc;
pub mod launch;
pub mod paths;
pub mod settings;
pub mod watch;
pub mod windows;

use std::{
    ffi::OsStr,
    os::fd::{FromRawFd, OwnedFd},
    time::Duration,
};

use async_io::Async;

/// The shell's proportional set size, in KB.
pub fn pss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/smaps_rollup")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("Pss:")).and_then(|l| l.split_whitespace().nth(1)?.parse().ok()))
        .unwrap_or(0)
}

/// A command whose exit and output are awaited on the shell's loop: async-process reaps its
/// child through a pidfd, its driver a task on the loop, so no thread waits on one. A child
/// dropped unawaited is reaped the same way, and killed first where `kill_on_drop` says so.
pub fn command(program: impl AsRef<OsStr>) -> async_process::Command {
    drive();
    async_process::Command::new(program)
}

/// `command` for a command std's builder made, for what only it can say: a process group of
/// its own, a hook before exec. Its stdin, stdout and stderr go on what this returns: async-process
/// sets them over std's (to the shell's own where none is given).
pub fn adopt(command: std::process::Command) -> async_process::Command {
    drive();
    command.into()
}

/// Stop a helper if the shell exits before it can clean up its children.
pub fn with_pdeathsig(mut cmd: std::process::Command) -> async_process::Command {
    use std::os::unix::process::CommandExt;
    // SAFETY: only the prctl syscall runs between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    adopt(cmd)
}

fn drive() {
    use std::future::Future;
    thread_local!(static DRIVEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if !DRIVEN.replace(true) {
        // Polled once here, the driver holds the reaper before the first child is made, so
        // async-process starts no thread of its own for it.
        let mut driver = Box::pin(async_process::driver());
        let _ = driver.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop()));
        let _ = slint::spawn_local(driver);
    }
}

/// Resolves once process `pid` has ended, whoever started it (as a recorder a shell before
/// this one did): a pidfd on the loop.
pub async fn exited(pid: i32) {
    // SAFETY: pidfd_open takes a pid and flags and returns a new descriptor, which is owned here.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as i32;
    if fd < 0 {
        return;
    }
    if let Ok(pidfd) = Async::new(unsafe { OwnedFd::from_raw_fd(fd) }) {
        let _ = pidfd.readable().await;
    }
}

/// A child's stdin for writes made at once, as an answer typed into a prompt: a pipe takes a
/// short line whole.
pub fn writer(stdin: async_process::ChildStdin) -> Option<std::fs::File> {
    OwnedFd::try_from(stdin).ok().map(std::fs::File::from)
}

/// A task on the shell's loop that ends when its handle drops: slint's own abort leaves
/// the task (and what it holds, as a bus subscription) until something wakes it.
pub struct Task(std::rc::Rc<Stop>);

#[derive(Default)]
struct Stop {
    stopped: std::cell::Cell<bool>,
    waker: std::cell::Cell<Option<std::task::Waker>>,
}

/// Runs `f` on the loop until it ends or the handle it returns drops.
pub fn spawn(f: impl std::future::Future<Output = ()> + 'static) -> Task {
    let stop = std::rc::Rc::new(Stop::default());
    let watch = stop.clone();
    let stopped = futures_lite::future::poll_fn(move |cx| {
        if watch.stopped.get() {
            return std::task::Poll::Ready(());
        }
        watch.waker.set(Some(cx.waker().clone()));
        std::task::Poll::Pending
    });
    // `or` polls the first future first. A dropped task must not process another ready event.
    let _ = slint::spawn_local(futures_lite::future::or(stopped, f));
    Task(stop)
}

impl Drop for Task {
    fn drop(&mut self) {
        self.0.stopped.set(true);
        if let Some(waker) = self.0.waker.take() {
            waker.wake();
        }
    }
}

/// Awaits `f`, giving up after `limit`.
pub async fn within<T>(limit: Duration, f: impl std::future::Future<Output = T>) -> Option<T> {
    futures_lite::future::or(async { Some(f.await) }, async {
        async_io::Timer::after(limit).await;
        None
    })
    .await
}
