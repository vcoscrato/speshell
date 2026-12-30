//! Speech to text by TinyASR, in a child of this executable that lasts one dictation, so neither its
//! memory nor a fault of its stays with the shell. The microphone's sound comes in on its input, and
//! `News` goes out, one to a line.

use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use flate2::read::GzDecoder;
use serde::Deserialize;
use tinyasr::{Event, Files, Models, Session, Word};

use super::tinyasr::News;
use crate::core::{files, paths};

const SOURCE: &str = "https://huggingface.co";
const REPOSITORY: &str = "TelegramMessenger/TinyASR";
/// Tells speech from silence, in any language.
const VOICE: &str = "silero_vad.onnx";
/// How old the models get before newer ones are looked for.
const FRESH: Duration = Duration::from_secs(7 * 24 * 60 * 60);

pub(crate) fn run(language: &str) {
    let dir = paths::data_dir().join("tinyasr");
    let kept = find(&dir, |name| speaks(name, language)).zip(find(&dir, |name| name == VOICE));
    let models = match kept.as_ref().and_then(|(speech, voice)| load(&fs::read(speech).ok()?, &fs::read(voice).ok()?).ok()) {
        Some(models) => Ok(models),
        None => {
            // Damaged, or of a kind that is read no more.
            for file in kept.iter().flat_map(|(speech, voice)| [speech, voice]) {
                let _ = fs::remove_file(file);
            }
            fetch(&dir, language)
        }
    };
    tell(&models.and_then(|models| listen(models, language)).map_or_else(News::Failed, News::Done));
    // After the words, so that they never wait for it.
    let age = |file: &Path| file.metadata().ok()?.modified().ok()?.elapsed().ok();
    if kept.is_some_and(|(speech, _)| age(&speech).is_some_and(|age| age > FRESH)) {
        let _ = fetch(&dir, language);
    }
}

/// The shell may be gone, or done with this dictation.
fn tell(news: &News) {
    let mut out = io::stdout().lock();
    let _ = serde_json::to_writer(&mut out, news).map_err(io::Error::from).and_then(|()| writeln!(out)).and_then(|()| out.flush());
}

/// A language without its variant: `zh` of `zh-Hans`.
fn plain(code: &str) -> &str {
    code.split(['-', '_']).next().unwrap_or(code)
}

/// Whether the model of that name, which lists its languages (`en-ru-uk.tzf`), is the one for `language`.
fn speaks(name: &str, language: &str) -> bool {
    let Some(codes) = name.strip_suffix(".tzf") else { return false };
    // Several know some English, and this one was made for it.
    if plain(language).eq_ignore_ascii_case("en") { codes == "en-ru-uk" } else { codes.split('-').any(|code| code.eq_ignore_ascii_case(plain(language))) }
}

/// A model kept here, as `NAME.VERSION`.
fn find(dir: &Path, wanted: impl Fn(&str) -> bool) -> Option<PathBuf> {
    fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.file_stem().and_then(|name| name.to_str()).is_some_and(&wanted))
}

fn load(speech: &[u8], voice: &[u8]) -> Result<Models, String> {
    let mut models = Models::load(Files { asr: speech, vad: voice }).map_err(|e| format!("This version of Speshell can't read the speech model: {e}."))?;
    models.set_threads(std::thread::available_parallelism().map_or(1, usize::from).min(4));
    Ok(models)
}

// ── The models ───────────────────────────────────────────────────────────────

/// A file as Hugging Face lists it.
#[derive(Deserialize)]
struct Listed {
    path: PathBuf,
    oid: String,
    size: u64,
}

