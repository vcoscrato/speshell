//! Desktop entry fields and Exec arguments shared by the launcher and greetd.
use std::collections::HashMap;

/// Parses `[Desktop Entry]` key=value pairs from a `.desktop` file's text.
pub fn fields(text: &str) -> HashMap<&str, &str> {
    let mut in_entry = false;
    let mut fields = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if in_entry
            && !line.starts_with('#')
            && let Some((k, v)) = line.split_once('=')
        {
            fields.entry(k.trim()).or_insert(v.trim());
        }
    }
    fields
}

/// The arguments of an `Exec` line, as the Desktop Entry spec has it: its strings' escapes and double quotes undone, an
/// explicit `""` kept, the `%` field codes left out and `%%` a `%`.
pub fn exec_argv(value: &str) -> Vec<String> {
    let kept = |(word, quoted): (String, bool)| {
        let (text, had_codes) = without_field_codes(&word);
        (!text.is_empty() || (quoted && !had_codes)).then_some(text)
    };
    words(&unescape(value)).into_iter().filter_map(kept).collect()
}

/// A string with the escapes any value may have undone. Another `\` stays, for the quotes.
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        let escaped = chars.peek().filter(|_| c == '\\').and_then(|next| match next {
            's' => Some(' '),
            'n' => Some('\n'),
            'r' => Some('\r'),
            't' => Some('\t'),
            '\\' => Some('\\'),
            _ => None,
        });
        if escaped.is_some() {
            chars.next();
        }
        out.push(escaped.unwrap_or(c));
    }
    out
}

/// The words of a command, each with whether it had quotes.
fn words(text: &str) -> Vec<(String, bool)> {
    let (mut words, mut word, mut quoted, mut had_quotes) = (Vec::new(), None::<String>, false, false);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' if !quoted => {
                if let Some(word) = word.take() {
                    words.push((word, had_quotes));
                    had_quotes = false;
                }
            }
            '"' => {
                quoted = !quoted;
                had_quotes = true;
                word.get_or_insert_default();
            }
            '\\' if quoted => word.get_or_insert_default().push(chars.next().unwrap_or('\\')),
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word.map(|word| (word, had_quotes)));
    words
}

/// A word without its field codes, and whether it had any.
fn without_field_codes(word: &str) -> (String, bool) {
    let (mut out, mut had_codes) = (String::with_capacity(word.len()), false);
    let mut chars = word.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            None | Some('%') => out.push('%'),
            Some('f' | 'F' | 'u' | 'U' | 'i' | 'c' | 'k' | 'd' | 'D' | 'n' | 'N' | 'v' | 'm') => had_codes = true,
            Some(other) => out.extend(['%', other]),
        }
    }
    (out, had_codes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_argv_follows_desktop_spec() {
        assert_eq!(exec_argv(r#"app "" "a \"b\"" %U 100%% +%H:%M"#), vec!["app", "", "a \"b\"", "100%", "+%H:%M"]);
        assert_eq!(exec_argv(r#"foo\sbar --arg=x"#), vec!["foo", "bar", "--arg=x"]);
    }
}
