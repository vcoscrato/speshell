//! What each tool does with what is picked.

use std::{
    fs::{self, File},
    io,
    path::PathBuf,
    process::{Command, Stdio},
    rc::Rc,
};

use futures_lite::AsyncWriteExt;

use super::{
    Tool, basename, preview,
    recorder::{self, Take},
    select::{self, Picked},
    toast_open,
};
use crate::core::{self, files, launch, paths, settings};
use crate::{clipboard, notifications};

pub(super) fn program(name: &str) -> Command {
    let mut cmd = Command::new(name);
    if let Some(env) = launch::start_env() {
        cmd.env_clear().envs(env.iter().cloned());
    }
    cmd
}

pub(super) fn lock(name: &str) -> io::Result<Option<File>> {
    let file = File::create(paths::own_runtime_dir().join(name))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}

/// A folder of ours in the user's own of that kind.
pub(super) async fn folder(kind: &str, name: &str) -> io::Result<PathBuf> {
    let dir = core::command("xdg-user-dir")
        .arg(kind.to_uppercase())
        .output()
        .await
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .filter(|p| p.is_absolute() && *p != paths::home())
        .unwrap_or_else(|| paths::home().join(kind))
        .join(name);
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub(super) async fn destination(kind: &str, name: &str, stem: &str, extension: &str) -> io::Result<PathBuf> {
    let dir = folder(kind, name).await?;
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S_%3f");
    Ok(dir.join(format!("{stem}_{stamp}.{extension}")))
}

fn copy(text: &str) -> io::Result<()> {
    if clipboard::copy_text(text) { Ok(()) } else { Err(io::Error::other("Could not copy to the clipboard.")) }
}

pub(super) fn png(picture: &image::RgbaImage) -> io::Result<Vec<u8>> {
    let mut png = io::Cursor::new(Vec::new());
    image::DynamicImage::from(picture.clone()).into_rgb8().write_to(&mut png, image::ImageFormat::Png).map_err(io::Error::other)?;
    Ok(png.into_inner())
}

async fn screenshot(picked: Picked) -> io::Result<()> {
    let file = destination("Pictures", "Screenshots", "Screenshot", "png").await?;
    let path = file.display().to_string();
    let png = blocking::unblock(move || {
        let png = png(&picked.crop())?;
        files::write_new(&file, &png).map(|()| png)
    })
    .await?;
    crate::audio::cues::screenshot();
    let title = if clipboard::copy_image(&png) { "Screenshot copied" } else { "Screenshot saved without copying" };
    let saved = format!("Saved as {}", basename(&path));
    notifications::toast(
        title,
        &saved,
        &[("edit", "Draw on it")],
        Some(Rc::new(move |act| {
            if act == "edit" {
                let path = PathBuf::from(&path);
                let _ = slint::spawn_local(async move {
                    if let Err(e) = super::annotate::open(path).await {
                        notifications::toast("Could not open the screenshot", &e.to_string(), &[], None);
                    }
                });
            }
        })),
    );
    Ok(())
}

async fn read_text(picked: Picked) -> io::Result<()> {
    let picture = blocking::unblock(move || png(&picked.crop())).await?;
    let mut reader = program("tesseract");
    let languages = &settings::get().tools.ocr_languages;
    reader.args(["stdin", "stdout", "-l", if languages.is_empty() { "eng" } else { languages }, "--psm", "6"]);
    let mut reader = core::with_pdeathsig(reader).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let mut pipe = reader.stdin.take().expect("a pipe");
    let _ = pipe.write_all(&picture).await;
    drop(pipe);
    let output = reader.output().await?;
    if !output.status.success() {
        let err = preview(&String::from_utf8_lossy(&output.stderr));
        return Err(io::Error::other(if err.is_empty() { "Could not read the selection.".into() } else { err }));
    }
    let value = String::from_utf8_lossy(&output.stdout).replace('\u{c}', "");
    let text = value.trim_end_matches(['\r', '\n']);
    if text.is_empty() {
        notifications::toast("No text found", "Try a larger area or sharper text.", &[], None);
    } else {
        copy(text)?;
        notifications::toast("Text copied", &preview(text), &[], None);
    }
    Ok(())
}

/// The QR codes and barcodes in a picture; slow, for a thread.
fn codes(picture: &image::RgbaImage) -> Vec<String> {
    let (w, h) = picture.dimensions();
    let luma = image::DynamicImage::from(picture.clone()).into_luma8().into_raw();
    let found = rxing::helpers::detect_multiple_in_luma(luma, w, h).unwrap_or_default();
    let mut codes: Vec<String> = found.iter().map(|code| code.getText().to_string()).collect();
    codes.sort();
    codes.dedup();
    codes
}

/// Reads the one code on the screens at once; an area is only asked for when there are more, or none is found.
async fn read_code() -> io::Result<()> {
    let screens = select::screens().await?;
    let mut found = blocking::unblock(move || screens.iter().flat_map(|s| codes(&s.crop())).collect::<Vec<_>>()).await;
    if found.len() != 1 {
        let Some(picked) = select::pick(Tool::Qr).await? else { return Ok(()) };
        found = blocking::unblock(move || codes(&picked.crop())).await;
    }
    let Some(text) = found.first() else {
        notifications::toast("No code found", "Drag around the whole QR code or barcode.", &[], None);
        return Ok(());
    };
    copy(text)?;
    if text.starts_with("http://") || text.starts_with("https://") {
        toast_open("Link copied", &preview(text), text);
    } else {
        notifications::toast("Code copied", &preview(text), &[], None);
    }
    Ok(())
}

fn focused() -> io::Result<String> {
    select::focused().ok_or_else(|| io::Error::other("There is no screen."))
}

/// Starts to keep the last seconds of the screen in use, then saves them each time.
async fn clip() -> io::Result<()> {
    if Take::Clips.since().is_some() {
        return recorder::save_clip().await;
    }
    recorder::start(Take::Clips, &focused()?).await?;
    let about = format!("Clip again to save the last {} seconds.", recorder::KEPT);
    notifications::toast("Clips are on", &about, &[], None);
    Ok(())
}

pub(super) async fn run(tool: Tool, screen: bool) -> io::Result<()> {
    if tool == Tool::Qr {
        return read_code().await;
    }
    if tool == Tool::Clip {
        return clip().await;
    }
    if tool == Tool::Record && screen {
        return recorder::start(Take::Recording, &focused()?).await;
    }
    let picked = if screen { Some(select::screen().await?) } else { select::pick(tool).await? };
    let Some(picked) = picked else { return Ok(()) };
    match tool {
        Tool::Record => recorder::start(Take::Recording, &picked.geometry()).await,
        Tool::Screenshot => screenshot(picked).await,
        Tool::Ocr => read_text(picked).await,
        Tool::Color => {
            let [r, g, b] = picked.color();
            let value = format!("#{r:02x}{g:02x}{b:02x}");
            copy(&value)?;
            notifications::toast("Color copied", &value, &[], None);
            Ok(())
        }
        Tool::Qr | Tool::Clip | Tool::Dictate => Ok(()),
    }
}
