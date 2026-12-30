//! Live transcription by Gemini. The microphone streams over a WebSocket while Gemini sends back
//! what it hears as it is spoken, and the cleaned-up text at each pause. Smart mode also takes
//! spoken edits ("make that a list"), so each final text replaces the last.

use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

use async_channel::Receiver;
use async_tungstenite::{WebSocketStream, tungstenite::Message};
use data_encoding::BASE64;
use futures_lite::{StreamExt, future};
use serde_json::{Value, json};

use super::audio::Audio;
use crate::core::within;

const HOST: &str = "generativelanguage.googleapis.com";
const PATH: &str = "/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
const MODEL: &str = "models/gemini-transcribe-live-1";
const CHUNK: Duration = Duration::from_millis(100);
/// How long Gemini may take to be ready, or to take what is sent.
const CONNECT: Duration = Duration::from_secs(10);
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

async fn send(socket: &mut Socket, input: Value) -> Result<(), String> {
    let message = json!({ "realtimeInput": input });
    let sent = within(CONNECT, socket.send(Message::text(message.to_string()))).await.ok_or("Gemini stopped answering.")?;
    sent.map_err(|e| format!("Lost the connection to Gemini: {e}"))
}

/// Streams `audio` to Gemini until the recording is `over` and its last words have come.
pub(super) async fn transcribe(audio: &RefCell<Audio>, over: &Receiver<()>, key: &str, vocabulary: &str) -> Result<String, String> {
    let mut socket = within(CONNECT, open(key, vocabulary)).await.ok_or("Couldn't reach Gemini: it didn't answer in time.")??;
    let (mut text, mut draft) = (String::new(), String::new());
    let outcome = converse(&mut socket, audio, over, &mut text, &mut draft).await;
    let _ = within(LAST_WORDS, socket.close(None)).await;
    let words = [text, draft].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    if let Err(error) = outcome {
        if words.is_empty() {
            return Err(error);
        }
        crate::notifications::notice("dictation", "Dictation stopped early", &error, false, false);
        super::stop();
    }
    Ok(words)
}

async fn converse(socket: &mut Socket, audio: &RefCell<Audio>, over: &Receiver<()>, text: &mut String, draft: &mut String) -> Result<(), String> {
    let (mut speaking, mut ended) = (false, None::<Instant>);
    loop {
        let over = over.is_closed();
        let pcm = audio.borrow_mut().take_new(over);
        if !pcm.is_empty() {
            send(socket, json!({ "audio": { "data": BASE64.encode(&pcm), "mimeType": "audio/pcm;rate=16000" } })).await?;
        }
        if over && ended.is_none() {
            send(socket, json!({ "audioStreamEnd": true })).await?;
            ended = Some(Instant::now());
            // A pause already brought the final text, and nothing more will come.
            if !speaking && draft.is_empty() {
                return Ok(());
            }
        }
        if ended.is_some_and(|at| at.elapsed() >= LAST_WORDS) {
            return Ok(());
        }
        let message = future::or(async { Some(receive(socket).await) }, async {
            async_io::Timer::after(CHUNK).await;
            None
        })
        .await;
        let Some(message) = message else { continue };
        let news = heard(&message?);
        speaking = news.speaking.unwrap_or(speaking);
        let finals = news.text.is_some();
        if let Some(words) = news.draft {
            *draft = words;
        }
        if let Some(words) = news.text {
            (*text, *draft) = (words, String::new());
        }
        super::show_words(text, draft);
        if news.going_away {
            super::stop();
        }
        if ended.is_some() && (news.turn_done || (finals && draft.is_empty())) {
            return Ok(());
        }
    }
}
