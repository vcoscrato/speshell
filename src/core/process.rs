//! Process lifetime, reaping and communication on the shell loop.
use async_io::Async;
use std::{
    cell::Cell,
    ffi::OsStr,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
};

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
    thread_local!(static DRIVEN: Cell<bool> = const { Cell::new(false) });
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

/// A child's stdin in blocking mode for short synchronous writes.
pub fn writer(stdin: async_process::ChildStdin) -> Option<std::fs::File> {
    let fd = OwnedFd::try_from(stdin).ok()?;
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    if flags >= 0 {
        unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK) };
    }
    Some(std::fs::File::from(fd))
}
