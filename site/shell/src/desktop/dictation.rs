//! Someone speaking into the microphone, and a model that hears every word.
use std::{
    io::Write,
    process::Run,
    time::{Duration, Instant},
};

use async_io::Async;
use futures_lite::AsyncReadExt;
use serde_json::json;

const SAID: &str = "Hi Ana, the train gets in at ten past six, so I’ll go straight to the restaurant. Could you ask them for a table by the window?";
/// Seconds before the first word, and for each.
const BREATH: f64 = 0.4;
const WORD: f64 = 0.3;

const RATE: f64 = 16_000.0;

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
            if run.out.write_all(&pcm).is_err() {
                break;
            }
        }
    });
}

/// `speshell --speech-worker`: gives the words as they are said, and each sentence for good once it ends.
pub fn worker(mut run: Run) {
    let _ = slint::spawn_local(async move {
        let Ok(mut input) = run.input.try_clone().and_then(Async::new) else { return };
        let (mut pcm, mut heard, mut said) = ([0; 4096], 0, 0);
        while let Ok(n @ 1..) = input.read(&mut pcm).await {
            heard += n;
            let words = ((heard as f64 / 2.0 / RATE - BREATH) / WORD).max(0.0) as usize;
            if words.min(SAID.split(' ').count()) > said {
                said += 1;
                let text = up_to(said);
                let (settled, pending) = text.split_at(text.rfind(['.', '?']).map_or(0, |end| end + 1));
                let _ = writeln!(run.out, "{}", json!({ "Words": { "settled": settled, "pending": pending.trim() } }));
            }
        }
        let _ = writeln!(run.out, "{}", json!({ "Done": up_to(said) }));
    });
}

fn up_to(words: usize) -> String {
    SAID.split(' ').take(words).collect::<Vec<_>>().join(" ")
}
