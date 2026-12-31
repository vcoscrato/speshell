//! Recording the screen with `gpu-screen-recorder`: all of it to a file, or only the last seconds in
//! memory, to save a clip of when asked. It outlives the shell, which finds it again by its PID.
//! It records all that is on the screen. So that the shell's panels and launcher are never part of it, a recording
//! pauses before one comes and until it is gone, and a clip saved from one ends where it came.

use std::{
    cell::Cell,
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::{net::UnixStream, process::CommandExt, process::ExitStatusExt},
    path::PathBuf,
    process::Stdio,
    time::{Duration, Instant, SystemTime},
};

use async_io::{Async, Timer};
use async_process::Child;
use futures_lite::{AsyncBufReadExt, AsyncWriteExt, future::or, io::BufReader};

use super::{UNMAPPED, basename, capture, preview, stays_out, sync_all, toast_open, with};
use crate::bar::panels;
use crate::core::{
    self, Task, files, paths,
    windows::{self, Win},
};
use crate::{notifications, platform};

pub const PROGRAM: &str = "gpu-screen-recorder";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Take {
    Recording,
    /// The last [`KEPT`] seconds, over and over.
    Clips,
}

/// Seconds in a clip.
pub const KEPT: u32 = 30;
/// Seconds kept besides, for the time a panel is open before a clip is saved from it.
const SPARE: u32 = 15;

thread_local! {
    /// When something of the shell came over what clips are kept of, and when it went.
    static COVERED: Cell<Option<(Instant, Option<Instant>)>> = const { Cell::new(None) };
    static TENDING: slint::Timer = slint::Timer::default();
}

/// A recorder at work.
pub struct Active {
    take: Take,
    pid: libc::pid_t,
    /// Later by as long as it was paused.
    started_at: SystemTime,
    paused: Option<SystemTime>,
    /// A screen by name, or `WxH+X+Y` among all of them.
    area: String,
    _watch: Task,
}

impl Take {
    /// What it leaves in the runtime folder: `pid`, `file`, `log` and `sock`.
    fn trace(self, what: &str) -> PathBuf {
        let name = if self == Take::Recording { "record" } else { "clips" };
        paths::own_runtime_dir().join(format!("{name}.{what}"))
    }

    pub fn since(self) -> Option<SystemTime> {
        with(|s| {
            let active = s.recorders.iter().find(|r| r.take == self)?;
            Some(active.started_at + active.paused.and_then(|p| p.elapsed().ok()).unwrap_or_default())
        })
    }

