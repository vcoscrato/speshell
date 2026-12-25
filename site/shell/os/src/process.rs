//! Programs, which run in the page as well: `programs` says what each does.
use ::std::{
    cell::{Cell, RefCell},
    convert::Infallible,
    ffi::OsStr,
    future::poll_fn,
    io,
    path::Path,
    rc::{Rc, Weak},
    task::{Poll, Waker},
};

use futures_lite::{AsyncReadExt, future};

use crate::net::{Async, UnixStream};

/// What a program does, by its name; None when there is no such program.
type Programs = fn(program: &str) -> Option<fn(Run)>;

struct Process {
    id: u32,
    code: Cell<Option<i32>>,
    stopped: Cell<bool>,
    waiting: RefCell<Vec<Waker>>,
}

thread_local! {
    static PROGRAMS: Cell<Option<Programs>> = const { Cell::new(None) };
    static RUNNING: RefCell<Vec<Weak<Process>>> = const { RefCell::new(Vec::new()) };
    static LAST: Cell<u32> = const { Cell::new(SHELL) };
}

/// The shell's own process.
const SHELL: u32 = 1000;

pub fn id() -> u32 {
    SHELL
}

pub fn programs(f: Programs) {
    PROGRAMS.set(Some(f));
}

/// Asks a program to end, by its process or, below zero, its group.
pub(crate) fn stop(id: i32) -> i32 {
    let running = RUNNING.with_borrow(|r| r.iter().filter_map(Weak::upgrade).find(|p| p.id == id.unsigned_abs()));
    running.map_or(-1, |p| {
        p.stopped.set(true);
        0
    })
}

/// A program as it runs: until this drops.
pub struct Run {
    pub args: Vec<String>,
    pub input: UnixStream,
    pub out: UnixStream,
    process: Rc<Process>,
}

impl Run {
    /// Whether it was asked to end.
    pub fn stopped(&self) -> bool {
        self.process.stopped.get()
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.process.code.set(Some(0));
        self.process.waiting.take().into_iter().for_each(Waker::wake);
    }
}

pub enum Stdio {
    Null,
    Piped,
    To(UnixStream),
}

impl Stdio {
    pub fn null() -> Stdio {
        Stdio::Null
    }
    pub fn piped() -> Stdio {
        Stdio::Piped
    }
}

impl From<UnixStream> for Stdio {
    fn from(pipe: UnixStream) -> Stdio {
        Stdio::To(pipe)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExitStatus(i32);

impl ExitStatus {
    pub fn success(&self) -> bool {
        self.0 == 0
    }
    pub fn code(&self) -> Option<i32> {
        Some(self.0)
    }
}

#[derive(Debug)]
pub struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// std's and async-process's, whose awaited half is all the shell uses.
pub struct Command {
    program: String,
    args: Vec<String>,
    out: Stdio,
    kill_on_drop: bool,
}

impl Command {
    pub fn new(program: impl AsRef<OsStr>) -> Command {
        Command { program: program.as_ref().to_string_lossy().into_owned(), args: Vec::new(), out: Stdio::Null, kill_on_drop: false }
    }

    pub fn arg(&mut self, arg: impl AsRef<OsStr>) -> &mut Self {
        self.args.push(arg.as_ref().to_string_lossy().into_owned());
        self
    }

    pub fn args(&mut self, args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> &mut Self {
        args.into_iter().for_each(|a| _ = self.arg(a));
        self
    }

    pub fn stdin(&mut self, _: Stdio) -> &mut Self {
        self
    }
    pub fn stdout(&mut self, out: Stdio) -> &mut Self {
        self.out = out;
        self
    }
    pub fn stderr(&mut self, _: impl Into<Stdio>) -> &mut Self {
        self
    }
    pub fn kill_on_drop(&mut self, kill: bool) -> &mut Self {
        self.kill_on_drop = kill;
        self
    }

    /// The programs here know no environment.
    pub fn env(&mut self, _: impl AsRef<OsStr>, _: impl AsRef<OsStr>) -> &mut Self {
        self
    }
    pub fn envs<K, V>(&mut self, _: impl IntoIterator<Item = (K, V)>) -> &mut Self {
        self
    }
    pub fn env_clear(&mut self) -> &mut Self {
        self
    }
    pub fn current_dir(&mut self, _: impl AsRef<Path>) -> &mut Self {
        self
    }

    pub fn spawn(&mut self) -> io::Result<Child> {
        let program = PROGRAMS.get().and_then(|f| f(&self.program)).ok_or(io::ErrorKind::NotFound)?;
        let (stdin, input) = UnixStream::pair()?;
        let (stdout, out) = match ::std::mem::replace(&mut self.out, Stdio::Null) {
            Stdio::To(pipe) => (None, pipe),
            Stdio::Piped => UnixStream::pair().map(|(here, there)| (Some(here), there))?,
            Stdio::Null => (None, UnixStream::pair()?.0),
        };
        let process = Rc::new(Process { id: LAST.replace(LAST.get() + 1) + 1, code: Cell::default(), stopped: Cell::default(), waiting: RefCell::default() });
        RUNNING.with_borrow_mut(|r| {
            r.retain(|p| p.strong_count() > 0);
            r.push(Rc::downgrade(&process));
        });
        program(Run { args: self.args.clone(), input, out, process: process.clone() });
        let wait = |pipe| Async::new(pipe).ok();
        Ok(Child { stdin: wait(stdin), stdout: stdout.and_then(wait), stderr: None, process, kill_on_drop: self.kill_on_drop })
    }

    pub fn output(&mut self) -> impl Future<Output = io::Result<Output>> + use<> {
        self.out = Stdio::Piped;
        let child = self.spawn();
        async { child?.output().await }
    }

    pub fn status(&mut self) -> impl Future<Output = io::Result<ExitStatus>> + use<> {
        let child = self.spawn();
        async { child?.status().await }
    }
}

pub type ChildStdin = Async<UnixStream>;
pub type ChildStdout = Async<UnixStream>;
pub type ChildStderr = Async<UnixStream>;

pub struct Child {
    pub stdin: Option<ChildStdin>,
    pub stdout: Option<ChildStdout>,
    pub stderr: Option<ChildStderr>,
    process: Rc<Process>,
    kill_on_drop: bool,
}

impl Child {
    pub fn id(&self) -> u32 {
        self.process.id
    }

    pub fn kill(&mut self) -> io::Result<()> {
        self.process.stopped.set(true);
        Ok(())
    }

    pub fn status(&mut self) -> impl Future<Output = io::Result<ExitStatus>> + use<> {
        let process = self.process.clone();
        poll_fn(move |cx| match process.code.get() {
            Some(code) => Poll::Ready(Ok(ExitStatus(code))),
            None => {
                process.waiting.borrow_mut().push(cx.waker().clone());
                Poll::Pending
            }
        })
    }

    pub async fn output(mut self) -> io::Result<Output> {
        let (mut stdout, out) = (Vec::new(), self.stdout.take());
        let read = async {
            if let Some(mut out) = out {
                out.read_to_end(&mut stdout).await?;
            }
            Ok(())
        };
        let (status, ()) = future::try_zip(self.status(), read).await?;
        Ok(Output { status, stdout, stderr: Vec::new() })
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        if self.kill_on_drop {
            self.process.stopped.set(true);
        }
    }
}

/// The page can only be left.
pub fn exit(_: i32) -> Infallible {
    panic!("the shell ended")
}
