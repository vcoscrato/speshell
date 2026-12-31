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

use crate::core::{settings::Tools, within};
use crate::notifications::{self, Weight};

const HOST: &str = "generativelanguage.googleapis.com";
const PATH: &str = "/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
const MODEL: &str = "models/gemini-transcribe-live-1";
const CHUNK: Duration = Duration::from_millis(100);
/// How long Gemini may take to be ready, or to take what is sent.
const CONNECT: Duration = Duration::from_secs(10);
/// How long Gemini may stay quiet once the recording ends: with words on their way, and with
/// none, when it says nothing at all.
const LAST_WORDS: Duration = Duration::from_secs(3);
const LAST_SOUND: Duration = Duration::from_secs(1);
/// How often in a row to connect again, and how long to wait before each.
const TRIES: u32 = 10;
const PAUSE: Duration = Duration::from_secs(1);
/// 16-bit mono at 16 kHz.
const BYTES_PER_SECOND: usize = 32_000;

type Socket = WebSocketStream<async_native_tls::TlsStream<async_net::TcpStream>>;

/// What one message from Gemini says.
#[derive(Default)]
struct Heard {
    /// The words of the current utterance so far.
    draft: Option<String>,
    /// The whole text, cleaned up and edited, after a pause.
    text: Option<String>,
    /// Gemini heard speech start (true) or stop (false).
    speaking: Option<bool>,
    /// Where in the sound that was, in seconds.
    at: Option<f32>,
    /// Gemini will end the session soon.
    going_away: bool,
}

/// A dictation so far. It outlives a connection, as Gemini drops some when it is busy.
#[derive(Default)]
struct Dictation {
    /// The text from the connections before.
    before: String,
    /// The final text from this one, and the words after it.
    text: String,
    draft: String,
    speaking: bool,
    /// The sound for this connection, how much of it was sent, and how much of it the final text covers.
    sound: Vec<u8>,
    sent: usize,
    settled: usize,
}

impl Dictation {
    fn settled_text(&self) -> String {
        [&*self.before, &*self.text].join(" ").trim().into()
    }

    /// Gets ready for another connection, which hears again what has no final text yet. Tells
    /// whether the last one brought any.
    fn resume(&mut self) -> bool {
        self.before = self.settled_text();
        self.sound.drain(..self.settled);
        (self.sent, self.settled) = (0, 0);
        !std::mem::take(&mut self.text).is_empty()
    }
}

async fn connect(key: &str, vocabulary: &str) -> Result<Socket, String> {
    within(CONNECT, open(key, vocabulary)).await.ok_or("Couldn't reach Gemini: it didn't answer in time.")?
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
        speaking: match message["voiceActivity"]["type"].as_str() {
            Some("ACTIVITY_START") => Some(true),
            Some("ACTIVITY_END") => Some(false),
            _ => None,
        },
        at: message["voiceActivity"]["audioOffset"].as_str().and_then(|at| at.strip_suffix('s')?.parse().ok()),
        going_away: message.get("goAway").is_some(),
    }
}

async fn send(socket: &mut Socket, input: Value) -> Result<(), String> {
    let message = json!({ "realtimeInput": input });
    let sent = within(CONNECT, socket.send(Message::text(message.to_string()))).await.ok_or("Gemini stopped answering.")?;
    sent.map_err(|e| format!("Lost the connection to Gemini: {e}"))
}

/// Streams `audio` to Gemini until the recording is `over` and its last words have come.
pub(super) async fn transcribe(audio: &RefCell<Vec<u8>>, over: &Receiver<()>, tools: &Tools) -> Result<String, String> {
    let (key, vocabulary) = (tools.dictation_api_key.trim(), &*tools.dictation_vocabulary);
    if key.is_empty() {
        return Err("Add a Gemini API key as dictationApiKey in config.ini.".into());
    }
    let mut dictation = Dictation::default();
    let mut socket = connect(key, vocabulary).await?;
    let mut tries = 0;
    let outcome = 'dictation: loop {
        let Err(mut error) = converse(&mut socket, audio, over, &mut dictation).await else { break Ok(()) };
        eprintln!("speshell: dictation: {error}");
        if dictation.resume() {
            tries = 0;
        }
        socket = loop {
            tries += 1;
            if tries > TRIES {
                break 'dictation Err(error);
            }
            async_io::Timer::after(PAUSE).await;
            match connect(key, vocabulary).await {
                Ok(socket) => break socket,
                Err(e) => error = e,
            }
        };
    };
    let _ = within(LAST_WORDS, socket.close(None)).await;
    let words = [dictation.settled_text(), dictation.draft].join(" ").trim().to_owned();
    if let Err(error) = outcome {
        if words.is_empty() {
            return Err(error);
        }
        notifications::notice("dictation", "Dictation stopped early", &error, Weight::Usual);
        super::stop();
    }
    Ok(words)
}

/// Goes on with the dictation over one connection, to its end or the connection's.
async fn converse(socket: &mut Socket, audio: &RefCell<Vec<u8>>, over: &Receiver<()>, dictation: &mut Dictation) -> Result<(), String> {
    // Since when Gemini is quiet, once it has all the sound.
    let mut quiet = None::<Instant>;
    loop {
        let over = over.is_closed();
        dictation.sound.append(&mut audio.borrow_mut());
        while dictation.sent < dictation.sound.len() {
            let end = dictation.sound.len().min(dictation.sent + BYTES_PER_SECOND);
            let pcm = BASE64.encode(&dictation.sound[dictation.sent..end]);
            send(socket, json!({ "audio": { "data": pcm, "mimeType": "audio/pcm;rate=16000" } })).await?;
            dictation.sent = end;
        }
        if over && quiet.is_none() {
            send(socket, json!({ "audioStreamEnd": true })).await?;
            quiet = Some(Instant::now());
        }
        if let Some(since) = quiet {
            let patience = if dictation.speaking || !dictation.draft.is_empty() { LAST_WORDS } else { LAST_SOUND };
            // Too little is left for a word.
            let heard_all = dictation.sound.len() - dictation.settled < BYTES_PER_SECOND / 5;
            if heard_all || since.elapsed() >= patience {
                return Ok(());
            }
        }
        let message = future::or(async { Some(receive(socket).await) }, async {
            async_io::Timer::after(CHUNK).await;
            None
        })
        .await;
        let Some(message) = message else { continue };
        let news = heard(&message?);
        quiet = quiet.map(|_| Instant::now());
        dictation.speaking = news.speaking.unwrap_or(dictation.speaking);
        if let Some(words) = news.draft {
            dictation.draft = words;
        }
        if let Some(words) = news.text {
            (dictation.text, dictation.draft) = (words, String::new());
        }
        // The final text of what was said comes before word of its end.
        if let (Some(false), Some(at), true) = (news.speaking, news.at, dictation.draft.is_empty()) {
            let samples = (at * BYTES_PER_SECOND as f32 / 2.0) as usize;
            dictation.settled = (samples * 2).clamp(dictation.settled, dictation.sent);
        }
        super::show_words(&dictation.settled_text(), &dictation.draft);
        if news.going_away {
            return Err("Gemini ended the session.".into());
        }
    }
}
