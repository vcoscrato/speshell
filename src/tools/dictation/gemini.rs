//! Live transcription by Gemini. The microphone streams over a WebSocket while Gemini sends back
//! what it hears as it is spoken, and the cleaned-up text at each pause. Smart mode also takes
//! spoken edits ("make that a list"), so each final text replaces the last.

use std::time::{Duration, Instant};

use async_tungstenite::{WebSocketStream, tungstenite::Message};
use data_encoding::BASE64;
use futures_lite::{StreamExt, future};
use serde_json::{Value, json};

use super::{Phase, finish_with_text, joined, stop, with};
use crate::core::{self, Task};

const HOST: &str = "generativelanguage.googleapis.com";
const PATH: &str = "/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
const MODEL: &str = "models/gemini-transcribe-live-1";
const CHUNK: Duration = Duration::from_millis(100);
/// How long the last words may take to arrive once the recording ends.
const LAST_WORDS: Duration = Duration::from_secs(3);

type Socket = WebSocketStream<async_native_tls::TlsStream<async_net::TcpStream>>;

/// What one message from Gemini says.
#[derive(Default)]
struct Heard {
    /// The words of the current utterance so far.
    draft: Option<String>,
    /// The whole text, cleaned up and edited, after a pause.
    text: Option<String>,
    turn_done: bool,
    /// Gemini heard speech start (true) or stop (false).
    speaking: Option<bool>,
    /// Gemini will end the session soon.
    going_away: bool,
}

async fn open(key: &str, vocabulary: &str) -> Result<Socket, String> {
    let unreachable = |e: &dyn std::fmt::Display| format!("Couldn't reach Gemini: {e}");
    let tcp = async_net::TcpStream::connect((HOST, 443)).await.map_err(|e| unreachable(&e))?;
    let tls = async_native_tls::connect(HOST, tcp).await.map_err(|e| unreachable(&e))?;
    let (mut socket, _) = async_tungstenite::client_async(format!("wss://{HOST}{PATH}?key={key}"), tls).await.map_err(|e| unreachable(&e))?;
    let mut transcription = json!({ "mode": "SMART" });
    let words: Vec<&str> = vocabulary.split(',').map(str::trim).filter(|w| !w.is_empty()).take(1000).collect();
    if !words.is_empty() {
        transcription["customVocabulary"] = json!(words);
    }
    let setup = json!({ "setup": {
        "model": MODEL,
        "generationConfig": { "responseModalities": ["TEXT"] },
        "inputAudioTranscription": transcription,
    }});
    socket.send(Message::text(setup.to_string())).await.map_err(|e| unreachable(&e))?;
    while receive(&mut socket).await?.get("setupComplete").is_none() {}
    Ok(socket)
}

async fn receive(socket: &mut Socket) -> Result<Value, String> {
    loop {
        let bytes = match socket.next().await {
            Some(Ok(Message::Text(text))) => text.as_bytes().to_vec(),
            Some(Ok(Message::Binary(bytes))) => bytes.to_vec(),
            Some(Ok(Message::Close(Some(frame)))) if !frame.reason.is_empty() => return Err(format!("Gemini: {}", frame.reason)),
            Some(Ok(Message::Close(_))) | None => return Err("Gemini closed the connection.".into()),
            Some(Ok(_)) => continue,
            Some(Err(e)) => return Err(format!("Lost the connection to Gemini: {e}")),
        };
        return serde_json::from_slice(&bytes).map_err(|e| format!("Gemini sent something unexpected: {e}"));
    }
}

fn heard(message: &Value) -> Heard {
    let content = &message["serverContent"];
    let text_of = |v: &Value| v["text"].as_str().unwrap_or_default().trim().to_owned();
    Heard {
        draft: content.get("interimInputTranscription").map(text_of),
        text: content.get("inputTranscription").map(text_of),
        turn_done: content["turnComplete"].as_bool() == Some(true) || content["generationComplete"].as_bool() == Some(true),
        speaking: match message["voiceActivity"]["type"].as_str() {
            Some("ACTIVITY_START") => Some(true),
            Some("ACTIVITY_END") => Some(false),
            _ => None,
        },
        going_away: message.get("goAway").is_some(),
    }
}

