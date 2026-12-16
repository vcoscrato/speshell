//! On-demand CPU inference. A child of this executable owns ONNX and its thread
//! pools so unloading releases the entire runtime, even after a failed load.

use super::{RATE, transcript::Word};
use crate::core::with_pdeathsig;
use crate::core::{self, Task};
use async_channel::Sender;
use async_process::Child;
use futures_lite::{AsyncBufReadExt, AsyncWriteExt, io::BufReader};
use parakeet_rs::{ExecutionConfig, ParakeetTDT, TimestampMode, Transcriber};
use std::{
    io::{self, BufRead, Read, Write},
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

pub(super) const RUNTIME: &str = "/usr/lib/libonnxruntime.so";
const TIMEOUT: Duration = Duration::from_secs(120);

pub(crate) fn worker(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let (mut input, mut output) = (io::stdin().lock(), io::stdout().lock());
    let mut line = String::new();
    input.read_line(&mut line)?;
    let vocabulary: String = serde_json::from_str(&line)?;
    let env = parakeet_rs::ort::init().build()?;
    let threads = std::thread::available_parallelism().map_or(1, usize::from).min(4);
    let config = ExecutionConfig::new().with_environment(env).with_intra_threads(threads);
    let mut model = ParakeetTDT::from_pretrained(dir, Some(config))?;
    // ONNX repacks the weights at load time. Return the temporary copy
    // (about 580 MiB with glibc) before waiting for the first recording.
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::malloc_trim(0);
    }
    let phrases: Vec<_> = vocabulary.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    if !phrases.is_empty() {
        model.set_hotwords(&phrases, 1.5);
    }
    writeln!(output, "ready")?;
    output.flush()?;
    let mut pcm = Vec::new();
    while !input.fill_buf()?.is_empty() {
        let mut size = [0; 4];
        input.read_exact(&mut size)?;
        let len = u32::from_le_bytes(size) as usize;
        if !len.is_multiple_of(2) || len > 3600 * super::SECOND {
            return Err("Invalid audio length".into());
        }
        pcm.resize(len, 0);
        input.read_exact(&mut pcm)?;
        let samples = pcm.as_chunks::<2>().0.iter().map(|&b| i16::from_le_bytes(b) as f32 / 32768.0).collect();
        let pass = model.transcribe_samples(samples, RATE as u32, 1, Some(TimestampMode::Tokens))?;
        let mut words = Vec::new();
        for token in pass.tokens {
            Word::append(&mut words, &token.text, token.start.into(), token.end.into());
        }
        serde_json::to_writer(&mut output, &words)?;
        writeln!(output)?;
        output.flush()?;
    }
    Ok(())
}

struct Request {
    pcm: Vec<u8>,
    reply: Sender<Vec<Word>>,
}

#[derive(Clone)]
pub(super) struct Client {
    requests: Sender<Request>,
    _io: std::rc::Rc<Task>,
}

impl Client {
    pub(super) async fn start(dir: &Path, vocabulary: &str) -> Result<(Child, Self), String> {
        let mut command = Command::new("/proc/self/exe");
        command.arg("--speech-worker").arg(dir).env("ORT_DYLIB_PATH", RUNTIME);
        let mut child = with_pdeathsig(command)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Couldn't start Parakeet: {e}"))?;
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        let init = async {
            let message = serde_json::to_string(vocabulary)?;
            input.write_all(format!("{message}\n").as_bytes()).await?;
            output.read_line(&mut line).await?;
            Ok::<_, io::Error>(line.trim() == "ready")
        };
        if !matches!(init.await, Ok(true)) {
            return Err("Couldn't load Parakeet. Check onnxruntime-cpu and the speech model.".into());
        }

        // Finishing cancels the preview future. Always drain its reply before
        // sending another request, so a late preview can never become final text.
        let (requests, queue) = async_channel::bounded::<Request>(1);
        let task = core::spawn(async move {
            while let Ok(request) = queue.recv().await {
                if request.reply.is_closed() {
                    continue;
                }
                let exchange = async {
                    input.write_all(&(request.pcm.len() as u32).to_le_bytes()).await?;
                    input.write_all(&request.pcm).await?;
                    line.clear();
                    output.read_line(&mut line).await?;
                    Ok::<_, io::Error>(serde_json::from_str(&line)?)
                };
                let Some(Ok(words)) = core::within(TIMEOUT, exchange).await else {
                    break;
                };
                let _ = request.reply.try_send(words);
            }
        });
        Ok((child, Self { requests, _io: std::rc::Rc::new(task) }))
    }

    pub(super) fn is_closed(&self) -> bool {
        self.requests.is_closed()
    }

    pub(super) async fn transcribe(&self, pcm: Vec<u8>) -> Result<Vec<Word>, String> {
        let (reply, result) = async_channel::bounded(1);
        let _ = self.requests.send(Request { pcm, reply }).await;
        result.recv().await.map_err(|_| "Parakeet stopped responding.".into())
    }
}
