//! greetd's IPC (greetd-ipc(7)) over `$GREETD_SOCK`: JSON messages, each after its length as
//! a native-endian u32, one answer to each request, read and written on the shell's loop.

use std::os::unix::net::UnixStream;

use async_io::Async;
use futures_lite::{AsyncReadExt, AsyncWriteExt};
use serde_json::{Value, json};

use crate::gate::Secret;

/// The longest message taken from greetd.
const MAX: usize = 1 << 20;

pub enum Request {
    CreateSession {
        username: String,
    },
    /// The answer to what PAM asked, or None to go on after something it said.
    Answer(Option<Secret>),
    StartSession {
        cmd: Vec<String>,
        env: Vec<String>,
    },
    CancelSession,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Response {
    Success,
    /// PAM asks something (`visible` for an answer shown as typed, as a one-time code) when
    /// `question`, else says something (`error` for a failure or a lockout).
    Auth {
        question: bool,
        visible: bool,
        error: bool,
        message: String,
    },
    /// `auth` for a refused login, else greetd's own trouble.
    Error {
        auth: bool,
        description: String,
    },
}

/// `payload` after its length, as greetd frames a message.
fn frame(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&(payload.len() as u32).to_ne_bytes());
    out.extend_from_slice(payload);
    out
}

/// A request as greetd reads it; an answer's bytes are zeroed when the frame goes.
pub fn encode(request: &Request) -> Secret {
    let payload = match request {
        Request::CreateSession { username } => json!({ "type": "create_session", "username": username }),
        Request::Answer(None) => json!({ "type": "post_auth_message_response", "response": null }),
        Request::Answer(Some(answer)) => {
            // Built by hand in the frame itself, so the answer is never in a String or a second
            // buffer the shell can't zero. Room for every byte escaped, so the buffer never moves
            // and leaves a copy behind.
            let mut framed = Vec::with_capacity(4 + 64 + answer.bytes().len() * 6);
            framed.extend_from_slice(&[0; 4]);
            framed.extend_from_slice(br#"{"type":"post_auth_message_response","response":"#);
            let _ = serde_json::to_writer(&mut framed, String::from_utf8_lossy(answer.bytes()).as_ref());
            framed.push(b'}');
            let len = (framed.len() - 4) as u32;
            framed[..4].copy_from_slice(&len.to_ne_bytes());
            return Secret::from_bytes(framed);
        }
        Request::StartSession { cmd, env } => json!({ "type": "start_session", "cmd": cmd, "env": env }),
        Request::CancelSession => json!({ "type": "cancel_session" }),
    };
    Secret::from_bytes(frame(payload.to_string().as_bytes()))
}

pub fn decode(payload: &[u8]) -> Result<Response, String> {
    let v: Value = serde_json::from_slice(payload).map_err(|e| format!("greetd said something unreadable: {e}"))?;
    let text = |key: &str| v[key].as_str().unwrap_or_default().to_string();
    match v["type"].as_str() {
        Some("success") => Ok(Response::Success),
        Some("auth_message") => {
            let kind = v["auth_message_type"].as_str().unwrap_or_default();
            Ok(Response::Auth {
                question: matches!(kind, "visible" | "secret"),
                visible: kind == "visible",
                error: kind == "error",
                message: text("auth_message"),
            })
        }
        Some("error") => Ok(Response::Error { auth: v["error_type"] == "auth_error", description: text("description") }),
        _ => Err(format!("greetd said something unknown: {v}")),
    }
}

/// The connection to greetd, made when first needed.
#[derive(Default)]
pub struct Client {
    stream: Option<Async<UnixStream>>,
}

impl Client {
    /// Sends a request and reads greetd's answer. A failed exchange drops the connection, so
    /// the next request makes a new one.
    pub async fn send(&mut self, request: Request) -> Result<Response, String> {
        let message = encode(&request);
        let answer = self.exchange(message.bytes()).await;
        if answer.is_err() {
            self.stream = None;
        }
        answer
    }

    async fn exchange(&mut self, message: &[u8]) -> Result<Response, String> {
        if self.stream.is_none() {
            let path = std::env::var_os("GREETD_SOCK").filter(|p| !p.is_empty()).ok_or("GREETD_SOCK is not set")?;
            self.stream = Some(Async::<UnixStream>::connect(path).await.map_err(|e| format!("could not reach greetd: {e}"))?);
        }
        let stream = self.stream.as_mut().expect("connected");
        stream.write_all(message).await.map_err(|e| format!("greetd went away: {e}"))?;
        let mut len = [0u8; 4];
        stream.read_exact(&mut len).await.map_err(|e| format!("greetd went away: {e}"))?;
        let len = u32::from_ne_bytes(len) as usize;
        if len > MAX {
            return Err(format!("greetd sent {len} bytes"));
        }
        let mut payload = vec![0u8; len];
        stream.read_exact(&mut payload).await.map_err(|e| format!("greetd went away: {e}"))?;
        decode(&payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// A request read back as greetd reads it, an answer written as greetd writes it.
    #[test]
    fn talks_greetds_framing() {
        let (mut greetd, shell) = UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for reply in [
                r#"{"type":"auth_message","auth_message_type":"secret","auth_message":"Password: "}"#,
                r#"{"type":"error","error_type":"auth_error","description":"nope"}"#,
            ] {
                let mut len = [0u8; 4];
                greetd.read_exact(&mut len).unwrap();
                let mut body = vec![0u8; u32::from_ne_bytes(len) as usize];
                greetd.read_exact(&mut body).unwrap();
                seen.push(serde_json::from_slice::<Value>(&body).unwrap());
                greetd.write_all(&frame(reply.as_bytes())).unwrap();
            }
            seen
        });
        let mut client = Client { stream: Some(Async::new(shell).unwrap()) };
        let (asked, refused) = futures_lite::future::block_on(async {
            (client.send(Request::CreateSession { username: "tester".into() }).await, client.send(Request::Answer(Some(Secret::new("pa\"ss\\word")))).await)
        });
        assert_eq!(asked.unwrap(), Response::Auth { question: true, visible: false, error: false, message: "Password: ".into() });
        assert_eq!(refused.unwrap(), Response::Error { auth: true, description: "nope".into() });
        let seen = server.join().unwrap();
        assert_eq!(seen[0], json!({ "type": "create_session", "username": "tester" }));
        assert_eq!(seen[1], json!({ "type": "post_auth_message_response", "response": "pa\"ss\\word" }));
    }
}
