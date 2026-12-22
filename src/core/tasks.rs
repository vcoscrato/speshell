//! Callbacks, batched refreshes and cancellation on the Slint event loop.
use std::{
    cell::{Cell, RefCell},
    future::poll_fn,
    rc::Rc,
    task::{Poll, Waker},
    time::Duration,
};

/// Reusable callback registry for thread-local event listeners.
pub struct Listeners<F: ?Sized = dyn Fn()>(RefCell<Vec<Rc<F>>>);

impl<F: ?Sized> Listeners<F> {
    pub const fn new() -> Self {
        Self(RefCell::new(Vec::new()))
    }

    pub fn add(&self, f: Rc<F>) {
        self.0.borrow_mut().push(f);
    }

    pub fn each(&self, mut call: impl FnMut(&F)) {
        // Drop the borrow before invoking callbacks that may register more listeners.
        let listeners = self.0.borrow().clone();
        for f in listeners {
            call(&f);
        }
    }
}

impl Listeners<dyn Fn()> {
    pub fn push(&self, f: impl Fn() + 'static) {
        self.add(Rc::new(f));
    }

    pub fn notify(&self) {
        self.each(|f| f());
    }
}

impl<F: ?Sized> Default for Listeners<F> {
    fn default() -> Self {
        Self::new()
    }
}

/// Concurrent requests during a refresh cause one more pass with the latest state.
#[derive(Default)]
pub struct Coalesce(Rc<Cell<Refresh>>);

#[derive(Clone, Copy, Default, PartialEq)]
enum Refresh {
    #[default]
    Idle,
    Queued,
    Running,
}

impl Coalesce {
    pub fn busy(&self) -> bool {
        self.0.get() != Refresh::Idle
    }

    pub fn run<F: Future<Output = ()> + 'static>(&self, work: impl FnMut() -> F + 'static) {
        self.run_then(work, || {});
    }

    /// Returns true only to the caller that started the task. The final callback
    /// runs with busy() cleared, so a view can publish both state changes.
    pub fn run_then<F: Future<Output = ()> + 'static>(&self, mut work: impl FnMut() -> F + 'static, done: impl FnOnce() + 'static) -> bool {
        if self.0.replace(Refresh::Queued) != Refresh::Idle {
            return false;
        }
        let state = self.0.clone();
        let _ = slint::spawn_local(async move {
            while state.get() == Refresh::Queued {
                state.set(Refresh::Running);
                work().await;
            }
            state.set(Refresh::Idle);
            done();
        });
        true
    }
}

/// A task on the shell's loop that ends when its handle drops: slint's own abort leaves
/// the task (and what it holds, as a bus subscription) until something wakes it.
pub struct Task(Rc<Stop>);

#[derive(Default)]
struct Stop {
    stopped: Cell<bool>,
    waker: Cell<Option<Waker>>,
}

/// Runs `f` on the loop until it ends or the handle it returns drops.
pub fn spawn(f: impl Future<Output = ()> + 'static) -> Task {
    let stop = Rc::new(Stop::default());
    let watch = stop.clone();
    let stopped = poll_fn(move |cx| {
        if watch.stopped.get() {
            return Poll::Ready(());
        }
        watch.waker.set(Some(cx.waker().clone()));
        Poll::Pending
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

/// Awaits all of `work` at once; the results keep its order.
pub async fn all<F: Future>(work: impl IntoIterator<Item = F>) -> Vec<F::Output> {
    let mut work: Vec<_> = work.into_iter().map(|f| (Box::pin(f), None)).collect();
    poll_fn(move |cx| {
        for (f, done) in work.iter_mut().filter(|(_, done)| done.is_none()) {
            if let Poll::Ready(value) = f.as_mut().poll(cx) {
                *done = Some(value);
            }
        }
        if work.iter().any(|(_, done)| done.is_none()) {
            return Poll::Pending;
        }
        Poll::Ready(work.iter_mut().filter_map(|(_, done)| done.take()).collect())
    })
    .await
}

/// Awaits `f`, giving up after `limit`.
pub async fn within<T>(limit: Duration, f: impl Future<Output = T>) -> Option<T> {
    futures_lite::future::or(async { Some(f.await) }, async {
        async_io::Timer::after(limit).await;
        None
    })
    .await
}
