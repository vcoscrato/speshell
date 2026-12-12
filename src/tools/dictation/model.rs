//! Locate the configured Whisper model and download missing built-in models.

use crate::core::{files, paths};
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

pub(super) fn resolve(configured: &str) -> PathBuf {
    let t = configured.trim();
    if t.is_empty() {
        return paths::data_dir().join("whisper").join("ggml-large-v3-turbo-q5_0.bin");
    }
    if let Some(rest) = t.strip_prefix("~/") {
        return paths::home().join(rest);
    }
    if t == "~" { paths::home() } else { PathBuf::from(t) }
}

fn parse_curl_percent(buf: &str) -> Option<f32> {
    buf.rsplit('%').skip(1).find_map(|before| {
        let token = before.split(|c: char| !(c.is_ascii_digit() || c == '.')).next_back()?;
        let pct: f32 = token.parse().ok()?;
        pct.is_finite().then_some((pct / 100.0).clamp(0.0, 1.0))
    })
}

pub(super) async fn download(model: &Path, on_progress: impl Fn(f32)) -> Result<(), String> {
    let name = model.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if !valid_model_filename(name) {
        return Err(format!("The speech model {} doesn't exist.", model.display()));
    }
    let fail_dl = || format!("Couldn't download the speech model {name}.");
    let part = files::stage(model, []).map_err(|_| fail_dl())?;
    let mut cmd = Command::new("curl");
    cmd.args(["-L", "-f", "--connect-timeout", "30", "-#", "-o"]).arg(part.path()).arg(format!("{MODEL_URL}{name}"));
    let mut child =
        super::with_pdeathsig(cmd).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true).spawn().map_err(|_| fail_dl())?;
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
    part.persist_noclobber(model).map_err(|_| fail_dl())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_curl_progress_and_validates_models() {
        assert_eq!(parse_curl_percent("\r### 42.5%"), Some(0.425));
        assert_eq!(parse_curl_percent("\r### 10.0%\r##### 73.2%"), Some(0.732));
        assert_eq!(parse_curl_percent("no percent here"), None);
        assert!(valid_model_filename("ggml-large-v3-turbo-q5_0.bin"));
        assert!(!valid_model_filename("../ggml-evil.bin") && !valid_model_filename("custom.bin"));
    }
}
