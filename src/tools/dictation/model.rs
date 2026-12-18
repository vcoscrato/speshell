//! Choose the speech engine and stage verified model downloads atomically.

use crate::core::{self, files, launch, paths, settings};
use futures_lite::AsyncReadExt;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const MODEL_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/";

fn valid_model_filename(name: &str) -> bool {
    name.strip_prefix("ggml-")
        .and_then(|s| s.strip_suffix(".bin"))
        .is_some_and(|m| !m.is_empty() && m.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')))
}

const WHISPER: &str = "ggml-large-v3-turbo-q5_0.bin";
const PARAKEET_URL: &str = "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/36f28a2de19134f6ff12d6fe9da639041b92ae7f/";
const PARAKEET: &[(&str, u64, &str)] = &[
    ("encoder-model.int8.onnx", 652183999, "6139d2fa7e1b086097b277c7149725edbab89cc7c7ae64b23c741be4055aff09"),
    ("decoder_joint-model.int8.onnx", 18202004, "eea7483ee3d1a30375daedc8ed83e3960c91b098812127a0d99d1c8977667a70"),
    ("vocab.txt", 93939, "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d"),
];

#[derive(Clone, PartialEq)]
pub(super) enum Model {
    Whisper(PathBuf),
    Parakeet { dir: PathBuf, vocabulary: String },
    Gemini { key: String, vocabulary: String },
}

fn model_name<'a>(configured: &'a str, has_key: bool, languages: &str, whisper_only: bool) -> &'a str {
    match configured.trim() {
        "" if has_key => "gemini",
        "" if whisper_only || !languages.is_empty() => "whisper",
        "" => "parakeet",
        name => name,
    }
}

fn resolve_whisper_path(name: &str, data_dir: &Path, home: &Path) -> PathBuf {
    if name == "~" {
        home.to_path_buf()
    } else if let Some(rest) = name.strip_prefix("~/") {
        home.join(rest)
    } else if !name.contains('/') {
        data_dir.join("whisper").join(name)
    } else {
        PathBuf::from(name)
    }
}

impl Model {
    pub(super) fn selected() -> Self {
        let cfg = &settings::get().tools;
        let whisper_only = !Path::new(super::parakeet::RUNTIME).is_file() && launch::has_command("whisper-server");
        match model_name(&cfg.dictation_model, !cfg.dictation_api_key.trim().is_empty(), &cfg.dictation_languages, whisper_only) {
            "gemini" => Self::Gemini { key: cfg.dictation_api_key.trim().into(), vocabulary: cfg.dictation_vocabulary.clone() },
            "parakeet" => Self::Parakeet { dir: paths::data_dir().join("parakeet/tdt-v3-int8"), vocabulary: cfg.dictation_vocabulary.clone() },
            "whisper" => Self::Whisper(paths::data_dir().join("whisper").join(WHISPER)),
            name => Self::Whisper(resolve_whisper_path(name, &paths::data_dir(), &paths::home())),
        }
    }

    pub(super) fn missing_dependency(&self) -> Option<&'static str> {
        match self {
            Self::Parakeet { .. } if !Path::new(super::parakeet::RUNTIME).is_file() => Some("onnxruntime-cpu"),
            Self::Whisper(_) if !launch::has_command("whisper-server") => Some("whisper-cpp"),
            _ => None,
        }
    }

    pub(super) async fn ensure(&self, progress: impl Fn(f32)) -> Result<(), String> {
        match self {
            Self::Whisper(path) => {
                if !path.is_file() {
                    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
                    if !valid_model_filename(name) {
                        return Err(format!("The speech model {} doesn't exist.", path.display()));
                    }
                    let hash = (name == WHISPER).then_some("394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2");
                    download(path, MODEL_URL, hash, progress).await?;
                }
            }
            Self::Parakeet { dir, .. } => {
                let total = PARAKEET.iter().map(|(_, size, _)| size).sum::<u64>() as f32;
                let mut done = 0;
                for &(name, size, hash) in PARAKEET {
                    let path = dir.join(name);
                    if !path.is_file() {
                        download(&path, PARAKEET_URL, Some(hash), |p| progress((done as f32 + size as f32 * p) / total)).await?;
                    }
                    done += size;
                }
            }
            Self::Gemini { .. } => {}
        }
        Ok(())
    }
}

