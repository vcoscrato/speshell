//! The commands behind `speshell msg PART [ARGS]`: a socket the shell answers on, one
//! command a line, and the client side that sends one and prints the answer. Each part
//! registers its own commands by name.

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
    /// Each command: its name, what follows it, and what answers it.
    static COMMANDS: RefCell<Vec<(&'static str, &'static str, Handler)>> = const { RefCell::new(Vec::new()) };
}

/// Registers `msg NAME ...`: `handler` gets the rest of the line and returns the answer;
/// `usage` says what may follow the name, for the list of commands.
pub fn register(name: &'static str, usage: &'static str, handler: impl Fn(&str) -> String + 'static) {
    COMMANDS.with(|c| c.borrow_mut().push((name, usage, Rc::new(handler))));
}

/// $XDG_RUNTIME_DIR/speshell/ipc.sock, or SPESHELL_SOCKET (an absolute path), for a shell of
/// one's own beside the session's.
pub fn socket_path() -> PathBuf {
    std::env::var_os("SPESHELL_SOCKET").map(Into::into).unwrap_or_else(|| paths::own_runtime_dir().join("ipc.sock"))
}

/// A file beside the socket, named as it is with `extension`: the shell's log (`log`) and the
/// lock one shell holds (`lock`).
pub fn beside_socket(extension: &str) -> PathBuf {
    socket_path().with_extension(extension)
}

const MAX_COMMAND: usize = 2 * 1024 * 1024;

/// One command per connection. The CLI uses a shorter timeout than diagnostic
/// commands such as fx-check, which can render an entire set of wallpapers.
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

/// Answers on the socket from the event loop, until the shell quits.
pub fn start() {
    register("pss", "", |_| pss_kb().to_string());
    register("frames", "", |_| crate::platform::frame_stats());
    register("snap", "WINDOW PATH", |args| {
        let (name, path) = args.split_once(' ').unwrap_or((args, "/dev/null"));
        // The clock panel shows in the dropdown.
        let name = if name == "clock" { "panel" } else { name };
        windows::named(name).map_or_else(|| format!("no such window; windows: {}", windows::names().join(", ")), |w| windows::snap(&w, path))
    });
    register("quit", "", |_| {
        let _ = slint::quit_event_loop();
        "bye".to_string()
    });
    let path = socket_path();
    // Without it the shell still runs; only commands can't reach it.
    let listener = match bind(&path) {
        Ok(listener) => listener,
        Err(e) => return eprintln!("speshell: no command socket at {}: {e}", path.display()),
    };
    let _ = slint::spawn_local(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let _ = slint::spawn_local(serve(stream));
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
