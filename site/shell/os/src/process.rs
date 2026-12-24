//! No processes. What the shell runs to get an answer, it gets from `answers`.
pub use ::std::process::id;
use ::std::{
    cell::RefCell,
    collections::VecDeque,
    ffi::OsStr,
    io,
    pin::Pin,
    task::{Context, Poll},
};

/// A program's answer to its arguments; None when there is no such program.
type Answers = fn(program: &str, args: &[String]) -> Option<Vec<u8>>;

thread_local! {
    static ANSWERS: RefCell<Option<Answers>> = const { RefCell::new(None) };
}

pub fn answers(f: Answers) {
    ANSWERS.set(Some(f));
}

pub struct Stdio;

impl Stdio {
    pub fn null() -> Stdio {
        Stdio
    }
    pub fn piped() -> Stdio {
        Stdio
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExitStatus;

impl ExitStatus {
    pub fn success(&self) -> bool {
        true
    }
    pub fn code(&self) -> Option<i32> {
        Some(0)
    }
}

#[derive(Debug)]
pub struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub struct Command {
    program: String,
    args: Vec<String>,
}

impl Command {
    pub fn new(program: impl AsRef<OsStr>) -> Command {
        Command { program: program.as_ref().to_string_lossy().into_owned(), args: Vec::new() }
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
    pub fn stdout(&mut self, _: Stdio) -> &mut Self {
        self
    }
    pub fn stderr(&mut self, _: Stdio) -> &mut Self {
        self
    }
    pub fn kill_on_drop(&mut self, _: bool) -> &mut Self {
        self
    }

    fn run(&self) -> io::Result<Output> {
        let answer = ANSWERS.with_borrow(|f| f.and_then(|f| f(&self.program, &self.args)));
        answer.map(|stdout| Output { status: ExitStatus, stdout, stderr: Vec::new() }).ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    pub fn output(&mut self) -> impl Future<Output = io::Result<Output>> + 'static {
        ::std::future::ready(self.run())
    }

    pub fn status(&mut self) -> impl Future<Output = io::Result<ExitStatus>> + 'static {
        ::std::future::ready(self.run().map(|o| o.status))
    }

    pub fn spawn(&mut self) -> io::Result<Child> {
        self.run().map(|output| Child { stdin: Some(ChildStdin(VecDeque::new())), output })
    }
}

pub struct ChildStdin(VecDeque<u8>);

impl ChildStdin {
    pub fn poll(self: Pin<&mut Self>, _: &mut Context, _: &[u8]) -> Poll<io::Result<usize>> {
        Poll::Ready(Ok(self.0.len()))
    }

    pub async fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.extend(bytes);
        Ok(())
    }
}

pub struct Child {
    pub stdin: Option<ChildStdin>,
    output: Output,
}

impl Child {
    pub async fn output(self) -> io::Result<Output> {
        Ok(self.output)
    }
}
