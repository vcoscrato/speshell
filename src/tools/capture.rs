//! Capture orchestration. Selection and recording have separate lifetimes.
//! A recorder can outlive the UI, and a relaunched shell can pick it up by PID.

use std::{
    fs::{self, File},
    io,
    os::unix::process::{CommandExt, ExitStatusExt},
    path::PathBuf,
    process::{Command, Stdio},
    rc::Rc,
    time::SystemTime,
};

use super::{basename, focused_output, preview, selection_color, toast_open};
use crate::core::{self, files, launch, paths, settings};
use crate::{clipboard, notifications, themes};
use futures_lite::AsyncWriteExt;

fn program(name: &str) -> Command {
    let mut cmd = Command::new(name);
    if let Some(env) = launch::start_env() {
        cmd.env_clear().envs(env.iter().cloned());
    }
    cmd
}

fn lock(name: &str) -> io::Result<Option<File>> {
    let file = File::create(paths::own_runtime_dir().join(name))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}

async fn select(color: bool) -> io::Result<Option<String>> {
    let Some(_lock) = lock("select.lock")? else { return Ok(None) };
    let mut cmd = if color { program("hyprpicker") } else { program("slurp") };
    if color {
        cmd.args(["-f", "hex"]);
    } else {
        let palette = &themes::active().palette;
        let accent = palette.get("accent");
        cmd.args([
            "-b",
            &selection_color(palette.get("crust"), 0.45),
            "-c",
            &selection_color(accent, 1.0),
            "-s",
            &selection_color(accent, 0.12),
            "-B",
            &selection_color(accent, 0.20),
            "-w",
            "2",
        ]);
    }
    let output = core::with_pdeathsig(cmd).output().await?;
    let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    Ok((output.status.success() && !value.is_empty()).then_some(value))
}

async fn destination(kind: &str, folder: &str, stem: &str, extension: &str) -> io::Result<PathBuf> {
    let dir = core::command("xdg-user-dir")
        .arg(kind.to_uppercase())
        .output()
        .await
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .filter(|p| p.is_absolute() && *p != paths::home())
        .unwrap_or_else(|| paths::home().join(kind))
        .join(folder);
    fs::create_dir_all(&dir)?;
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S_%3f");
    Ok(dir.join(format!("{stem}_{stamp}.{extension}")))
}