async fn send_audio(socket: &mut Socket, pcm: &[u8]) -> Result<(), String> {
    let message = json!({ "realtimeInput": { "audio": { "data": BASE64.encode(pcm), "mimeType": "audio/pcm;rate=16000" } } });
    socket.send(Message::text(message.to_string())).await.map_err(|e| format!("Lost the connection to Gemini: {e}"))
}

async fn end_audio(socket: &mut Socket) -> Result<(), String> {
    let message = json!({ "realtimeInput": { "audioStreamEnd": true } });
    socket.send(Message::text(message.to_string())).await.map_err(|e| format!("Lost the connection to Gemini: {e}"))
}

/// Streams dictation `generation` to Gemini until its text is final.
pub(super) fn run(generation: u64, key: String, vocabulary: String) -> Task {
    core::spawn(async move {
        let current = move || with(|s| s.generation == generation && matches!(s.phase, Phase::Listening | Phase::Finishing));
        let mut socket = match open(&key, &vocabulary).await {
            Ok(socket) => socket,
            Err(err) => {
                if current() {
                    super::fail(err);
                }
                return;
            }
        };
        let (mut sent, mut text, mut draft, mut speaking) = (0, String::new(), String::new(), false);
        let mut ended: Option<Instant> = None;
        let outcome = loop {
            // Audio recorded since the last chunk, and whether the recording is over.
            let Some((pcm, over)) = with(|s| {
                let ses = s.session.as_ref().filter(|ses| ses.generation == generation)?;
                let end = ses.recording.pcm.len() & !1;
                let pcm = ses.recording.pcm[sent.min(end)..end].to_vec();
                Some((pcm, s.phase == Phase::Finishing && ses.recording.eof))
            }) else {
                return;
            };
            if !pcm.is_empty() {
                if let Err(err) = send_audio(&mut socket, &pcm).await {
                    break Err(err);
                }
                sent += pcm.len();
            }
            if over && ended.is_none() {
                if let Err(err) = end_audio(&mut socket).await {
                    break Err(err);
                }
                ended = Some(Instant::now());
                // A pause already brought the final text, and nothing more will come.
                if !speaking && draft.is_empty() {
                    break Ok(());
                }
            }
            if ended.is_some_and(|at| at.elapsed() >= LAST_WORDS) {
                break Ok(());
            }
            let message = future::or(async { Some(receive(&mut socket).await) }, async {
                async_io::Timer::after(CHUNK).await;
                None
            })
            .await;
            let Some(message) = message else { continue };
            let news = match message {
                Ok(message) => heard(&message),
                Err(err) => break Err(err),
            };
            if let Some(words) = news.draft {
                draft = words;
            }
            let finals = news.text.is_some();
            speaking = news.speaking.unwrap_or(speaking);
            if let Some(words) = news.text {
                (text, draft) = (words, String::new());
            }
            if !current() {
                return;
            }
            with(|s| (s.settled, s.pending) = (text.clone(), draft.clone()));
            super::publish();
            if news.going_away && with(|s| s.phase == Phase::Listening) {
                stop();
            }
            if ended.is_some() && (news.turn_done || (finals && draft.is_empty())) {
                break Ok(());
            }
        };
        let _ = socket.close(None).await;
        let words = joined(&text, &draft);
        match outcome {
            Ok(()) => finish_with_text(generation, words),
            Err(err) if !current() => drop(err),
            Err(err) if words.is_empty() => super::fail(err),
            Err(err) => {
                crate::notifications::notice("dictation", "Dictation stopped early", &err, false, false);
                stop();
                finish_with_text(generation, words);
            }
        }
    })
}
