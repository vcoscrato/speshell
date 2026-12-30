//! Live transcription on this computer. The microphone streams to a child (`worker`), which sends back
//! what it hears as it is spoken.

use std::{
    cell::RefCell,
    process::{Command, Stdio},
    time::Duration,
};

use async_channel::Receiver;
use futures_lite::{AsyncBufReadExt, AsyncWriteExt, StreamExt, future, io::BufReader};
use serde::{Deserialize, Serialize};

use crate::core::{self, settings::Tools};

const CHUNK: Duration = Duration::from_millis(100);

/// What the child has to say.
#[derive(Serialize, Deserialize)]
pub(super) enum News {
    /// How much of the model has come, from 0 to 1.
    Downloading(f32),
    Ready,
    /// The words so far: those that will stay, and those still being heard.
    Words {
        settled: String,
        pending: String,
    },
    /// The final text.
    Done(String),
    Failed(String),
}

/// Streams `audio` to the model until the recording is `over` and its last words have come.
pub(super) async fn transcribe(audio: &RefCell<Vec<u8>>, over: &Receiver<()>, tools: &Tools) -> Result<String, String> {
    let mut command = Command::new("/proc/self/exe");
    command.arg("--speech-worker").arg(&tools.dictation_language);
    // It ends by itself once its input does, also when the dictation is discarded.
    let mut child =
        core::with_pdeathsig(command).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| format!("Couldn't start the speech model: {e}"))?;
    let mut input = child.stdin.take().unwrap();
    let mut news = BufReader::new(child.stdout.take().unwrap()).lines();
    let send = async move {
        loop {
            let over = over.is_closed();
            let pcm = audio.take();
            // Why it takes no more is for the child to say.
            if input.write_all(&pcm).await.is_err() || over {
                break;
            }
            async_io::Timer::after(CHUNK).await;
        }
        drop(input);
        future::pending().await
    };
    let hear = async {
        while let Some(Ok(line)) = news.next().await {
            match serde_json::from_str(&line) {
                Ok(News::Downloading(progress)) => super::downloading(Some(progress)),
                Ok(News::Ready) => super::downloading(None),
                Ok(News::Words { settled, pending }) => super::show_words(&settled, &pending),
                Ok(News::Done(text)) => return Ok(text),
                Ok(News::Failed(error)) => return Err(error),
                Err(_) => break,
            }
        }
        Err("The speech model stopped.".into())
    };
    future::or(hear, send).await
}
