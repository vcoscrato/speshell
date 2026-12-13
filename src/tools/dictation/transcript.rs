//! Speech detection, language selection and alignment of successive speech passes.

use super::{FRAME, RATE};
use serde_json::Value;
use std::time::Instant;

const LANGUAGES: &str = "\
en:english zh:chinese de:german es:spanish ru:russian ko:korean fr:french ja:japanese pt:portuguese \
tr:turkish pl:polish ca:catalan nl:dutch ar:arabic sv:swedish it:italian id:indonesian hi:hindi fi:finnish \
vi:vietnamese he:hebrew uk:ukrainian el:greek ms:malay cs:czech ro:romanian da:danish hu:hungarian ta:tamil \
no:norwegian th:thai ur:urdu hr:croatian bg:bulgarian lt:lithuanian la:latin mi:maori ml:malayalam cy:welsh \
sk:slovak te:telugu fa:persian lv:latvian bn:bengali sr:serbian az:azerbaijani sl:slovenian kn:kannada \
et:estonian mk:macedonian br:breton eu:basque is:icelandic hy:armenian ne:nepali mn:mongolian bs:bosnian \
kk:kazakh sq:albanian sw:swahili gl:galician mr:marathi pa:punjabi si:sinhala km:khmer sn:shona yo:yoruba \
so:somali af:afrikaans oc:occitan ka:georgian be:belarusian tg:tajik sd:sindhi gu:gujarati am:amharic \
yi:yiddish lo:lao uz:uzbek fo:faroese ht:haitian_creole ps:pashto tk:turkmen nn:nynorsk mt:maltese \
sa:sanskrit lb:luxembourgish my:myanmar bo:tibetan tl:tagalog mg:malagasy as:assamese tt:tatar haw:hawaiian \
ln:lingala ha:hausa ba:bashkir jw:javanese su:sundanese yue:cantonese";

const FAMILIES: &[&[&str]] = &[&["pt", "es", "gl", "ca", "it", "fr", "ro", "la", "oc"], &["en", "de", "nl", "af", "da", "sv", "no", "nn", "is", "lb"]];

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Word {
    text: String,
    start: f64,
    end: f64,
}

impl Word {
    pub(super) fn append(words: &mut Vec<Self>, piece: &str, start: f64, end: f64) {
        // A control character becomes a keystroke in the focused window.
        let text: String = piece.chars().filter(|c| !c.is_control()).collect();
        if text.is_empty() || special_token(&text) {
            return;
        }
        if let Some(last) = words.last_mut()
            && !text.starts_with(' ')
        {
            last.text.push_str(&text);
            last.end = end;
        } else {
            words.push(Self { text, start, end });
        }
    }
}

pub(super) struct Pass {
    pub language: &'static str,
    pub words: Vec<Word>,
}

impl Pass {
    pub(super) fn whisper(result: &Value) -> Self {
        Self { language: language_code(result["language"].as_str().unwrap_or("")), words: words_of(result, 0.0) }
    }
}

pub(super) fn language_code(name: &str) -> &'static str {
    let want = name.trim().to_ascii_lowercase().replace(' ', "_");
    LANGUAGES.split_whitespace().find_map(|p| p.split_once(':').filter(|(_, n)| *n == want).map(|(c, _)| c)).unwrap_or("")
}

pub(super) fn closest_language(code: &str, allowed: &[String]) -> String {
    for family in FAMILIES {
        if family.contains(&code)
            && let Some(candidate) = allowed.iter().find(|c| family.contains(&c.as_str()))
        {
            return candidate.clone();
        }
    }
    allowed.first().cloned().unwrap_or_default()
}

pub(super) fn speech_threshold(loudness: &[f64]) -> f64 {
    if loudness.is_empty() {
        return f64::INFINITY;
    }
    let mut quiet: Vec<f64> = loudness.iter().step_by((loudness.len() / 500).max(1)).copied().collect();
    quiet.sort_by(f64::total_cmp);
    (3.0 * quiet[quiet.len() / 10]).max(100.0)
}

pub(super) fn speech_seconds(loudness: &[f64], threshold: f64, since: f64) -> f64 {
    let start = ((since * RATE as f64 / FRAME as f64).max(0.0) as usize).min(loudness.len());
    loudness[start..].iter().filter(|&&v| v > threshold).count() as f64 * FRAME as f64 / RATE as f64
}

fn bracketed(text: &str) -> bool {
    let t = text.trim();
    !t.contains('\n') && t.len() >= 2 && (t.starts_with('(') || t.starts_with('[')) && (t.ends_with(')') || t.ends_with(']'))
}

fn special_token(text: &str) -> bool {
    let t = text.trim();
    !t.contains('\n') && t.len() >= 4 && t.starts_with("[_") && t.ends_with("_]")
}

