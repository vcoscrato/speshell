//! Records a screen or an area of it: all of it to a file, or only the last seconds in memory, to save a clip of when asked.
//! What films and encodes is `worker`, a process of its own, so that it goes on while Speshell restarts. The panels, the
//! notes and the chips stay on the screen but aren't in the video, unless the settings want them.

mod encoder;
mod reel;
pub(crate) mod worker;

use std::{
    cell::RefCell,
    fs,
    io::{self, Write},
    os::{
        fd::OwnedFd,
        unix::net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    rc::Rc,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime},
};

use async_channel::{Receiver, Sender};
use async_io::Async;
use futures_lite::{AsyncBufReadExt, StreamExt, io::BufReader};

use super::{basename, capture, preview, sync_all, toast_open};
use crate::core::{self, Task, compositor, launch, paths, settings};
use crate::{
    notifications,
    platform::{self, film::Area},
};
use worker::{Ask, News, Order};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Take {
    Recording,
    /// The last [`KEPT`] seconds, over and over.
    Clips,
}

/// Seconds in a clip.
pub const KEPT: u32 = 30;

/// How long a recorder has to hold still, which it does within a picture or two.
const HOLDS: Duration = Duration::from_millis(200);

/// A recorder at work.
#[derive(Clone)]
struct Active {
    take: Take,
    started_at: SystemTime,
    socket: Rc<Async<UnixStream>>,
    held: Receiver<()>,
    _watch: Rc<Task>,
}

thread_local! {
    static AT_WORK: RefCell<Vec<Active>> = const { RefCell::new(Vec::new()) };
}

impl Take {
    fn socket(self) -> PathBuf {
        paths::own_runtime_dir().join(if self == Take::Recording { "recording.sock" } else { "clips.sock" })
    }

    pub fn since(self) -> Option<SystemTime> {
        self.active().map(|r| r.started_at)
    }

    fn active(self) -> Option<Active> {
        AT_WORK.with_borrow(|recorders| recorders.iter().find(|r| r.take == self).cloned())
    }
}

impl Active {
    fn ask(&self, ask: &Ask) -> bool {
        let line = serde_json::to_string(ask).expect("a plain question") + "\n";
        self.socket.get_ref().write_all(line.as_bytes()).is_ok()
    }
}

/// Finds those an earlier shell left at work, and goes by the settings from now on.
pub fn start() {
    for take in [Take::Recording, Take::Clips] {
        // It listens since it began.
        let since = fs::metadata(take.socket()).and_then(|socket| socket.modified());
        if let Ok(since) = since
            && follow(take, since).is_err()
        {
            let _ = fs::remove_file(take.socket());
        }
    }
    settings::on_change(|_| keep_out());
    keep_out();
}

/// Records a screen, or an area of it, with the sound that plays.
pub async fn record(take: Take, screen: String, area: Option<Area>) -> io::Result<()> {
    let file = match take {
        Take::Recording => Some(capture::destination("Videos", "Recordings", "Recording", "mp4").await?),
        Take::Clips => None,
    };
    // From the first picture on.
    if leaves_out() {
        compositor::leave_out(true).await;
    }
    if take.active().is_some() {
        return Ok(());
    }
    let started = launch(take, &Order { screen, area, file }).and_then(|()| follow(take, SystemTime::now()));
    keep_out();
    started
}

/// Starts a recorder that listens already, in a scope of its own, where it is let be when Speshell stops.
fn launch(take: Take, order: &Order) -> io::Result<()> {
    let _ = fs::remove_file(take.socket());
    let listening = UnixListener::bind(take.socket())?;
    // This program, also when an update has replaced its file.
    let program = format!("/proc/{}/exe", std::process::id());
    let command = launch::scoped("recorder", &[program, "--recorder".into(), serde_json::to_string(order)?]);
    launch::detach(command, OwnedFd::from(listening).into(), false)
}

/// Shows a recorder at work, and tells what it has to say until it ends.
fn follow(take: Take, started_at: SystemTime) -> io::Result<()> {
    let socket = Rc::new(Async::new(UnixStream::connect(take.socket())?)?);
    let (holds, held) = async_channel::unbounded();
    let watch = core::spawn(watch(take, socket.clone(), holds));
    AT_WORK.with_borrow_mut(|recorders| recorders.push(Active { take, started_at, socket, held, _watch: Rc::new(watch) }));
    sync_all();
    Ok(())
}

async fn watch(take: Take, socket: Rc<Async<UnixStream>>, holds: Sender<()>) {
    let failed = |why: &str| {
        let what = if take == Take::Recording { "Recording failed" } else { "Clips failed" };
        notifications::toast(what, &preview(why));
    };
    let mut news = BufReader::new(&*socket).lines();
    let mut explained = false;
    while let Some(Ok(line)) = news.next().await {
        match serde_json::from_str(&line) {
            Ok(News::Held) => _ = holds.try_send(()),
            Ok(News::Saved(file)) => {
                let file = file.to_string_lossy();
                toast_open(if take == Take::Recording { "Recording saved" } else { "Clip saved" }, basename(&file), &file);
            }
            Ok(News::Failed(why)) => {
                failed(&why);
                explained = true;
            }
            Ok(News::Ended) => explained = true,
            Err(e) => eprintln!("speshell: the recorder said {line}: {e}"),
        }
    }
    let _ = fs::remove_file(take.socket());
    AT_WORK.with_borrow_mut(|recorders| recorders.retain(|r| r.take != take));
    if !explained {
        failed("The recorder stopped.");
    }
    keep_out();
    sync_all();
}

/// False when it wasn't running.
pub fn stop(take: Take) -> bool {
    take.active().is_some_and(|recorder| recorder.ask(&Ask::Stop))
}

/// Saves the last seconds as a clip.
pub async fn save_clip() -> io::Result<()> {
    let file = capture::destination("Videos", "Clips", "Clip", "mp4").await?;
    let asked = Take::Clips.active().is_some_and(|recorder| recorder.ask(&Ask::Save(file)));
    if asked { Ok(()) } else { Err(io::Error::other("Clips are off.")) }
}

/// Whether the compositor is to leave Speshell's own out of what is recorded.
fn leaves_out() -> bool {
    platform::film_without_shell_supported() && !settings::get().tools.show_in_recordings
}

/// Has it do so while anything records.
fn keep_out() {
    let on = leaves_out() && AT_WORK.with_borrow(|recorders| !recorders.is_empty());
    let _ = slint::spawn_local(compositor::leave_out(on));
}

/// Runs `f`, a look at the screens, with Speshell's own in it. They would be black in it, so the recorders stay with the
/// picture they have until it is done.
pub async fn seen<T>(f: impl Future<Output = T>) -> T {
    if !compositor::leaving_out() {
        return f.await;
    }
    let recorders = AT_WORK.with_borrow(Clone::clone);
    for recorder in &recorders {
        while recorder.held.try_recv().is_ok() {}
        if recorder.ask(&Ask::Hold(true)) {
            core::within(HOLDS, recorder.held.recv()).await;
        }
    }
    compositor::leave_out(false).await;
    let done = f.await;
    compositor::leave_out(leaves_out()).await;
    for recorder in &recorders {
        recorder.ask(&Ask::Hold(false));
    }
    done
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}