/// Gets the latest models, and keeps them in place of the ones before if they work.
fn fetch(dir: &Path, language: &str) -> Result<Models, String> {
    let listed = download(&format!("{SOURCE}/api/models/{REPOSITORY}/tree/main/models"), |_| ())?;
    let listed: Vec<Listed> = serde_json::from_slice(&listed).map_err(|e| format!("Couldn't read the list of speech models: {e}"))?;
    let get = |wanted: &dyn Fn(&str) -> bool, progress: &dyn Fn(f32)| {
        let (file, name) = listed
            .iter()
            .filter_map(|file| Some((file, file.path.file_name()?.to_str()?.strip_suffix(".gz")?)))
            .find(|(_, name)| wanted(name))
            .ok_or_else(|| format!("TinyASR has no model for the dictationLanguage “{language}”."))?;
        let path = dir.join(format!("{name}.{}", file.oid));
        if let Ok(model) = fs::read(&path) {
            return Ok((path, model));
        }
        let packed = download(&format!("{SOURCE}/{REPOSITORY}/resolve/main/{}", file.path.display()), |bytes| progress(bytes as f32 / file.size as f32))?;
        let mut model = Vec::new();
        GzDecoder::new(&packed[..]).read_to_end(&mut model).map_err(|e| format!("The speech model arrived damaged: {e}"))?;
        Ok::<_, String>((path, model))
    };
    let voice = get(&|name| name == VOICE, &|_| ())?;
    let speech = get(&|name| speaks(name, language), &|part| tell(&News::Downloading(part)))?;
    let models = load(&speech.1, &voice.1)?;
    for (path, model) in [speech, voice] {
        // One that is still the latest is written again too, which makes it fresh.
        files::write_atomic(&path, model).map_err(|e| format!("Couldn't save the speech model: {e}"))?;
        for older in fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if older != path && older.file_stem() == path.file_stem() {
                let _ = fs::remove_file(older);
            }
        }
    }
    // The model before TinyASR, 670 MB of it.
    let _ = fs::remove_dir_all(paths::data_dir().join("parakeet"));
    Ok(models)
}

fn download(url: &str, progress: impl Fn(usize)) -> Result<Vec<u8>, String> {
    let failed = |e: &dyn std::fmt::Display| format!("Couldn't download the speech model: {e}");
    // Gives up on a connection that stalls, not on a slow one.
    let mut curl = Command::new("curl")
        .args(["-fsSL", "--connect-timeout", "10", "--speed-limit", "1", "--speed-time", "20", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| failed(&e))?;
    let (mut bytes, mut out) = (Vec::new(), curl.stdout.take().unwrap());
    while out.by_ref().take(256 * 1024).read_to_end(&mut bytes).map_err(|e| failed(&e))? > 0 {
        progress(bytes.len());
    }
    let end = curl.wait_with_output().map_err(|e| failed(&e))?;
    if end.status.success() { Ok(bytes) } else { Err(failed(&String::from_utf8_lossy(&end.stderr).trim())) }
}

// ── A dictation ──────────────────────────────────────────────────────────────

/// Gives the words as they are heard, until the sound ends.
fn listen(models: Models, language: &str) -> Result<String, String> {
    let codes = models.langs();
    let code = codes
        .iter()
        .find(|code| code.eq_ignore_ascii_case(language))
        .or_else(|| codes.iter().find(|code| plain(code).eq_ignore_ascii_case(plain(language))))
        .ok_or_else(|| format!("For dictationLanguage, this model has {}.", codes.join(", ")))?;
    let mut session = Session::new(&models, &[code], Default::default());
    tell(&News::Ready);
    let (mut settled, mut pending) = (String::new(), String::new());
    let (mut input, mut buffer, mut pcm) = (io::stdin().lock(), [0; 32_000], Vec::new());
    loop {
        let n = input.read(&mut buffer).map_err(|e| format!("Couldn't hear the microphone: {e}"))?;
        pcm.extend_from_slice(&buffer[..n]);
        let (samples, half) = pcm.as_chunks::<2>();
        let sound: Vec<f32> = samples.iter().map(|&s| f32::from(i16::from_le_bytes(s)) / 32768.0).collect();
        pcm = half.to_vec();
        let mut changed = false;
        for event in if n == 0 { session.finish() } else { session.push(&sound) } {
            match event {
                Event::Commit(words) => {
                    write_out(&mut settled, &words);
                    pending.clear();
                }
                Event::Partial { open, tail } => {
                    pending.clear();
                    write_out(&mut pending, &open);
                    write_out(&mut pending, &tail);
                }
                _ => continue,
            }
            changed = true;
        }
        if n == 0 {
            // What it ends a sentence cut short with, which nobody said.
            return Ok((settled + &pending).trim().trim_end_matches("...").into());
        }
        if changed {
            tell(&News::Words { settled: settled.trim().into(), pending: pending.trim().into() });
        }
    }
}

fn write_out(text: &mut String, words: &[Word]) {
    for word in words {
        if !word.join {
            text.push(' ');
        }
        // A control character would be a keystroke in the focused window.
        text.extend(word.text.chars().filter(|c| !c.is_control()));
    }
}
