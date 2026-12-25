//! Someone speaking into the microphone, and a model that hears every word.
use std::{
    cell::Cell,
    fs,
    io::Write,
    process::Run,
    time::{Duration, Instant},
};

use async_io::Async;
use futures_lite::{AsyncBufReadExt, AsyncReadExt, io::BufReader};
use serde_json::{Value, json};

const SAID: &str = "Hi Ana, the train gets in at ten past six, so I’ll go straight to the restaurant. Could you ask them for a table by the window?";
/// Seconds before the first word, and for each.
const BREATH: f64 = 0.4;
const WORD: f64 = 0.3;

const RATE: f64 = 16_000.0;

thread_local! {
    /// Seconds recorded so far.
    static RECORDED: Cell<f64> = const { Cell::new(0.0) };
}

/// The speech model, as if it had been downloaded before.
pub fn start() {
    let _ = fs::write("/usr/lib/libonnxruntime.so", "");
    for part in ["encoder-model.int8.onnx", "decoder_joint-model.int8.onnx", "vocab.txt"] {
        let _ = fs::write(format!("{}/.local/share/speshell/parakeet/tdt-v3-int8/{part}", fs::HOME), "");
    }
}

/// How loud the voice is at a moment: up and down with each word, and still at the end.
fn loudness(at: f64) -> f64 {
    let word = (at - BREATH) / WORD;
    if word < 0.0 || word >= SAID.split(' ').count() as f64 {
        return 0.0;
    }
    let stress = 0.65 + 0.35 * (word.floor() * 2.3).sin();
    3600.0 * stress * (word.fract() * std::f64::consts::PI).sin().max(0.12)
}

/// `pw-record`: 16-bit mono, until it is told to end.
pub fn record(mut run: Run) {
    let _ = slint::spawn_local(async move {
        let (start, mut sent) = (Instant::now(), 0);
        while !run.stopped() {
            async_io::Timer::after(Duration::from_millis(60)).await;
            let now = (start.elapsed().as_secs_f64() * RATE) as usize;
            let voice = (sent..now).map(|n| n as f64 / RATE).map(|at| (loudness(at) * (at * 180.0 * std::f64::consts::TAU).sin()) as i16);
            let pcm: Vec<u8> = voice.flat_map(i16::to_le_bytes).collect();
            sent = now;
            RECORDED.set(now as f64 / RATE);
            if run.out.write_all(&pcm).is_err() {
                break;
            }
        }
    });
}

/// `speshell --speech-worker`: gives the words in each stretch of the recording it is sent, with their times.
pub fn worker(mut run: Run) {
    let _ = slint::spawn_local(async move {
        let Ok(input) = run.input.try_clone().and_then(Async::new) else { return };
        let mut input = BufReader::new(input);
        let mut vocabulary = String::new();
        if input.read_line(&mut vocabulary).await.is_err() {
            return;
        }
        async_io::Timer::after(Duration::from_millis(350)).await;
        let _ = writeln!(run.out, "ready");
        let mut size = [0; 4];
        while input.read_exact(&mut size).await.is_ok() {
            let mut pcm = vec![0; u32::from_le_bytes(size) as usize];
            if input.read_exact(&mut pcm).await.is_err() {
                break;
            }
            // Each goes up to the present.
            let (length, now) = (pcm.len() as f64 / 2.0 / RATE, RECORDED.get());
            let word = |(n, word): (usize, &str)| {
                let start = BREATH + n as f64 * WORD - (now - length);
                (start > -WORD / 2.0 && start + WORD <= length).then(|| json!({ "text": format!(" {word}"), "start": start, "end": start + WORD }))
            };
            let _ = writeln!(run.out, "{}", Value::from_iter(SAID.split(' ').enumerate().filter_map(word)));
        }
    });
}
