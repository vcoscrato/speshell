//! The microphone, through pw-record, and how loud it is.

use std::{
    cell::RefCell,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use async_channel::Sender;
use async_process::{Child, ChildStdout};
use futures_lite::AsyncReadExt;

use crate::core;

const RATE: usize = 16_000;
const LEVEL_EVERY: Duration = Duration::from_millis(80);

/// The level to show for some sound, from 0 to 1.
fn level(pcm: &[u8]) -> f32 {
    let samples = pcm.as_chunks::<2>().0;
    let sum: f32 = samples.iter().map(|&s| f32::from(i16::from_le_bytes(s)).powi(2)).sum();
    let loudness = (sum / samples.len().max(1) as f32).sqrt();
    ((loudness / 3000.0).min(1.0).sqrt() * 100.0).round() / 100.0
}

pub(super) fn record() -> Result<(Child, ChildStdout), String> {
    let mut command = Command::new("pw-record");
    command.args(["--raw", &format!("--rate={RATE}"), "--channels=1", "--format=s16", "-P", r#"{ application.name = "Speshell dictation" }"#, "-"]);
    let mut child = core::with_pdeathsig(command)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Couldn't record the microphone.")?;
    let microphone = child.stdout.take().unwrap();
    Ok((child, microphone))
}

/// Has the recorder write out what it still holds and end.
pub(super) async fn end(mut recorder: Child) {
    unsafe {
        libc::kill(recorder.id() as libc::pid_t, libc::SIGINT);
    }
    if core::within(Duration::from_secs(1), recorder.status()).await.is_none() {
        let _ = recorder.kill();
    }
}

/// Fills `audio`, 16-bit mono at `RATE`, until the recorder ends, then closes `_open`.
pub(super) async fn listen(mut microphone: ChildStdout, audio: &RefCell<Vec<u8>>, _open: Sender<()>) -> Result<(), String> {
    let (mut buffer, mut loudest, mut shown, mut heard) = ([0; 1600], 0.0_f32, Instant::now(), false);
    while let Ok(n @ 1..) = microphone.read(&mut buffer).await {
        heard = true;
        audio.borrow_mut().extend_from_slice(&buffer[..n]);
        loudest = loudest.max(level(&buffer[..n]));
        if shown.elapsed() >= LEVEL_EVERY {
            super::view::publish_level(std::mem::take(&mut loudest));
            shown = Instant::now();
        }
    }
    if super::listening() {
        if !heard {
            return Err("Couldn't record the microphone.".into());
        }
        super::cut_off();
    }
    Ok(())
}
