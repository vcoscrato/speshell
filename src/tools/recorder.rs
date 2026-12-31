//! Recording the screen with `gpu-screen-recorder`: all of it to a file, or only the last seconds in
//! memory, to save a clip of when asked. It outlives the shell, which finds it again by its PID.

mod unseen;

use std::{
    cell::Cell,
    fs::{self, File},
    io,
    os::unix::{net::UnixStream, process::CommandExt, process::ExitStatusExt},
    path::PathBuf,
    process::Stdio,
    time::{Duration, SystemTime},
};

use async_io::{Async, Timer};
use async_process::Child;
use futures_lite::{AsyncBufReadExt, AsyncWriteExt, future::or, io::BufReader};

use super::{basename, capture, preview, sync_all, toast_open, with};
use crate::core::{self, Task, files, paths};
use crate::notifications;

pub use unseen::seen;

pub const PROGRAM: &str = "gpu-screen-recorder";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Take {
    Recording,
    /// The last [`KEPT`] seconds, over and over.
    Clips,
}

/// Seconds in a clip.
pub const KEPT: u32 = 30;

/// A recorder at work.
pub struct Active {
    take: Take,
    pid: libc::pid_t,
    pub started_at: SystemTime,
    /// A screen by name, or `WxH+X+Y` among all of them.
    area: String,
    _watch: Task,
}

impl Take {
    /// What it leaves in the runtime folder: `pid`, `file`, `log`, `sock` and `unseen`.
    fn trace(self, what: &str) -> PathBuf {
        let name = if self == Take::Recording { "record" } else { "clips" };
        paths::own_runtime_dir().join(format!("{name}.{what}"))
    }

    pub fn since(self) -> Option<SystemTime> {
        with(|s| s.recorders.iter().find(|r| r.take == self).map(|r| r.started_at))
    }

    fn running(self) -> Option<libc::pid_t> {
        let pid = fs::read_to_string(self.trace("pid")).ok()?.trim().parse().ok()?;
        is_recorder(pid).then_some(pid)
    }
}

/// The kernel keeps 15 letters of a name.
fn is_recorder(pid: libc::pid_t) -> bool {
    pid > 0 && fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|c| c.trim() == &PROGRAM[..15])
}

/// Follows those an earlier shell left running.
pub fn find() {
    for take in [Take::Recording, Take::Clips] {
        if let Some(pid) = take.running() {
            let started_at = fs::metadata(take.trace("pid")).and_then(|m| m.modified()).unwrap_or_else(|_| SystemTime::now());
            let asked = fs::read_to_string(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            let area = asked.split('\0').skip_while(|arg| *arg != "-w").nth(1).unwrap_or_default();
            follow(take, pid, started_at, area, None);
        }
    }
    unseen::start();
}

/// Records `area`, a screen by name or `WxH+X+Y` among all of them, with the sound that plays.
pub async fn start(take: Take, area: &str) -> io::Result<()> {
    let Some(_lock) = capture::lock("record.lock")? else { return Ok(()) };
    if take.running().is_some() {
        return Ok(());
    }
    let mut cmd = capture::program(PROGRAM);
    cmd.args(["-w", area, "-f", "60", "-a", "default_output", "-fallback-cpu-encoding", "yes", "-v", "no"]);
    let file = match take {
        Take::Recording => capture::destination("Videos", "Recordings", "Recording", "mp4").await?,
        Take::Clips => {
            cmd.args(["-c", "mp4", "-r", &KEPT.to_string(), "-ipc"]).arg(take.trace("sock"));
            capture::folder("Videos", "Clips").await?
        }
    };
    cmd.arg("-o").arg(&file);
    unseen::equip(&mut cmd, take, area);
    // SAFETY: setsid is async-signal-safe and detaches the recorder from the shell's terminal.
    unsafe {
        cmd.pre_exec(|| if libc::setsid() == -1 { Err(io::Error::last_os_error()) } else { Ok(()) });
    }
    let log = File::create(take.trace("log"))?;
    let mut recorder = core::adopt(cmd).stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log).spawn()?;
    let pid = recorder.id();
    let noted = files::write_atomic(&take.trace("file"), file.as_os_str().as_encoded_bytes());
    if let Err(e) = noted.and_then(|()| files::write_atomic(&take.trace("pid"), pid.to_string())) {
        let _ = recorder.kill();
        return Err(e);
    }
    follow(take, pid as libc::pid_t, SystemTime::now(), area, Some(recorder));
    Ok(())
}

fn follow(take: Take, pid: libc::pid_t, started_at: SystemTime, area: &str, child: Option<Child>) {
    let watch = core::spawn(async move {
        let ok = match child {
            Some(mut c) => c.status().await.is_ok_and(|s| s.success() || s.signal() == Some(libc::SIGINT)),
            None => {
                core::exited(pid).await;
                true
            }
        };
        let file = fs::read_to_string(take.trace("file")).unwrap_or_default();
        for trace in ["pid", "file", "sock", "unseen"] {
            let _ = fs::remove_file(take.trace(trace));
        }
        with(|s| s.recorders.retain(|r| r.take != take));
        unseen::follow();
        sync_all();
        let saved = take == Take::Clips || fs::metadata(&file).is_ok_and(|m| m.len() > 0);
        if !ok || !saved {
            let log = fs::read_to_string(take.trace("log")).unwrap_or_default();
            let last = log.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("The recorder stopped.");
            let last = last.trim_start_matches("gsr error: ");
            notifications::toast(if take == Take::Clips { "Clips stopped" } else { "Recording failed" }, &preview(last), &[], None);
        } else if take == Take::Recording {
            toast_open("Recording saved", basename(&file), &file);
        }
    });
    with(|s| s.recorders.push(Active { take, pid, started_at, area: area.into(), _watch: watch }));
    unseen::follow();
    sync_all();
}

/// False when it wasn't running.
pub fn stop(take: Take) -> bool {
    let pid = with(|s| s.recorders.iter().find(|r| r.take == take).map(|r| r.pid)).filter(|pid| is_recorder(*pid));
    if let Some(pid) = pid {
        // SAFETY: plain FFI; it is the recorder's PID.
        unsafe { libc::kill(pid, libc::SIGINT) };
    }
    pid.is_some()
}

/// Saves the last seconds as a clip.
pub async fn save_clip() -> io::Result<()> {
    thread_local!(static SAVING: Cell<bool> = const { Cell::new(false) });
    if SAVING.replace(true) {
        return Ok(());
    }
    let late = async {
        Timer::after(Duration::from_secs(20)).await;
        Err(io::ErrorKind::TimedOut.into())
    };
    let saved = or(ask_for_clip(), late).await;
    SAVING.set(false);
    let file = saved?;
    toast_open("Clip saved", basename(&file), &file);
    Ok(())
}

/// The file it is in.
async fn ask_for_clip() -> io::Result<String> {
    let mut recorder = Async::<UnixStream>::connect(Take::Clips.trace("sock")).await?;
    recorder.write_all(b"{\"id\":1,\"name\":\"save-replay\"}\n").await?;
    let mut reply = String::new();
    BufReader::new(recorder).read_line(&mut reply).await?;
    let reply: serde_json::Value = serde_json::from_str(&reply)?;
    let data = reply["data"].as_str().unwrap_or("The recorder didn't say why.").to_string();
    if reply["result"] == "ok" { Ok(data) } else { Err(io::Error::other(data)) }
}
