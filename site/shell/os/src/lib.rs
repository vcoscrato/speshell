//! What the shell finds as `std` in the browser, and as the crates that reach the system on their own: the
//! real std, but with its files in memory, the browser's clock, and no processes, threads or environment.
pub use ::std::*;

mod disk;
pub mod env;
pub mod fs;
pub mod process;
pub mod unix;

pub use disk::WebPath;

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
    pub async fn after(wait: ::std::time::Duration) {
        use ::std::{cell::Cell, future::poll_fn, rc::Rc, task::Poll, task::Waker};
        let (done, waker) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(None::<Waker>)));
        let timer = slint::Timer::default();
        timer.start(slint::TimerMode::SingleShot, wait, {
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
