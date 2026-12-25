//! Sockets, and the devices read as they are: what is at the other end runs in the page as well.
use ::std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
    time::Duration,
};

use futures_lite::{AsyncRead, AsyncWrite};

pub use ::std::net::Shutdown;

thread_local! {
    static SERVERS: RefCell<HashMap<PathBuf, fn(UnixStream)>> = RefCell::default();
}

/// Has `server` take what connects to a path.
pub fn serve(path: impl AsRef<Path>, server: fn(UnixStream)) {
    let _ = crate::fs::write(&path, "");
    SERVERS.with_borrow_mut(|s| s.insert(path.as_ref().into(), server));
}

#[derive(Debug, Default)]
struct Pipe {
    bytes: VecDeque<u8>,
    closed: bool,
    reader: Option<Waker>,
}

#[derive(Debug)]
struct End {
    from: Rc<RefCell<Pipe>>,
    to: Rc<RefCell<Pipe>>,
}

impl End {
    fn close(&self) {
        let mut to = self.to.borrow_mut();
        to.closed = true;
        to.reader.take().map(Waker::wake);
    }
}

impl Drop for End {
    fn drop(&mut self) {
        self.close();
    }
}

/// A socket, or either end of a pipe.
#[derive(Debug)]
pub struct UnixStream(Rc<End>);

impl UnixStream {
    pub fn pair() -> io::Result<(UnixStream, UnixStream)> {
        let (a, b): (Rc<RefCell<Pipe>>, Rc<RefCell<Pipe>>) = Default::default();
        let end = |from: &Rc<RefCell<Pipe>>, to: &Rc<RefCell<Pipe>>| UnixStream(Rc::new(End { from: from.clone(), to: to.clone() }));
        Ok((end(&a, &b), end(&b, &a)))
    }

    pub fn connect(path: impl AsRef<Path>) -> io::Result<UnixStream> {
        let server = SERVERS.with_borrow(|s| s.get(path.as_ref()).copied()).ok_or(io::ErrorKind::NotFound)?;
        let (here, there) = UnixStream::pair()?;
        server(there);
        Ok(here)
    }

    pub fn try_clone(&self) -> io::Result<UnixStream> {
        Ok(UnixStream(self.0.clone()))
    }

    pub fn shutdown(&self, _: Shutdown) -> io::Result<()> {
        self.0.close();
        Ok(())
    }

    pub fn set_read_timeout(&self, _: Option<Duration>) -> io::Result<()> {
        Ok(())
    }
    pub fn set_write_timeout(&self, _: Option<Duration>) -> io::Result<()> {
        Ok(())
    }
}

impl Read for &UnixStream {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let mut from = self.0.from.borrow_mut();
        if from.bytes.is_empty() && !from.closed { Err(io::ErrorKind::WouldBlock.into()) } else { from.bytes.read(out) }
    }
}

impl Write for &UnixStream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut to = self.0.to.borrow_mut();
        to.bytes.extend(bytes);
        to.reader.take().map(Waker::wake);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for UnixStream {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        (&*self).read(out)
    }
}

impl Write for UnixStream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        (&*self).write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct SocketAddr;

impl SocketAddr {
    pub fn from_pathname(_: impl AsRef<Path>) -> io::Result<SocketAddr> {
        Ok(SocketAddr)
    }
}

/// No program outside the page reaches it.
pub struct UnixListener;

impl UnixListener {
    pub fn bind(_: impl AsRef<Path>) -> io::Result<UnixListener> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// async-io's: a socket to wait on.
#[derive(Debug)]
pub struct Async<T>(T);

impl<T> Async<T> {
    pub fn new(what: T) -> io::Result<Async<T>> {
        Ok(Async(what))
    }
    pub fn get_ref(&self) -> &T {
        &self.0
    }
    pub fn into_inner(self) -> io::Result<T> {
        Ok(self.0)
    }
    pub async fn readable(&self) -> io::Result<()> {
        ::std::future::pending().await
    }
}

impl Async<UnixStream> {
    pub async fn connect(path: impl AsRef<Path>) -> io::Result<Async<UnixStream>> {
        UnixStream::connect(path).map(Async)
    }
}

impl Async<::std::net::TcpStream> {
    pub async fn connect(_: ::std::net::SocketAddr) -> io::Result<Async<::std::net::TcpStream>> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

impl Async<UnixListener> {
    pub async fn accept(&self) -> io::Result<(Async<UnixStream>, ())> {
        ::std::future::pending().await
    }
}

impl Waits for ::std::net::TcpStream {
    fn wait(&self, _: &Waker) {}
}

/// What tells an `Async` of more to read.
pub trait Waits {
    fn wait(&self, waker: &Waker);
}

impl Waits for UnixStream {
    fn wait(&self, waker: &Waker) {
        self.0.from.borrow_mut().reader = Some(waker.clone());
    }
}

impl<T: Waits> AsyncRead for &Async<T>
where
    for<'a> &'a T: Read,
{
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context, out: &mut [u8]) -> Poll<io::Result<usize>> {
        match (&self.0).read(out) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                self.0.wait(cx.waker());
                Poll::Pending
            }
            read => Poll::Ready(read),
        }
    }
}

impl<T: Waits> AsyncRead for Async<T>
where
    for<'a> &'a T: Read,
{
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context, out: &mut [u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut &*self).poll_read(cx, out)
    }
}

impl<T> AsyncWrite for &Async<T>
where
    for<'a> &'a T: Write,
{
    fn poll_write(self: Pin<&mut Self>, _: &mut Context, bytes: &[u8]) -> Poll<io::Result<usize>> {
        Poll::Ready((&self.0).write(bytes))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_close(self: Pin<&mut Self>, _: &mut Context) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

impl<T> AsyncWrite for Async<T>
where
    for<'a> &'a T: Write,
{
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context, bytes: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut &*self).poll_write(cx, bytes)
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_close(self: Pin<&mut Self>, _: &mut Context) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}
