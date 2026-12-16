//! The commands behind `speshell msg PART [ARGS]`: a socket the shell answers on, one
//! command a line, and the client side that sends one and prints the answer.

use std::{
    cell::RefCell,
    io::{self, Read, Write},
    os::unix::fs::{FileTypeExt, MetadataExt},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use async_io::Async;
use futures_lite::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, io::BufReader};

use crate::core::{paths, pss_kb, windows, within};

type Handler = Rc<dyn Fn(&str) -> String>;

thread_local! {
    static COMMANDS: RefCell<Vec<(&'static str, &'static str, Handler)>> = const { RefCell::new(Vec::new()) };
}

pub fn register(name: &'static str, usage: &'static str, handler: impl Fn(&str) -> String + 'static) {
    COMMANDS.with(|c| c.borrow_mut().push((name, usage, Rc::new(handler))));
}

/// Registers a standard `[get|on|off|toggle]` IPC verb.
pub fn register_toggle(name: &'static str, get: impl Fn() -> bool + 'static, set: impl Fn(bool) -> Result<(), String> + 'static) {
    register(name, "[get|on|off|toggle]", move |args| {
        let want = match args {
            "" | "get" => return if get() { "on" } else { "off" }.into(),
            "on" => true,
            "off" => false,
            "toggle" => !get(),
            _ => return format!("usage: {name} [get|on|off|toggle]"),
        };
        match set(want) {
            Ok(()) => if want { "on" } else { "off" }.into(),
            Err(e) => format!("error: {e}"),
        }
    });
}

pub fn socket_path() -> PathBuf {
    std::env::var_os("SPESHELL_SOCKET").map(Into::into).unwrap_or_else(|| paths::own_runtime_dir().join("ipc.sock"))
}

pub fn beside_socket(extension: &str) -> PathBuf {
    socket_path().with_extension(extension)
}

const MAX_COMMAND: usize = 2 * 1024 * 1024;

pub fn exchange(mut stream: UnixStream, line: &str, timeout: Duration) -> io::Result<String> {
    if line.len() > MAX_COMMAND || line.contains(['\r', '\n']) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "expected one command line of at most 2 MiB"));
    }
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    writeln!(stream, "{line}")?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut out = String::new();
    stream.read_to_string(&mut out)?;
    if !out.ends_with('\n') {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "incomplete shell reply"));
    }
    Ok(out)
}

fn bind(path: &std::path::Path) -> io::Result<Async<UnixListener>> {
    // Only replace sockets. An incorrect SPESHELL_SOCKET must never delete a file.
    if path.symlink_metadata().is_ok_and(|m| m.file_type().is_socket()) {
        std::fs::remove_file(path)?;
    }
    Async::new(UnixListener::bind(path)?)
}

pub fn start() {
    register("pss", "", |_| pss_kb().to_string());
    #[cfg(feature = "diagnostics")]
    register("frames", "", |_| crate::platform::frames::report());
    register("snap", "WINDOW PATH", |args| {
        let (name, path) = args.split_once(' ').unwrap_or((args, "/dev/null"));
        let name = if name == "clock" { "panel" } else { name };
        windows::named(name).map_or_else(|| format!("no such window; windows: {}", windows::names().join(", ")), |w| windows::snap(&w, path))
    });
    register("quit", "", |_| {
        let _ = slint::quit_event_loop();
        "bye".to_string()
    });
    let path = socket_path();
    let listener = match bind(&path) {
        Ok(listener) => listener,
        Err(e) => return eprintln!("speshell: no command socket at {}: {e}", path.display()),
    };
    let _ = slint::spawn_local(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let _ = slint::spawn_local(serve(stream));
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::Interrupted | io::ErrorKind::ConnectionAborted | io::ErrorKind::WouldBlock) => {}
                Err(e) => {
                    eprintln!("speshell: ipc accept: {e}");
                    async_io::Timer::after(Duration::from_millis(50)).await;
                }
            }
        }
    });
    if let Ok(bound) = path.symlink_metadata() {
        crate::platform::on_exit(move || {
            if path.symlink_metadata().is_ok_and(|m| m.dev() == bound.dev() && m.ino() == bound.ino()) {
                let _ = std::fs::remove_file(&path);
            }
        });
    }
}

async fn read_command(reader: impl AsyncBufRead + Unpin) -> io::Result<String> {
    let mut line = String::new();
    reader.take((MAX_COMMAND + 1) as u64).read_line(&mut line).await?;
    if !line.ends_with('\n') {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(line)
}

async fn serve(stream: Async<UnixStream>) {
    let reply = match within(Duration::from_millis(200), read_command(BufReader::new(&stream))).await {
        Some(Ok(line)) => dispatch(line.trim()),
        Some(Err(_)) => "error: invalid or incomplete command".into(),
        None => "error: command timed out".into(),
    };
    let answer = format!("{reply}\n");
    within(Duration::from_secs(3), (&stream).write_all(answer.as_bytes())).await;
}

fn dispatch(line: &str) -> String {
    let (name, args) = line.split_once(' ').map_or((line, ""), |(n, a)| (n, a.trim_start()));
    match COMMANDS.with(|c| c.borrow().iter().find(|(n, ..)| *n == name).map(|(.., h)| h.clone())) {
        Some(handler) => handler(args),
        None => {
            let commands =
                COMMANDS.with(|c| c.borrow().iter().map(|(n, u, _)| if u.is_empty() { n.to_string() } else { format!("{n} {u}") }).collect::<Vec<_>>());
            let known = format!("commands: {}", commands.join(", "));
            if line.is_empty() { known } else { format!("unknown command: {line}\n{known}") }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_lite::future::block_on;

    #[test]
    fn only_dispatch_complete_commands() {
        assert_eq!(block_on(read_command(&b"theme get\nquit\n"[..])).unwrap(), "theme get\n");
        assert!(block_on(read_command(&b"quit"[..])).is_err());
        assert!(block_on(read_command(&b"\xff\n"[..])).is_err());
        let oversized = format!("{}\n", "x".repeat(MAX_COMMAND + 1));
        assert!(block_on(read_command(oversized.as_bytes())).is_err());
    }

    #[test]
    fn socket_path_cannot_clobber_regular_files() {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), "keep").unwrap();
        assert!(bind(file.path()).is_err());
        assert_eq!(std::fs::read_to_string(file.path()).unwrap(), "keep");
    }

    #[test]
    fn client_rejects_multiple_lines_and_incomplete_replies() {
        let (client, _server) = UnixStream::pair().unwrap();
        assert_eq!(exchange(client, "panel list\nquit", Duration::from_secs(1)).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        let (client, mut server) = UnixStream::pair().unwrap();
        server.write_all(b"partial").unwrap();
        server.shutdown(std::net::Shutdown::Write).unwrap();
        assert_eq!(exchange(client, "panel list", Duration::from_secs(1)).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    }
}
