//! The commands behind `speshell msg PART [ARGS]`: a socket the shell answers on, one
//! command a line, and the client side that sends one and prints the answer.

use std::{
    io::{self, Read, Write},
    os::unix::fs::{FileTypeExt, MetadataExt},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    time::Duration,
};

use async_io::Async;
use futures_lite::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, io::BufReader};

use crate::core::{paths, settings, windows, within};

/// A part of the shell that answers `speshell msg NAME ARGS`.
pub struct Command {
    pub name: &'static str,
    /// The words after the name, as help shows them.
    pub usage: &'static str,
    /// Answers those words, or gives None when they aren't in `usage`.
    run: fn(&str) -> Option<String>,
    /// For `speshell NAME ARGS` as well: the words its name alone stands for there.
    pub alone: Option<&'static str>,
    /// Answers without a valid configuration too.
    early: bool,
}

impl Command {
    pub const fn new(name: &'static str, usage: &'static str, run: fn(&str) -> Option<String>) -> Self {
        Self { name, usage, run, alone: None, early: false }
    }

    pub const fn public(self, alone: &'static str) -> Self {
        Self { alone: Some(alone), ..self }
    }

    pub const fn early(self) -> Self {
        Self { early: true, ..self }
    }
}

pub const SWITCH: &str = "[get | on | off | toggle]";

/// Answers a `SWITCH` that is `on`.
pub fn switch(args: &str, on: bool, set: impl FnOnce(bool) -> Result<(), String>) -> Option<String> {
    let word = |on: bool| if on { "on" } else { "off" }.to_string();
    let want = match args {
        "" | "get" => return Some(word(on)),
        "on" => true,
        "off" => false,
        "toggle" => !on,
        _ => return None,
    };
    Some(set(want).map_or_else(|e| format!("error: {e}"), |()| word(want)))
}

/// The shell's proportional set size, in KB.
fn pss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/smaps_rollup")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("Pss:")).and_then(|l| l.split_whitespace().nth(1)?.parse().ok()))
        .unwrap_or(0)
}

const PSS: Command = Command::new("pss", "", |_| Some(pss_kb().to_string())).early();
#[cfg(feature = "diagnostics")]
const FRAMES: Command = Command::new("frames", "", |_| Some(crate::platform::frames::report())).early();
const SNAP: Command = Command::new("snap", "WINDOW PATH", |args| {
    let (name, path) = args.split_once(' ')?;
    Some(windows::named(name).map_or_else(|| format!("no such window; windows: {}", windows::names().join(", ")), |w| windows::snap(&w, path)))
})
.early();
const QUIT: Command = Command::new("quit", "", |_| {
    let _ = slint::quit_event_loop();
    Some("bye".into())
})
.early();

/// Every command, in the order help lists them.
pub const COMMANDS: &[Command] = &[
    crate::power::RELAUNCH,
    crate::launcher::COMMAND,
    crate::notes::COMMAND,
    crate::lock::COMMAND,
    crate::bar::panels::COMMAND,
    crate::bar::dashboard::COMMAND,
    crate::clock::timers::COMMAND,
    crate::tools::COMMAND,
    crate::display::BRIGHTNESS,
    crate::power::AWAKE,
    crate::input::TOUCHPAD,
    crate::network::AIRPLANE,
    crate::display::NIGHTLIGHT,
    crate::themes::THEME,
    crate::themes::WALLPAPER,
    crate::clipboard::COMMAND,
    PSS,
    #[cfg(feature = "diagnostics")]
    FRAMES,
    SNAP,
    QUIT,
    settings::COMMAND,
    crate::themes::FX_SHADERS,
    crate::themes::GL,
    crate::themes::FX_CHECK,
    crate::power::MODE,
    crate::power::COMMAND,
    crate::power::BATTERY,
    crate::power::IDLE,
    crate::power::LID,
    crate::input::KEYBOARD,
    crate::notifications::osd::COMMAND,
    crate::notifications::COMMAND,
    crate::audio::sound::VOLUME,
    crate::audio::sound::MIC,
    crate::audio::media::COMMAND,
    crate::bar::tray::COMMAND,
    crate::display::DISPLAY,
    crate::drives::COMMAND,
    crate::network::COMMAND,
    crate::network::BLUETOOTH,
    crate::weather::COMMAND,
];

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

/// A command's first word, and the rest of it.
pub fn verb(args: &str) -> (&str, &str) {
    let args = args.trim();
    args.split_once(char::is_whitespace).map_or((args, ""), |(verb, rest)| (verb, rest.trim_start()))
}

pub fn dispatch(line: &str) -> String {
    let (name, args) = verb(line);
    let ready = settings::phase() == settings::Phase::Valid;
    let known = COMMANDS.iter().filter(|c| c.early || ready);
    if let Some(c) = known.clone().find(|c| c.name == name) {
        let answer = if c.usage.is_empty() && !args.is_empty() { None } else { (c.run)(args) };
        return answer.unwrap_or_else(|| format!("usage: {} {}", c.name, c.usage).trim_end().into());
    }
    let list = known.map(|c| format!("  {} {}", c.name, c.usage).trim_end().to_string()).collect::<Vec<_>>().join("\n");
    if line.is_empty() { format!("commands:\n{list}") } else { format!("unknown command: {line}\ncommands:\n{list}") }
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
