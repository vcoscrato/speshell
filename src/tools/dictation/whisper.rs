//! Whisper's local HTTP API and its audio format.

use super::transcript::Pass;
use async_io::Async;
use futures_lite::{AsyncWriteExt, io::BufReader};
use std::{
    fs, io,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use super::{RATE, SECOND};
use crate::core::{self, http::Response};

pub(super) fn encode_wav(pcm: &[u8]) -> Vec<u8> {
    let data_len = pcm.len() as u32;
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&data_len.saturating_add(36).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(RATE as u32).to_le_bytes());
    out.extend_from_slice(&(SECOND as u32).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

fn build_multipart(wav: &[u8], language: &str, prompt: &str) -> (Vec<u8>, String) {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let boundary = format!("speshell{:x}{:x}", std::process::id(), nanos);
    let mut body = Vec::with_capacity(wav.len() + 512);
    body.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes(),
    );
    body.extend_from_slice(wav);
    body.extend_from_slice(b"\r\n");
    for (name, value) in [("response_format", "verbose_json"), ("language", language), ("prompt", prompt), ("temperature", "0")] {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (body, format!("multipart/form-data; boundary={boundary}"))
}

async fn http_request(port: u16, method: &str, path: &str, content_type: Option<&str>, body: &[u8]) -> io::Result<(u16, Vec<u8>)> {
    let mut stream = Async::<std::net::TcpStream>::connect(std::net::SocketAddr::from(([127, 0, 0, 1], port))).await?;
    if !answered_by_user(stream.get_ref()).await {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "another user's program holds whisper-server's port"));
    }
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    if let Some(ct) = content_type {
        head.push_str(&format!("Content-Type: {ct}\r\nContent-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    if !body.is_empty() {
        stream.write_all(body).await?;
    }
    let response = Response::read(BufReader::new(stream)).await?;
    Ok((response.status, response.body().await?))
}

/// Whether the far end of `stream` belongs to this user. whisper-server loads its model
/// before it listens, its port is in its command line, and any user can listen on a free
/// port: another user's program could take it, hear the microphone and have its own text
/// typed. The kernel lists the far end's socket, with its owner, once the handshake is done.
async fn answered_by_user(stream: &std::net::TcpStream) -> bool {
    let (Ok(std::net::SocketAddr::V4(near)), Ok(std::net::SocketAddr::V4(far))) = (stream.local_addr(), stream.peer_addr()) else { return false };
    let hex = |a: std::net::SocketAddrV4| format!("{:08X}:{:04X}", u32::from_ne_bytes(a.ip().octets()), a.port());
    let (near, far) = (hex(near), hex(far));
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() }.to_string();
    for _ in 0..20 {
        let table = fs::read_to_string("/proc/net/tcp").unwrap_or_default();
        let owner = table.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).find(|f| f.len() > 7 && f[1] == far && f[2] == near).map(|f| f[7] == uid);
        if let Some(mine) = owner {
            return mine;
        }
        async_io::Timer::after(Duration::from_millis(5)).await;
    }
    false
}

pub(super) async fn start(model: &std::path::Path) -> Result<(async_process::Child, u16), String> {
    let probe = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| format!("Couldn't pick a port for whisper-server: {e}"))?;
    let port = probe.local_addr().map_err(|e| e.to_string())?.port();
    drop(probe);
    let mut cmd = std::process::Command::new("whisper-server");
    cmd.arg("-m").arg(model).args(["--host", "127.0.0.1", "--port", &port.to_string(), "-sns"]);
    let mut child = crate::core::with_pdeathsig(cmd)
        .kill_on_drop(true)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("Couldn't start whisper-server: {e}"))?;
    loop {
        if child.try_status().map_err(|e| e.to_string())?.is_some() {
            return Err("Couldn't load the Whisper model. Check dictationModel and whisper-cpp.".into());
        }
        if ready(port).await {
            return Ok((child, port));
        }
        async_io::Timer::after(Duration::from_millis(100)).await;
    }
}

async fn ready(port: u16) -> bool {
    matches!(core::within(Duration::from_secs(1), http_request(port, "GET", "/", None, &[])).await, Some(Ok(_)))
}

pub(super) async fn transcribe(port: u16, pcm: &[u8], language: &str, prompt: &str) -> Result<Pass, String> {
    let (body, ct) = build_multipart(&encode_wav(pcm), language, prompt);
    let (status, reply) = core::within(Duration::from_secs(120), http_request(port, "POST", "/inference", Some(&ct), &body))
        .await
        .ok_or_else(|| "Transcription timed out.".to_string())?
        .map_err(|e| format!("Transcription failed: {e}"))?;
    if !(200..300).contains(&status) {
        return Err(format!("Transcription failed (HTTP {}): {}", status, String::from_utf8_lossy(&reply).trim()));
    }
    serde_json::from_slice(&reply).map(|v| Pass::whisper(&v)).map_err(|e| format!("Transcription failed: {e}"))
}