    pub fn paused(self) -> bool {
        with(|s| s.recorders.iter().any(|r| r.take == self && r.paused.is_some()))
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
    // The shell may have gone in the middle of a pause.
    let _ = set_paused(false);
    platform::on_shown(tend);
}

/// Records `area`, a screen by name or `WxH+X+Y` among all of them, with the sound that plays.
pub async fn start(take: Take, area: &str) -> io::Result<()> {
    let Some(_lock) = capture::lock("record.lock")? else { return Ok(()) };
    if take.running().is_some() {
        return Ok(());
    }
    let mut cmd = capture::program(PROGRAM);
    cmd.args(["-w", area, "-f", "60", "-a", "default_output", "-fallback-cpu-encoding", "yes", "-v", "no", "-ipc"]).arg(take.trace("sock"));
    let file = match take {
        Take::Recording => capture::destination("Videos", "Recordings", "Recording", "mp4").await?,
        Take::Clips => {
            cmd.args(["-c", "mp4", "-r", &(KEPT + SPARE).to_string()]);
            capture::folder("Videos", "Clips").await?
        }
    };
    cmd.arg("-o").arg(&file);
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
        for trace in ["pid", "file", "sock"] {
            let _ = fs::remove_file(take.trace(trace));
        }
        with(|s| s.recorders.retain(|r| r.take != take));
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
    with(|s| s.recorders.push(Active { take, pid, started_at, paused: None, area: area.into(), _watch: watch }));
    sync_all();
    tend();
}

/// Whether `area` has any of a screen in it.
fn reaches(area: &str, screen: &str) -> bool {
    let numbers: Vec<i32> = area.split(['x', '+']).map_while(|n| n.parse().ok()).collect();
    let &[wide, high, x, y] = numbers.as_slice() else { return area == screen };
    let ((left, top), (across, down)) = (platform::screen_origin(Some(screen)), platform::screen_size(Some(screen)));
    x < left + across && left < x + wide && y < top + down && top < y + high
}

/// Whether a panel or the launcher is over what it records, or about to be. A pinned dashboard is among the windows.
fn covered(take: Take) -> bool {
    let Some(area) = with(|s| s.recorders.iter().find(|r| r.take == take).map(|r| r.area.clone())) else { return false };
    stays_out()
        && windows::all().iter().any(|win| {
            let over = match &**win {
                Win::Panel(_) => !panels::pinned(),
                Win::Launcher(_) => true,
                _ => false,
            };
            over && platform::shown_on(win.window()).is_some_and(|screen| reaches(&area, &screen))
        })
}

/// Goes by what of the shell is on the screen: something came, went, or moved.
pub fn tend() {
    if with(|s| s.recorders.is_empty()) {
        return;
    }
    COVERED.set(match (COVERED.get(), covered(Take::Clips)) {
        (Some((_, Some(_))) | None, true) => Some((Instant::now(), None)),
        (Some((came, None)), false) => Some((came, Some(Instant::now()))),
        (as_it_was, _) => as_it_was,
    });
    let hold = covered(Take::Recording);
    let wait = match hold {
        // One that has only just begun doesn't listen yet.
        true if pause(true).is_err() => Duration::from_millis(50),
        true => return TENDING.with(slint::Timer::stop),
        false if Take::Recording.paused() => UNMAPPED,
        false => return,
    };
    TENDING.with(|timer| {
        timer.start(slint::TimerMode::SingleShot, wait, move || {
            if hold {
                tend();
            } else if !covered(Take::Recording) {
                let _ = pause(false);
            }
        });
    });
}

/// Pauses the recording, or has it go on.
fn pause(on: bool) -> io::Result<()> {
    if Take::Recording.paused() == on {
        return Ok(());
    }
    set_paused(on)?;
    with(|s| {
        for active in s.recorders.iter_mut().filter(|r| r.take == Take::Recording) {
            match active.paused.take() {
                Some(since) => active.started_at += since.elapsed().unwrap_or_default(),
                None => active.paused = Some(SystemTime::now()),
            }
        }
    });
    // Not in the middle of what shows or hides a window.
    slint::Timer::single_shot(Duration::ZERO, sync_all);
    Ok(())
}

/// Waits for the answer, a tenth of a millisecond: what is about to show has to come after it.
fn set_paused(on: bool) -> io::Result<()> {
    let mut recorder = UnixStream::connect(Take::Recording.trace("sock"))?;
    recorder.set_read_timeout(Some(Duration::from_millis(50)))?;
    writeln!(recorder, r#"{{"id":1,"name":"set-paused","data":{on}}}"#)?;
    recorder.read(&mut [0; 256]).map(drop)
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
    // What it is saved from is there, or has just gone.
    let since = COVERED.get().filter(|(_, went)| went.is_none_or(|went| went.elapsed() < Duration::from_secs(1))).map(|(came, _)| came.elapsed());
    let saved = or(ask_for_clip(KEPT + since.map_or(0, |s| s.as_secs() as u32 + 1)), late).await;
    if let (Ok(file), Some(since)) = (&saved, since) {
        cut_end(file, since).await;
    }
    SAVING.set(false);
    let file = saved?;
    toast_open("Clip saved", basename(&file), &file);
    Ok(())
}

/// The file it is in.
async fn ask_for_clip(seconds: u32) -> io::Result<String> {
    let mut recorder = Async::<UnixStream>::connect(Take::Clips.trace("sock")).await?;
    recorder.write_all(format!("{{\"id\":1,\"name\":\"save-replay\",\"data\":{{\"seconds\":{seconds}}}}}\n").as_bytes()).await?;
    let mut reply = String::new();
    BufReader::new(recorder).read_line(&mut reply).await?;
    let reply: serde_json::Value = serde_json::from_str(&reply)?;
    let data = reply["data"].as_str().unwrap_or("The recorder didn't say why.").to_string();
    if reply["result"] == "ok" { Ok(data) } else { Err(io::Error::other(data)) }
}

/// Takes the end off a video, by the programs that come with the recorder. It stays whole where they can't, or nothing would be left.
async fn cut_end(file: &str, end: Duration) {
    let probed = core::command("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", file]).output().await;
    let length = probed.ok().and_then(|p| String::from_utf8_lossy(&p.stdout).trim().parse::<f64>().ok()).unwrap_or_default();
    let left = length - end.as_secs_f64() - 0.1;
    if left < 1.0 {
        return;
    }
    let cut = format!("{file}.cut.mp4");
    let made = core::command("ffmpeg").args(["-v", "error", "-y", "-i", file, "-t", &format!("{left:.3}"), "-map", "0", "-c", "copy", &cut]).output().await;
    if !made.is_ok_and(|m| m.status.success()) || fs::rename(&cut, file).is_err() {
        let _ = fs::remove_file(&cut);
    }
}
