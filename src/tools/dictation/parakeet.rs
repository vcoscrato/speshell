//! On-demand CPU inference. A child of this executable owns ONNX and its thread
//! pools so unloading releases the entire runtime, even after a failed load.

use std::{
    cell::RefCell,
    io::{self, BufRead, Read, Write},
    path::Path,
    process::{Command, Stdio},
    rc::Rc,
    time::Duration,
};

use async_channel::{Receiver, Sender};
use futures_lite::{AsyncBufReadExt, AsyncWriteExt, future, io::BufReader};
use parakeet_rs::{ExecutionConfig, ParakeetTDT, TimestampMode, Transcriber};

use super::{
    audio::{Audio, RATE, SECOND},
    model::Local,
    transcript::{self, Stream, Word},
};
use crate::SpeechModel;
use crate::core::{self, Task, settings};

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
        if !len.is_multiple_of(2) || len > 3600 * SECOND {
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

struct Engine {
    model: Local,
    requests: Sender<Request>,
    /// Owns the child, and ends as it does.
    _io: Task,
}

thread_local! {
    /// Kept loaded for the next dictation until `UNLOAD` fires.
    static ENGINE: RefCell<Option<Rc<Engine>>> = const { RefCell::new(None) };
    static UNLOAD: slint::Timer = slint::Timer::default();
}

impl Engine {
    async fn start(model: Local) -> Result<Self, String> {
        let mut command = Command::new("/proc/self/exe");
        command.arg("--speech-worker").arg(&model.dir).env("ORT_DYLIB_PATH", RUNTIME);
        let mut child = core::with_pdeathsig(command)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Couldn't start Parakeet: {e}"))?;
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        let init = async {
            let message = serde_json::to_string(&model.vocabulary)?;
            input.write_all(format!("{message}\n").as_bytes()).await?;
            output.read_line(&mut line).await?;
            Ok::<_, io::Error>(line.trim() == "ready")
        };
        if !matches!(init.await, Ok(true)) {
            return Err("Couldn't load Parakeet. Check onnxruntime-cpu and the speech model.".into());
        }

        // The end of a recording drops the preview it waits for. Always drain that reply before
        // sending another request, so a late preview can never become final text.
        let (requests, queue) = async_channel::bounded::<Request>(1);
        let io = core::spawn(async move {
            let serve = async {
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
                    let Some(Ok(words)) = core::within(TIMEOUT, exchange).await else { break };
                    let _ = request.reply.try_send(words);
                }
            };
            let exited = async {
                let _ = child.status().await;
            };
            future::or(serve, exited).await;
        });
        Ok(Self { model, requests, _io: io })
    }

    async fn transcribe(&self, pcm: Vec<u8>) -> Result<Vec<Word>, String> {
        let (reply, result) = async_channel::bounded(1);
        let _ = self.requests.send(Request { pcm, reply }).await;
        result.recv().await.map_err(|_| "Parakeet stopped responding.".into())
    }
}

async fn load(model: Local) -> Result<Rc<Engine>, String> {
    UNLOAD.with(slint::Timer::stop);
    if let Some(engine) = ENGINE.with_borrow(Clone::clone).filter(|e| e.model == model && !e.requests.is_closed()) {
        return Ok(engine);
    }
    ENGINE.set(None);
    model.ensure(|progress| super::preparing(SpeechModel::Downloading, progress)).await?;
    super::preparing(SpeechModel::Loading, 0.0);
    let engine = Rc::new(core::within(TIMEOUT, Engine::start(model)).await.ok_or("Loading the speech model timed out.")??);
    ENGINE.set(Some(engine.clone()));
    super::preparing(SpeechModel::Ready, 0.0);
    Ok(engine)
}

/// Frees the engine's memory once no dictation has needed it for a while.
pub(super) fn unload_later() {
    let minutes = settings::get().tools.dictation_idle_minutes as u64;
    UNLOAD.with(|t| t.start(slint::TimerMode::SingleShot, Duration::from_secs(minutes * 60), || ENGINE.set(None)));
}

/// Transcribes `audio` again and again while it grows, then once more when the recording is `over`.
pub(super) async fn transcribe(audio: &RefCell<Audio>, over: &Receiver<()>, model: Local) -> Result<String, String> {
    let engine = load(model).await?;
    let mut stream = Stream::default();
    let ended = async {
        let _ = over.recv().await;
        Ok(())
    };
    future::or(ended, preview(audio, &engine, &mut stream)).await?;
    let (rest, spoken) = {
        let audio = audio.borrow();
        (audio.since(stream.offset), audio.speech(stream.offset, audio.speech_threshold()))
    };
    let tail = if spoken < 0.3 { Vec::new() } else { engine.transcribe(rest).await? };
    Ok(transcript::finish(stream.committed().to_owned(), &tail))
}

async fn preview(audio: &RefCell<Audio>, engine: &Engine, stream: &mut Stream) -> Result<(), String> {
    let mut heard = 0.0;
    loop {
        async_io::Timer::after(Duration::from_millis(100)).await;
        let pcm = {
            let mut audio = audio.borrow_mut();
            let (length, threshold) = (audio.seconds(), audio.speech_threshold());
            if length - heard < 0.4 {
                continue;
            }
            if stream.pending.is_empty() && audio.speech(heard, threshold) < 0.1 {
                if audio.paused(threshold) {
                    stream.commit(length);
                    audio.forget_before(stream.offset);
                }
                continue;
            }
            if audio.speech(stream.offset, threshold) < 0.5 {
                continue;
            }
            heard = length;
            audio.since(stream.offset)
        };
        let (settled, pending) = stream.apply_pass(engine.transcribe(pcm).await?, heard);
        super::show_words(&settled, &pending);
    }
}
