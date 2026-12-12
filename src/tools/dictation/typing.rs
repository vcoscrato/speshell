//! Split dictated text into runs that fit the virtual keyboard's keymap.

/// Chromium/Electron read non-alphanumeric keys on keycode 14 as Backspace and drop keycode 29.
fn keycodes_safe(chars: &[char]) -> bool {
    chars.len() <= 28 && (chars.len() < 14 || (chars[13].is_ascii() && chars[13].is_ascii_alphanumeric()))
}

fn push_distinct(chars: &mut Vec<char>, text: &str) {
    for c in text.chars() {
        if !chars.contains(&c) {
            chars.push(c);
        }
    }
}

pub(super) fn wtype_runs(text: &str) -> Vec<String> {
    let (mut found, mut run, mut chars) = (Vec::new(), String::new(), Vec::new());
    for word in text.split_whitespace() {
        let piece = format!("{word} ");
        let mut grown = chars.clone();
        push_distinct(&mut grown, &piece);
        if keycodes_safe(&grown) {
            run.push_str(&piece);
            chars = grown;
            continue;
        }
        if !run.is_empty() {
            found.push(std::mem::take(&mut run));
            chars.clear();
        }
        let mut distinct = Vec::new();
        push_distinct(&mut distinct, &piece);
        if keycodes_safe(&distinct) {
            run = piece;
            chars = distinct;
            continue;
        }
        for ch in piece.chars() {
            let mut next = chars.clone();
            if !next.contains(&ch) {
                next.push(ch);
            }
            if !run.is_empty() && !keycodes_safe(&next) {
                found.push(std::mem::take(&mut run));
                run.push(ch);
                chars.clear();
                chars.push(ch);
            } else {
                run.push(ch);
                chars = next;
            }
        }
    }
    if !run.is_empty() {
        found.push(run);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wtype_runs_stay_keycode_safe() {
        for text in [
            "unproblematic",
            "unpredictably,",
            "abcdefghijklmnopqrstuvwxyz0123456789",
            "hello world from speshell",
            "ação rápida com ç e é no meio de uma frase longa",
        ] {
            let parts = wtype_runs(text);
            let words: Vec<&str> = text.split_whitespace().collect();
            let expected = if words.is_empty() { String::new() } else { format!("{} ", words.join(" ")) };
            assert_eq!(parts.concat(), expected, "text={text:?}");
            for part in &parts {
                let mut distinct = Vec::new();
                push_distinct(&mut distinct, part);
                assert!(keycodes_safe(&distinct), "unsafe run {part:?} for {text:?}");
            }
        }
    }
}
