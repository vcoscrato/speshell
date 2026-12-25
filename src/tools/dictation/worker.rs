//! The speech model, in a child of this executable that owns ONNX and its thread pools: it takes the
//! vocabulary and stretches of sound on its input, and gives their words.
use std::{
    error::Error,
    io::{self, BufRead, Read, Write},
    path::Path,
};

use parakeet_rs::{ExecutionConfig, ParakeetTDT, TimestampMode, Transcriber};

use super::{
    audio::{RATE, SECOND},
    transcript::Word,
};

pub(crate) fn run(dir: &Path) -> Result<(), Box<dyn Error>> {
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
