//! Alignment of successive speech passes over a growing recording.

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

fn special_token(text: &str) -> bool {
    let t = text.trim();
    !t.contains('\n') && t.len() >= 4 && t.starts_with("[_") && t.ends_with("_]")
}

fn norm(text: &str) -> String {
    text.to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == '_').collect()
}

fn text_of(words: &[Word]) -> String {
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

#[derive(Default)]
pub(super) struct Stream {
    /// Seconds into the recording where the next pass starts.
    pub offset: f64,
    settled: Vec<Word>,
    start: usize,
    previous: Vec<Word>,
    pub pending: Vec<Word>,
}

impl Stream {
    /// Keeps what a long enough stretch has settled, and has the next pass start after it.
    pub(super) fn commit(&mut self, length: f64) {
        if length - self.offset >= 12.0 && !self.previous.is_empty() {
            self.offset = length - 0.15;
            self.start = self.settled.len();
            self.previous.clear();
        }
    }

    pub(super) fn committed(&self) -> &[Word] {
        &self.settled[..self.start]
    }

    pub(super) fn apply_pass(&mut self, mut heard: Vec<Word>, length: f64) -> (String, String) {
        for word in &mut heard {
            word.start += self.offset;
            word.end += self.offset;
        }
        let words = after_repeat(self.committed(), &heard).to_vec();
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
        (text_of(&self.settled), text_of(&self.pending))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_parakeet_tokens_and_strips_control_keys() {
        let mut words = Vec::new();
        for text in ["A", "man", "hã", ",", " ", "sim", "!\r\n", "[_BEG_]"] {
            Word::append(&mut words, text, 0.0, 0.5);
        }
        assert_eq!(text_of(&words), "Amanhã, sim!");
        assert_eq!(words.len(), 2);
    }

    #[test]
    fn streaming_settle_agrees_across_passes_and_trims() {
        let pass =
            |text: &str| text.split(' ').enumerate().map(|(i, w)| Word { text: format!(" {w}"), start: i as f64, end: i as f64 + 0.5 }).collect::<Vec<_>>();
        let shown = |settled: &str, pending: &str| (settled.to_string(), pending.to_string());
        let mut st = Stream::default();
        assert_eq!(st.apply_pass(pass("olá mundo"), 2.0), shown("", "olá mundo"));
        assert_eq!(st.apply_pass(pass("olá mundo novo"), 3.0), shown("olá mundo", "novo"));
        assert_eq!(st.apply_pass(pass("olá mundo novo"), 3.5), shown("olá mundo novo", ""));

        st.commit(14.0);
        assert!((st.offset - 13.85).abs() < 1e-6 && text_of(st.committed()) == "olá mundo novo");

        // The next pass starts a little early and hears the last word again.
        assert_eq!(finish(st.committed().to_owned(), &pass("novo dia")), "olá mundo novo dia");
        assert_eq!(finish(st.committed().to_owned(), &[]), "olá mundo novo");
        assert_eq!(st.apply_pass(pass("novo dia"), 15.0), shown("olá mundo novo", "dia"));
    }
}
