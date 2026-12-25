//! What the shell finds as `std` in the browser, and as the crates that reach the system on their own: the
//! real std, but with its files in memory, the browser's clock, and no processes, threads or environment.
pub use ::std::*;

mod disk;
pub mod env;
pub mod fs;
pub mod net;
pub mod process;
pub mod unix;

pub use disk::WebPath;
pub use futures_lite::future::block_on;
pub use net::Async;
// async-process
pub use process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};

pub mod time {
    pub use ::std::time::Duration;
    pub use web_time::{Instant, SystemTime, SystemTimeError, UNIX_EPOCH};

    /// For what knows only std's.
    pub fn plain(time: SystemTime) -> ::std::time::SystemTime {
        ::std::time::UNIX_EPOCH + time.duration_since(UNIX_EPOCH).unwrap_or_default()
    }
}

pub mod os {
    pub use crate::unix;

    /// Numbers with nothing open behind them.
    pub mod fd {
        use crate::net::Async;

        pub struct OwnedFd(i32);

        pub trait AsRawFd {
            fn as_raw_fd(&self) -> i32;
        }

        impl AsRawFd for OwnedFd {
            fn as_raw_fd(&self) -> i32 {
                self.0
            }
        }

        impl AsRawFd for Async<OwnedFd> {
            fn as_raw_fd(&self) -> i32 {
                self.get_ref().0
            }
        }

        pub trait FromRawFd {
            unsafe fn from_raw_fd(fd: i32) -> Self;
        }

        impl FromRawFd for OwnedFd {
            unsafe fn from_raw_fd(fd: i32) -> OwnedFd {
                OwnedFd(fd)
            }
        }
    }
}

pub mod io {
    pub use crate::net::{UnixStream as PipeReader, UnixStream as PipeWriter};
    pub use ::std::io::*;

    pub fn pipe() -> Result<(PipeReader, PipeWriter)> {
        PipeReader::pair()
    }
}

/// One thread is all there is, so what one would do is done at once.
pub mod thread {
    pub use ::std::thread::{LocalKey, panicking};

    pub fn spawn<T>(f: impl FnOnce() -> T) {
        f();
    }
}

// async-io
pub struct Timer;

impl Timer {
    pub fn after(wait: ::std::time::Duration) -> impl Future<Output = ()> + Send {
        Alone(Box::pin(Timer::wait(wait)))
    }

    async fn wait(wait: ::std::time::Duration) {
        use ::std::{cell::Cell, future::poll_fn, rc::Rc, task::Poll, task::Waker};
        let (done, waker) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(None::<Waker>)));
        let timer = i_slint_core::timers::Timer::default();
        timer.start(i_slint_core::timers::TimerMode::SingleShot, wait, {
            let (done, waker) = (done.clone(), waker.clone());
            move || {
                done.set(true);
                waker.take().map(Waker::wake);
            }
        });
        poll_fn(|cx| {
            waker.set(Some(cx.waker().clone()));
            if done.get() { Poll::Ready(()) } else { Poll::Pending }
        })
        .await;
    }
}

/// Something for this thread alone, which is the only one, as what may go to others.
struct Alone<F>(::std::pin::Pin<Box<F>>);

unsafe impl<F> Send for Alone<F> {}

impl<F: Future> Future for Alone<F> {
    type Output = F::Output;
    fn poll(mut self: ::std::pin::Pin<&mut Self>, cx: &mut ::std::task::Context) -> ::std::task::Poll<F::Output> {
        self.0.as_mut().poll(cx)
    }
}

// blocking
pub async fn unblock<T>(f: impl FnOnce() -> T) -> T {
    f()
}

// tempfile
pub use fs::{NamedTempFile, PersistError};

// libc
pub unsafe fn getuid() -> u32 {
    1000
}

/// What only runs in a new process, of which there are none.
pub unsafe fn fork() -> i32 {
    -1
}
pub unsafe fn _exit(_: i32) -> ! {
    unreachable!("nothing forked")
}
#[allow(non_camel_case_types)]
pub type pid_t = i32;
pub unsafe fn kill(id: i32, _: i32) -> i32 {
    process::stop(id)
}
pub const PR_SET_PDEATHSIG: i32 = 1;
pub const SIGINT: i32 = 2;
pub const SIGTERM: i32 = 15;

/// The kernel's news of its devices, of which there are none.
#[allow(non_camel_case_types)]
pub struct sockaddr_nl {
    pub nl_family: u16,
    pub nl_groups: u32,
}
#[allow(non_camel_case_types)]
pub type socklen_t = u32;
pub unsafe fn socket(_: i32, _: i32, _: i32) -> i32 {
    3
}
pub unsafe fn bind(_: i32, _: *const sockaddr_nl, _: socklen_t) -> i32 {
    0
}
pub unsafe fn recv(_: i32, _: *mut u8, _: usize, _: i32) -> isize {
    -1
}
pub const AF_NETLINK: i32 = 16;
pub const SOCK_DGRAM: i32 = 2;
pub const SOCK_CLOEXEC: i32 = 0o2000000;
pub const SOCK_NONBLOCK: i32 = 0o4000;
pub const NETLINK_KOBJECT_UEVENT: i32 = 15;
pub const MSG_DONTWAIT: i32 = 0x40;

pub const AT_FDCWD: i32 = -100;
pub const RENAME_NOREPLACE: u32 = 1;

/// Moves a file where there is none; -1 where there is.
pub unsafe fn renameat2(_: i32, from: *const ffi::c_char, _: i32, to: *const ffi::c_char, _: u32) -> i32 {
    let path = |p| unsafe { ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned();
    let (from, to) = (path(from), path(to));
    if fs::metadata(&to).is_ok() || fs::rename(from, to).is_err() { -1 } else { 0 }
}

// smithay-client-toolkit
pub mod shell {
    pub mod wlr_layer {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct Anchor(u8);

        impl Anchor {
            pub const TOP: Anchor = Anchor(1);
            pub const BOTTOM: Anchor = Anchor(2);
            pub const LEFT: Anchor = Anchor(4);
            pub const RIGHT: Anchor = Anchor(8);

            pub const fn empty() -> Anchor {
                Anchor(0)
            }

            pub const fn all() -> Anchor {
                Anchor(15)
            }

            pub fn contains(self, other: Anchor) -> bool {
                self.0 & other.0 == other.0
            }
        }

        impl ::std::ops::BitOr for Anchor {
            type Output = Anchor;
            fn bitor(self, other: Anchor) -> Anchor {
                Anchor(self.0 | other.0)
            }
        }

        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub enum Layer {
            Background,
            Bottom,
            Top,
            Overlay,
        }

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum KeyboardInteractivity {
            None,
            Exclusive,
            OnDemand,
        }
    }
}