pub(super) async fn copy(bytes: &[u8], image: bool) -> io::Result<()> {
    let mime = if image { "image/png" } else { "text/plain;charset=utf-8" };
    if clipboard::copy_data(bytes, image) {
        return Ok(());
    }
    let mut child = core::command("wl-copy").args(["--type", mime]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    child.stdin.take().unwrap().write_all(bytes).await?;
    if child.status().await?.success() { Ok(()) } else { Err(io::Error::other("Could not copy to the clipboard.")) }
}

async fn screenshot(mut grim: Command) -> io::Result<()> {
    let file = destination("Pictures", "Screenshots", "Screenshot", "png").await?;
    grim.arg("-");
    let output = core::with_pdeathsig(grim).output().await?;
    if !output.status.success() || output.stdout.is_empty() {
        return Err(io::Error::other("Could not capture the screen."));
    }
    let path = file.display().to_string();
    let png = blocking::unblock(move || files::write_new(&file, &output.stdout).map(|()| output.stdout)).await?;
    let title = if copy(&png, true).await.is_ok() { "Screenshot copied" } else { "Screenshot saved without copying" };
    let saved = format!("Saved as {}", basename(&path));
    if launch::has_command("swappy") {
        notifications::toast(
            title,
            &saved,
            &[("edit", "Annotate")],
            Some(Rc::new(move |act| {
                if act == "edit" {
                    launch::run("swappy", &["swappy".into(), "-f".into(), path.clone(), "-o".into(), path.clone()], None);
                }
            })),
        );
    } else {
        toast_open(title, &saved, &path);
    }
    Ok(())
}

async fn recognize(mut grim: Command, ocr: bool) -> io::Result<()> {
    grim.args(["-t", "png", "-"]);
    let mut capture = core::with_pdeathsig(grim).stdout(Stdio::piped()).kill_on_drop(true).spawn()?;
    let pipe = capture.stdout.take().unwrap().into_stdio().await?;
    let mut reader = if ocr { program("tesseract") } else { program("zbarimg") };
    if ocr {
        let languages = &settings::get().tools.ocr_languages;
        reader.args(["stdin", "stdout", "-l", if languages.is_empty() { "eng" } else { languages }, "--psm", "6"]);
    } else {
        reader.args(["-q", "--raw", "-1", "-"]);
    }
    let output = core::with_pdeathsig(reader).stdin(pipe).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?.output().await?;
    let cap_status = capture.status().await?;
    let reader_err = !output.status.success() && (ocr || output.status.code() != Some(4));
    // Report the reader's error if it exited early and gave grim SIGPIPE (or if grim succeeded).
    if reader_err && (cap_status.success() || cap_status.signal() == Some(libc::SIGPIPE)) {
        let err = preview(&String::from_utf8_lossy(&output.stderr));
        return Err(io::Error::other(if err.is_empty() { "Could not read the selection.".into() } else { err }));
    }
    if !cap_status.success() {
        return Err(io::Error::other("Could not capture the selection."));
    }
    if reader_err {
        return Err(io::Error::other(preview(&String::from_utf8_lossy(&output.stderr))));
    }
    let value = String::from_utf8_lossy(&output.stdout).replace('\u{c}', "");
    let text = value.trim_end_matches(['\r', '\n']);
    if text.is_empty() {
        let (title, body) =
            if ocr { ("No text found", "Try a larger area or sharper text.") } else { ("No code found", "Drag around the whole QR code or barcode.") };
        notifications::toast(title, body, &[], None);
    } else {
        copy(text.as_bytes(), false).await?;
        if !ocr && (text.starts_with("http://") || text.starts_with("https://")) {
            toast_open("Link copied", &preview(text), text);
        } else {
            notifications::toast(if ocr { "Text copied" } else { "Code copied" }, &preview(text), &[], None);
        }
    }
    Ok(())
}

async fn record(mut cmd: Command) -> io::Result<()> {
    let Some(_lock) = lock("record.lock")? else { return Ok(()) };
    if super::read_running_recorder_pid().is_some() {
        return Ok(());
    }
    let dir = paths::own_runtime_dir();
    let target = destination("Videos", "Recordings", "Recording", "mp4").await?;
    let log = File::create(dir.join("record.log"))?;
    cmd.arg("--audio").arg("-f").arg(&target);
    // SAFETY: setsid is async-signal-safe and detaches the recorder from the shell's terminal.
    unsafe {
        cmd.pre_exec(|| if libc::setsid() == -1 { Err(io::Error::last_os_error()) } else { Ok(()) });
    }
    let mut recorder = core::adopt(cmd).stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log).spawn()?;
    let pid = recorder.id();
    let pid_file = dir.join("record.pid");
    let file = dir.join("record.file");
    if let Err(e) = files::write_atomic(&file, target.as_os_str().as_encoded_bytes()).and_then(|()| files::write_atomic(&pid_file, pid.to_string())) {
        let _ = recorder.kill();
        return Err(e);
    }
    super::track_recording(pid as libc::pid_t, SystemTime::now(), Some(target.display().to_string()), Some(recorder));
    Ok(())
}

pub(super) async fn run(id: &str, mode: &str) -> io::Result<()> {
    if id == "color" {
        if let Some(value) = select(true).await?
            && value.len() == 7
            && value.starts_with('#')
            && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
        {
            copy(value.as_bytes(), false).await?;
            notifications::toast("Color copied", &value, &[], None);
        }
        return Ok(());
    }
    let mut cmd = program(if id == "record" { "wf-recorder" } else { "grim" });
    if mode == "screen" {
        let output = focused_output();
        if !output.is_empty() {
            cmd.args(["-o", &output]);
        }
    } else if let Some(region) = select(false).await? {
        cmd.args(["-g", &region]);
    } else {
        return Ok(());
    }
    match id {
        "record" => record(cmd).await,
        "screenshot" => screenshot(cmd).await,
        _ => recognize(cmd, id == "ocr").await,
    }
}