/// Parses `whisper-server`'s `verbose_json` reply into timed words offset by `offset`.
pub(super) fn words_of(result: &Value, offset: f64) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let Some(segments) = result.get("segments").and_then(Value::as_array) else { return words };
    for segment in segments {
        if segment["no_speech_prob"].as_f64().unwrap_or(0.0) > 0.6 || bracketed(segment["text"].as_str().unwrap_or("")) {
            continue;
        }
        for piece in segment["words"].as_array().into_iter().flatten() {
            let text = piece["word"].as_str().unwrap_or("");
            let (Some(start), Some(end)) = (piece["start"].as_f64(), piece["end"].as_f64()) else { continue };
            if !text.trim().is_empty() {
                Word::append(&mut words, text, start + offset, end + offset);
            }
        }
    }
    words
}

fn norm(text: &str) -> String {
    text.to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == '_').collect()
}

pub(super) fn text_of(words: &[Word]) -> String {
    words.iter().map(|w| w.text.as_str()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn finish(mut prefix: Vec<Word>, tail: &[Word]) -> String {
    let rest = after_repeat(&prefix, tail);
    prefix.extend_from_slice(rest);
    text_of(&prefix)
}

fn after_repeat<'a>(settled: &[Word], words: &'a [Word]) -> &'a [Word] {
    for count in (1..=5.min(settled.len()).min(words.len())).rev() {
        if settled[settled.len() - count..].iter().zip(&words[..count]).all(|(a, b)| norm(&a.text) == norm(&b.text)) {
            return &words[count..];
        }
    }
    words
}

fn resume(words: &[Word], settled: &[Word]) -> usize {
    if settled.is_empty() {
        return 0;
    }
    if words.len() >= settled.len() && words[..settled.len()].iter().zip(settled).all(|(a, b)| norm(&a.text) == norm(&b.text)) {
        return settled.len();
    }
    let last = norm(&settled[settled.len() - 1].text);
    let (lo, hi) = (settled.len().saturating_sub(3), words.len().min(settled.len() + 3));
    (lo..hi).filter(|&i| norm(&words[i].text) == last).min_by_key(|&i| (i as isize + 1 - settled.len() as isize).abs()).map_or(settled.len(), |i| i + 1)
}

pub(super) struct StreamState {
    pub languages: Vec<String>,
    pub vocabulary: String,
    pub language: String,
    pub offset: f64,
    settled: Vec<Word>,
    start: usize,
    previous: Vec<Word>,
    pub pending: Vec<Word>,
    pub heard: f64,
    pub passed_at: Option<Instant>,
    shown: (String, String),
}

impl StreamState {
    pub(super) fn new(languages: Vec<String>, vocabulary: String) -> Self {
        let language = if languages.len() == 1 { languages[0].clone() } else { String::new() };
        Self {
            languages,
            vocabulary: vocabulary.trim().into(),
            language,
            offset: 0.0,
            settled: Vec::new(),
            start: 0,
            previous: Vec::new(),
            pending: Vec::new(),
            heard: 0.0,
            passed_at: None,
            shown: (String::new(), String::new()),
        }
    }

    pub(super) fn prompt(&self) -> String {
        let ctx = text_of(&self.settled[..self.start]);
        let tail: String = ctx.chars().rev().take(200).collect::<Vec<_>>().into_iter().rev().collect();
        format!("{} {tail}", self.vocabulary).trim().to_string()
    }

    pub(super) fn trim(&mut self, loudness: &[f64], threshold: f64, length: f64) {
        if length - self.offset >= 12.0 && !self.previous.is_empty() && loudness.len() >= 10 && loudness[loudness.len() - 10..].iter().all(|&v| v <= threshold)
        {
            self.offset = length - 0.15;
            self.start = self.settled.len();
            self.previous.clear();
        }
    }

    pub(super) fn committed(&self) -> &[Word] {
        &self.settled[..self.start]
    }

    fn keeps_language(&mut self, code: &str, heard_speech: f64) -> bool {
        if !self.language.is_empty() {
            return true;
        }
        if !self.languages.is_empty() && !self.languages.iter().any(|l| l == code) {
            self.language = closest_language(code, &self.languages);
            return false;
        }
        if heard_speech >= 2.0 && !code.is_empty() {
            self.language = code.to_string();
        }
        true
    }

