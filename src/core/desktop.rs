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

/// Desktop Entry spec `Exec` parser: unescapes string escapes, handles double-quoted
/// arguments (preserving explicit `""`), drops standard `%` field codes, turns `%%` into `%`.
pub fn exec_argv(value: &str) -> Vec<String> {
    let mut text = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            let esc = match chars.peek() {
                Some('s') => Some(' '),
                Some('n') => Some('\n'),
                Some('r') => Some('\r'),
                Some('t') => Some('\t'),
                Some('\\') => Some('\\'),
                _ => None,
            };
            if let Some(u) = esc {
                chars.next();
                text.push(u);
                continue;
            }
        }
        text.push(c);
    }
    let (mut args, mut cur, mut quoted, mut has_quote) = (Vec::new(), None::<String>, false, false);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' if !quoted => {
                if let Some(w) = cur.take() {
                    args.push((w, has_quote));
                    has_quote = false;
                }
            }
            '"' => {
                quoted = !quoted;
                has_quote = true;
                cur.get_or_insert_with(String::new);
            }
            '\\' if quoted => cur.get_or_insert_with(String::new).push(chars.next().unwrap_or('\\')),
            c => cur.get_or_insert_with(String::new).push(c),
        }
    }
    if let Some(w) = cur {
        args.push((w, has_quote));
    }
    args.into_iter()
        .filter_map(|(w, was_quoted)| {
            let mut out = String::with_capacity(w.len());
            let mut stripped = false;
            let mut cs = w.chars();
            while let Some(c) = cs.next() {
                if c == '%' {
                    match cs.next() {
                        Some('%') => out.push('%'),
                        Some('f' | 'F' | 'u' | 'U' | 'i' | 'c' | 'k' | 'd' | 'D' | 'n' | 'N' | 'v' | 'm') => stripped = true,
                        Some(other) => {
                            out.push('%');
                            out.push(other);
                        }
                        None => out.push('%'),
                    }
                } else {
                    out.push(c);
                }
            }
            (!out.is_empty() || (was_quoted && !stripped)).then_some(out)
        })
        .collect()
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
