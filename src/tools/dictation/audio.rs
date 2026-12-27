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

pub(super) const RATE: usize = 16_000;
pub(super) const SECOND: usize = RATE * 2;
/// Loudness is measured in frames of 30 ms.
const FRAME: usize = 480;
const LEVEL_EVERY: Duration = Duration::from_millis(80);

/// A recording: 16-bit mono at `RATE`.
#[derive(Default)]
pub(super) struct Audio {
    /// The part still to transcribe.
    pcm: Vec<u8>,
    /// How many bytes came before `pcm`.
    dropped: usize,
    /// How loud each `FRAME` of the whole recording is.
    loudness: Vec<f64>,
}

impl Audio {
    fn hear(&mut self, pcm: &[u8]) {
        self.pcm.extend_from_slice(pcm);
        let unheard = self.measured();
        for frame in self.pcm[unheard..].as_chunks::<{ FRAME * 2 }>().0 {
            let sum: f64 = frame.as_chunks::<2>().0.iter().map(|&b| f64::from(i16::from_le_bytes(b)).powi(2)).sum();
            self.loudness.push((sum / FRAME as f64).sqrt());
        }
    }

    /// How much of `pcm` has its loudness.
    fn measured(&self) -> usize {
        self.loudness.len() * FRAME * 2 - self.dropped
    }

    /// Where `seconds` into the recording is in `pcm`.
    fn index(&self, seconds: f64) -> usize {
        ((seconds * RATE as f64) as usize * 2).saturating_sub(self.dropped).min(self.pcm.len())
    }

    pub(super) fn seconds(&self) -> f64 {
        (self.dropped + self.pcm.len()) as f64 / SECOND as f64
    }

    pub(super) fn since(&self, seconds: f64) -> Vec<u8> {
        self.pcm[self.index(seconds)..self.pcm.len() & !1].to_vec()
    }

    pub(super) fn forget_before(&mut self, seconds: f64) {
        self.take(self.index(seconds).min(self.measured()));
    }

    /// Hands over what is new: whole frames, or all of it once the recording is `over`.
    pub(super) fn take_new(&mut self, over: bool) -> Vec<u8> {
        self.take(if over { self.pcm.len() & !1 } else { self.measured() })
    }

    fn take(&mut self, bytes: usize) -> Vec<u8> {
        self.dropped += bytes;
        self.pcm.drain(..bytes).collect()
    }

    /// How loud speech is at least, going by the quietest tenth of the recording.
    pub(super) fn speech_threshold(&self) -> f64 {
        if self.loudness.is_empty() {
            return f64::INFINITY;
        }
        let mut sample: Vec<f64> = self.loudness.iter().step_by((self.loudness.len() / 500).max(1)).copied().collect();
        let tenth = sample.len() / 10;
        let (_, quiet, _) = sample.select_nth_unstable_by(tenth, f64::total_cmp);
        (3.0 * *quiet).max(100.0)
    }

    /// Seconds of speech after `since`.
    pub(super) fn speech(&self, since: f64, threshold: f64) -> f64 {
        let start = ((since * RATE as f64 / FRAME as f64) as usize).min(self.loudness.len());
        self.loudness[start..].iter().filter(|&&v| v > threshold).count() as f64 * FRAME as f64 / RATE as f64
    }

    /// Whether the last 300 ms had no speech.
    pub(super) fn paused(&self, threshold: f64) -> bool {
        self.loudness.last_chunk::<10>().is_some_and(|last| last.iter().all(|&v| v <= threshold))
    }

    /// The level to show, from 0 to 1.
    fn level(&self) -> f32 {
        let recent = self.loudness.iter().rev().take(3).copied().fold(0.0, f64::max);
        (((recent / 3000.0).min(1.0).sqrt() * 100.0).round() / 100.0) as f32
    }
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

/// Fills `audio` until the recorder ends, then closes `_open`.
pub(super) async fn listen(mut microphone: ChildStdout, audio: &RefCell<Audio>, _open: Sender<()>) -> Result<(), String> {
    let (mut buffer, mut shown) = ([0; 1600], Instant::now());
    while let Ok(n @ 1..) = microphone.read(&mut buffer).await {
        audio.borrow_mut().hear(&buffer[..n]);
        if shown.elapsed() >= LEVEL_EVERY {
            shown = Instant::now();
            super::view::publish_level(audio.borrow().level());
        }
    }
    if super::listening() {
        if audio.borrow().seconds() == 0.0 {
            return Err("Couldn't record the microphone.".into());
        }
        super::cut_off();
    }
    Ok(())
}