    pub(super) fn apply_pass(&mut self, mut result: Pass, heard_speech: f64, length: f64) -> Option<(String, String)> {
        if !self.keeps_language(result.language, heard_speech) {
            return None;
        }
        for word in &mut result.words {
            word.start += self.offset;
            word.end += self.offset;
        }
        let words = after_repeat(self.committed(), &result.words).to_vec();
        let mut agreed = words.iter().zip(&self.previous).take_while(|(a, b)| norm(&a.text) == norm(&b.text)).count();
        if length - self.offset > 20.0 {
            agreed = agreed.max(words.iter().filter(|w| w.end < length - 4.0).count());
        }
        if self.start + agreed > self.settled.len() {
            self.settled.truncate(self.start);
            self.settled.extend_from_slice(&words[..agreed]);
        }
        self.previous = words.clone();
        let idx = resume(&words, &self.settled[self.start..]).min(words.len());
        self.pending = words[idx..].to_vec();
        let shown = (text_of(&self.settled), text_of(&self.pending));
        if shown != self.shown {
            self.shown = shown.clone();
            Some(shown)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn whisper_reply_parsing_joins_subwords_and_drops_silence() {
        let reply = json!({
            "language": "english",
            "segments": [
                { "text": " [Music]", "no_speech_prob": 0.1, "words": [{ "word": " [Music]", "start": 0.0, "end": 0.5 }] },
                { "text": " hallo", "no_speech_prob": 0.85, "words": [{ "word": " hallo", "start": 0.5, "end": 0.9 }] },
                { "text": " Hello world", "no_speech_prob": 0.05, "words": [
                    { "word": " [_BEG_]", "start": 1.0, "end": 1.0 },
                    { "word": " Hel", "start": 1.0, "end": 1.2 },
                    { "word": "lo", "start": 1.2, "end": 1.4 },
                    { "word": " world!", "start": 1.5, "end": 1.9 }
                ]}
            ]
        });
        let words = words_of(&reply, 2.0);
        assert_eq!(words.len(), 2);
        assert_eq!((words[0].text.as_str(), words[1].text.as_str()), (" Hello", " world!"));
        assert!((words[0].start - 3.0).abs() < 1e-6 && (words[0].end - 3.4).abs() < 1e-6);
        assert_eq!(text_of(&words), "Hello world!");
    }

    #[test]
    fn joins_parakeet_tokens_and_strips_control_keys() {
        let mut words = Vec::new();
        for text in ["A", "man", "hã", ",", " ", "sim", "!\r\n"] {
            Word::append(&mut words, text, 0.0, 0.5);
        }
        assert_eq!(text_of(&words), "Amanhã, sim!");
        assert_eq!(words.len(), 2);
    }

    #[test]
    fn streaming_settle_agrees_across_passes_and_trims() {
        let mut st = StreamState::new(vec!["en".into(), "pt".into()], "Speshell".into());
        let es = json!({ "language": "spanish", "segments": [{ "text": " hola", "no_speech_prob": 0.0, "words": [{ "word": " hola", "start": 0.0, "end": 0.5 }] }] });
        assert_eq!(st.apply_pass(Pass::whisper(&es), 1.2, 2.0), None);
        assert_eq!(st.language, "pt");

        let p1 = json!({ "language": "portuguese", "segments": [{ "text": " olá mundo", "no_speech_prob": 0.0, "words": [
            { "word": " olá", "start": 0.1, "end": 0.5 }, { "word": " mundo", "start": 0.6, "end": 1.0 }
        ]}]});
        assert_eq!(st.apply_pass(Pass::whisper(&p1), 1.2, 2.0), Some(("".into(), "olá mundo".into())));

        let p2 = json!({ "language": "portuguese", "segments": [{ "text": " olá mundo novo", "no_speech_prob": 0.0, "words": [
            { "word": " olá", "start": 0.1, "end": 0.5 }, { "word": " mundo", "start": 0.6, "end": 1.0 }, { "word": " novo", "start": 1.1, "end": 1.5 }
        ]}]});
        assert_eq!(st.apply_pass(Pass::whisper(&p2), 1.8, 3.0), Some(("olá mundo".into(), "novo".into())));
        assert_eq!(st.apply_pass(Pass::whisper(&p2), 2.0, 3.5), Some(("olá mundo novo".into(), "".into())));

        st.trim(&[50.0; 15], 100.0, 14.0);
        assert!((st.offset - 13.85).abs() < 1e-6 && st.start == 3 && st.prompt() == "Speshell olá mundo novo");

        let p3 = json!({ "language": "portuguese", "segments": [{ "text": " novo dia", "no_speech_prob": 0.0, "words": [
            { "word": " novo", "start": 0.0, "end": 0.3 }, { "word": " dia", "start": 0.4, "end": 0.8 }
        ]}]});
        assert_eq!(finish(st.committed().to_owned(), &Pass::whisper(&p3).words), "olá mundo novo dia");
        assert_eq!(finish(st.committed().to_owned(), &[]), "olá mundo novo");
        assert_eq!(st.apply_pass(Pass::whisper(&p3), 1.0, 15.0), Some(("olá mundo novo".into(), "dia".into())));
    }
}