fn parse_curl_percent(buf: &str) -> Option<f32> {
    buf.rsplit('%').skip(1).find_map(|before| {
        let token = before.split(|c: char| !(c.is_ascii_digit() || c == '.')).next_back()?;
        let pct: f32 = token.parse().ok()?;
        pct.is_finite().then_some((pct / 100.0).clamp(0.0, 1.0))
    })
}

async fn download(model: &Path, base: &str, hash: Option<&str>, on_progress: impl Fn(f32)) -> Result<(), String> {
    let name = model.file_name().unwrap().to_string_lossy();
    on_progress(0.0);
    let fail_dl = || format!("Couldn't download the speech model {name}.");
    let part = files::stage(model, []).map_err(|_| fail_dl())?;
    let mut cmd = Command::new("curl");
    cmd.args(["-L", "-f", "--connect-timeout", "30", "-#", "-o"]).arg(part.path()).arg(format!("{base}{name}"));
    let mut child =
        crate::core::with_pdeathsig(cmd).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true).spawn().map_err(|_| fail_dl())?;
    let mut stderr = child.stderr.take().ok_or_else(fail_dl)?;
    let (mut chunk, mut tail, mut last_report) = ([0u8; 512], String::new(), Instant::now() - Duration::from_secs(1));
    while let Ok(n) = stderr.read(&mut chunk).await {
        if n == 0 {
            break;
        }
        tail.push_str(&String::from_utf8_lossy(&chunk[..n]));
        if tail.len() > 256 {
            let idx = tail.ceil_char_boundary(tail.len() - 128);
            tail.drain(..idx);
        }
        if last_report.elapsed() >= Duration::from_millis(250)
            && let Some(p) = parse_curl_percent(&tail)
        {
            last_report = Instant::now();
            on_progress(p);
        }
    }
    if !child.status().await.is_ok_and(|s| s.success()) || part.as_file().metadata().map_err(|_| fail_dl())?.len() == 0 {
        return Err(fail_dl());
    }
    if let Some(hash) = hash {
        let sum = core::command("sha256sum").arg(part.path()).output().await.map_err(|_| fail_dl())?;
        if !sum.status.success() || !sum.stdout.starts_with(hash.as_bytes()) {
            return Err(format!("The download of {name} failed verification. Try again."));
        }
    }
    if let Err(e) = part.persist_noclobber(model)
        && !model.is_file()
    {
        return Err(format!("Couldn't save {name}: {}", e.error));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_prefers_parakeet_unless_whisper_is_required() {
        assert_eq!(model_name("", false, "", false), "parakeet");
        assert_eq!(model_name("", false, "", true), "whisper");
        assert_eq!(model_name("", false, "en,pt", false), "whisper");
        assert_eq!(model_name("", true, "en,pt", true), "gemini");
    }

    #[test]
    fn explicit_models_override_automatic_selection() {
        assert_eq!(model_name("whisper", true, "", false), "whisper");
        assert_eq!(model_name("~/custom.bin", false, "", false), "~/custom.bin");
        assert_eq!(model_name("parakeet", true, "", true), "parakeet");
        let (data, home) = (Path::new("/data"), Path::new("/home/u"));
        assert_eq!(resolve_whisper_path("ggml-small.bin", data, home), PathBuf::from("/data/whisper/ggml-small.bin"));
        assert_eq!(resolve_whisper_path("~/custom.bin", data, home), PathBuf::from("/home/u/custom.bin"));
        assert_eq!(resolve_whisper_path("/opt/m.bin", data, home), PathBuf::from("/opt/m.bin"));
    }

    #[test]
    fn parses_curl_progress_and_validates_models() {
        assert_eq!(parse_curl_percent("\r### 42.5%"), Some(0.425));
        assert_eq!(parse_curl_percent("\r### 10.0%\r##### 73.2%"), Some(0.732));
        assert_eq!(parse_curl_percent("no percent here"), None);
        assert!(valid_model_filename("ggml-large-v3-turbo-q5_0.bin"));
        assert!(!valid_model_filename("../ggml-evil.bin") && !valid_model_filename("custom.bin"));
    }
}
