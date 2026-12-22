//! Slint's event-loop proxy on the calloop loop. Closures posted from any thread queue
//! here and a ping wakes the loop, which runs them in order; quitting sets a flag the loop
//! reads as it wakes. This is what `slint::invoke_from_event_loop`, `slint::spawn_local`
//! and `Weak::upgrade_in_event_loop` go through.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use calloop::ping::{Ping, PingSource, make_ping};
use slint::{EventLoopError, platform::EventLoopProxy};

type Posted = Box<dyn FnOnce() + Send>;

struct Shared {
    posted: Mutex<Vec<Posted>>,
    quit: AtomicBool,
    ping: Ping,
}

#[derive(Clone)]
pub struct Proxy(Arc<Shared>);

impl Proxy {
    /// A proxy, and the source that wakes the loop when something is posted to it.
    pub fn new() -> (Proxy, PingSource) {
        let (ping, source) = make_ping().expect("event loop ping");
        (Proxy(Arc::new(Shared { posted: Mutex::new(Vec::new()), quit: AtomicBool::new(false), ping })), source)
    }

    /// Runs what was posted, in order. What those closures post runs at the next wake.
    pub fn run_posted(&self) {
        let posted = std::mem::take(&mut *self.0.posted.lock().unwrap());
        for f in posted {
            f();
        }
    }

    pub fn quitting(&self) -> bool {
        self.0.quit.load(Ordering::Acquire)
    }
}

impl EventLoopProxy for Proxy {
    fn quit_event_loop(&self) -> Result<(), EventLoopError> {
        self.0.quit.store(true, Ordering::Release);
        self.0.ping.ping();
        Ok(())
    }

    /// Kept while quitting too, though it never runs then: a wake dropped here can take its future
    /// along, inside a lock that what woke it holds and the future's drop waits for.
    fn invoke_from_event_loop(&self, event: Posted) -> Result<(), EventLoopError> {
        self.0.posted.lock().unwrap().push(event);
        self.0.ping.ping();
        Ok(())
    }
}
