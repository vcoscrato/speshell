//! Render Markdown and lightweight TeX into Slint note blocks.

use crate::NoteBlock;

const SYMBOLS: &[(&str, &str)] = &[
    ("alpha", "α"),
    ("beta", "β"),
    ("gamma", "γ"),
    ("delta", "δ"),
    ("pi", "π"),
    ("theta", "θ"),
    ("lambda", "λ"),
    ("sigma", "σ"),
    ("sum", "∑"),
    ("int", "∫"),
    ("infty", "∞"),
    ("approx", "≈"),
    ("neq", "≠"),
    ("le", "≤"),
    ("ge", "≥"),
    ("times", "×"),
    ("div", "÷"),
    ("pm", "±"),
];

fn map_script(s: &str, keys: &str, vals: &str) -> Option<String> {
    s.chars().map(|c| keys.find(c).and_then(|i| vals.chars().nth(i))).collect()
}
fn to_sub(s: &str) -> Option<String> {
    map_script(s, "0123456789+-=aehijklmnoprstuvx", "₀₁₂₃₄₅₆₇₈₉₊₋₌ₐₑₕᵢⱼₖₗₘₙₒₚᵣₛₜᵤᵥₓ")
}
fn to_sup(s: &str) -> Option<String> {
    map_script(s, "0123456789+-=abcdefghijklmnoprstuvwxyz", "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼ᵃᵇᶜᵈᵉᶠᵍʰⁱʲᵏˡᵐⁿᵒᵖʳˢᵗᵘᵛʷˣʸᶻ")
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}
fn is_script(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'=')
}

/// Finds the byte index of the matching `}` for an opening `{` just before `s`.
fn matching_brace(s: &str) -> Option<usize> {
    let mut depth = 1usize;
    for (i, b) in s.bytes().enumerate() {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn texify_plain(text: &str) -> String {
    let b = text.as_bytes();
    let (mut out, mut i) = (String::with_capacity(text.len()), 0);
    while i < b.len() {
        // $base_{arg}$ or $base^{arg}$
        if b[i] == b'$' {
            let mut j = i + 1;
            let base_end = j + b[j..].iter().take_while(|c| c.is_ascii_alphanumeric()).count();
            if base_end > j && matches!(b.get(base_end), Some(b'_' | b'^')) {
                let op = b[base_end];
                j = base_end + 1;
                let braced = b.get(j) == Some(&b'{');
                if braced {
                    j += 1;
                }
                let arg_start = j;
                while j < b.len() && is_script(b[j]) {
                    j += 1;
                }
                let arg_end = j;
                let ok_brace = !braced || b.get(j) == Some(&b'}');
                if braced && ok_brace {
                    j += 1;
                }
                if arg_end > arg_start && ok_brace && b.get(j) == Some(&b'$') {
                    out.push_str(&text[i + 1..base_end]);
                    let arg = &text[arg_start..arg_end];
                    match if op == b'_' { to_sub(arg) } else { to_sup(arg) } {
                        Some(s) => out.push_str(&s),
                        None => {
                            out.push(op as char);
                            out.push_str(arg);
                        }
                    }
                    i = j + 1;
                    continue;
                }
            }
        }
        // \sqrt{...} or \symbol
        if b[i] == b'\\' {
            if text[i..].starts_with("\\sqrt{")
                && let Some(end) = matching_brace(&text[i + 6..])
                && end > 0
            {
                out.push_str("√(");
                out.push_str(&texify_plain(&text[i + 6..i + 6 + end]));
                out.push(')');
                i += 7 + end;
                continue;
            }
            let len = b[i + 1..].iter().take_while(|c| c.is_ascii_lowercase()).count();
            if len > 0
                && !b.get(i + 1 + len).is_some_and(|&c| is_word(c))
                && let Some(&(_, sym)) = SYMBOLS.iter().find(|&&(k, _)| k == &text[i + 1..i + 1 + len])
            {
                out.push_str(sym);
                i += 1 + len;
                continue;
            }
        }
        // Bare X_1 or X^2 on word boundaries, or X_{12} / X^{12}
        if i + 2 < b.len() && b[i].is_ascii_alphabetic() && matches!(b[i + 1], b'_' | b'^') && (i == 0 || !is_word(b[i - 1])) {
            let (arg, next) = if b[i + 2] == b'{' {
                matching_brace(&text[i + 3..])
                    .filter(|&e| e > 0 && text.as_bytes()[i + 3..i + 3 + e].iter().all(|&c| is_script(c)))
                    .map_or(("", 0), |e| (&text[i + 3..i + 3 + e], i + 4 + e))
            } else if b[i + 2].is_ascii_alphanumeric() && !b.get(i + 3).is_some_and(|&c| is_word(c)) {
                (&text[i + 2..i + 3], i + 3)
            } else {
                ("", 0)
            };
            if next > 0
                && let Some(s) = if b[i + 1] == b'_' { to_sub(arg) } else { to_sup(arg) }
            {
                out.push(b[i] as char);
                out.push_str(&s);
                i = next;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Scans a bare URL, allowing balanced parentheses like `https://en.wikipedia.org/wiki/Foo_(bar)`.
fn url_len(text: &str) -> usize {
    let mut depth = 0usize;
    for (i, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            c if c.is_whitespace() || matches!(c, '<' | '>' | ')' | '[' | ']') => return i,
            _ => {}
        }
    }
    text.len()
}

/// Matches a Markdown link `[label](url)` starting at `text[0] == '['`, allowing balanced parens in URL.
fn match_md_link(text: &str) -> Option<(&str, &str, usize)> {
    let close_br = text[1..].find(['[', ']'])?;
    if text.as_bytes().get(1 + close_br) != Some(&b']') || text.as_bytes().get(2 + close_br) != Some(&b'(') {
        return None;
    }
    let url_start = 3 + close_br;
    let mut depth = 1usize;
    for (rel, b) in text[url_start..].bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&text[1..1 + close_br], text[url_start..url_start + rel].trim(), url_start + rel + 1));
                }
            }
            b'\n' => return None,
            _ => {}
        }
    }
    None
}

fn push_link(links: &mut Vec<(String, String)>, label: &str, url: &str) {
    if (url.starts_with("http://") || url.starts_with("https://")) && url.len() > 8 && !links.iter().any(|(_, u)| u == url) {
        links.push((if label.is_empty() { url } else { label }.into(), url.into()));
    }
}

/// Single-pass inline parser: converts TeX on plain spans while keeping code and URLs verbatim;
/// when `strip` is true, also removes Markdown delimiters and collects links.
fn parse_inline(text: &str, strip: bool, links: &mut Vec<(String, String)>) -> String {
    let (b, mut out, mut plain_start, mut i) = (text.as_bytes(), String::with_capacity(text.len()), 0, 0);
    let flush = |out: &mut String, from: &mut usize, to: usize| {
        if *from < to {
            out.push_str(&texify_plain(&text[*from..to]));
            *from = to;
        }
    };
    while i < b.len() {
        let rest = &text[i..];
        // Backtick code span: verbatim (never TeXified).
        if b[i] == b'`' {
            let n = b[i..].iter().take_while(|&&c| c == b'`').count();
            if let Some(rel) = text[i + n..].find(&text[i..i + n]) {
                flush(&mut out, &mut plain_start, i);
                out.push_str(if strip { &text[i + n..i + n + rel] } else { &text[i..i + 2 * n + rel] });
                i += 2 * n + rel;
                plain_start = i;
                continue;
            }
            i += n;
            continue;
        }
        // Markdown link [label](url): label is parsed, URL stays verbatim.
        if b[i] == b'['
            && let Some((label, url, len)) = match_md_link(rest)
        {
            flush(&mut out, &mut plain_start, i);
            if strip {
                let clean_label = parse_inline(label, true, &mut Vec::new());
                out.push_str(&clean_label);
                push_link(links, &clean_label, url);
            } else {
                out.push('[');
                out.push_str(&parse_inline(label, false, links));
                out.push_str("](");
                out.push_str(url);
                out.push(')');
            }
            i += len;
            plain_start = i;
            continue;
        }
        // Autolink <https://...>
        if b[i] == b'<'
            && let Some(end) = text[i + 1..].find('>')
            && end > 0
        {
            let inner = &text[i + 1..i + 1 + end];
            if !inner.chars().any(char::is_whitespace) {
                let is_http = inner.starts_with("http://") || inner.starts_with("https://");
                if !strip || is_http {
                    flush(&mut out, &mut plain_start, i);
                    out.push_str(if strip { inner } else { &text[i..i + end + 2] });
                    if strip && is_http {
                        push_link(links, inner, inner);
                    }
                    i += end + 2;
                    plain_start = i;
                    continue;
                }
            }
        }
        // Bare URL
        if (i == 0 || !is_word(b[i - 1])) && (rest.starts_with("https://") || rest.starts_with("http://") || (!strip && rest.starts_with("www."))) {
            let end = i + url_len(rest);
            if end > i {
                flush(&mut out, &mut plain_start, i);
                out.push_str(&text[i..end]);
                if strip {
                    let url = text[i..end].trim_end_matches(['.', ',', ';', ':']);
                    push_link(links, url, url);
                }
                i = end;
                plain_start = i;
                continue;
            }
        }
        // Strong emphasis (** or __)
        if strip
            && (rest.starts_with("**") || rest.starts_with("__"))
            && b.get(i + 2).is_some_and(|c| !c.is_ascii_whitespace())
            && (b[i] == b'*' || i == 0 || !is_word(b[i - 1]))
            && let Some(rel) = text[i + 2..].find(&text[i..i + 2])
            && rel > 0
            && !b[i + 2 + rel - 1].is_ascii_whitespace()
            && (b[i] == b'*' || !b.get(i + 4 + rel).is_some_and(|&c| is_word(c)))
            && (b[i] == b'*' || text[i + 2..i + 2 + rel].contains(char::is_whitespace))
        {
            flush(&mut out, &mut plain_start, i);
            out.push_str(&parse_inline(&text[i + 2..i + 2 + rel], true, links));
            i += 4 + rel;
            plain_start = i;
            continue;
        }
        // Single * emphasis (skip multiplication like 2*3 + 4*5)
        if strip
            && b[i] == b'*'
            && b.get(i + 1).is_some_and(|&c| !c.is_ascii_whitespace() && c != b'*')
            && !(i > 0 && b[i - 1].is_ascii_digit() && b[i + 1].is_ascii_digit())
            && let Some(rel) = text[i + 1..].find('*')
            && rel > 0
            && !b[i + rel].is_ascii_whitespace()
            && !(b[i + rel].is_ascii_digit() && b.get(i + 2 + rel).is_some_and(u8::is_ascii_digit))
        {
            flush(&mut out, &mut plain_start, i);
            out.push_str(&parse_inline(&text[i + 1..i + 1 + rel], true, links));
            i += 2 + rel;
            plain_start = i;
            continue;
        }
        i += rest.chars().next().unwrap().len_utf8();
    }
    flush(&mut out, &mut plain_start, b.len());
    out
}

#[cfg(test)]
fn texify_line(line: &str) -> String {
    parse_inline(line, false, &mut Vec::new())
}

fn block(kind: &str, level: i32, prefix: &str, text: String, url: String, bold: bool) -> NoteBlock {
    NoteBlock { kind: kind.into(), level, prefix: prefix.into(), text: text.into(), url: url.into(), bold }
}

fn emit_inline(kind: &str, level: i32, prefix: &str, raw: &str, bold: bool, out: &mut Vec<NoteBlock>) {
    let mut links = Vec::new();
    let clean = parse_inline(raw, true, &mut links);
    if kind == "paragraph" && links.len() == 1 && clean.trim() == links[0].0.trim() {
        let (label, url) = links.remove(0);
        out.push(block("link", 0, "", label, url, false));
        return;
    }
    out.push(block(kind, level, prefix, clean, String::new(), bold));
    for (label, url) in links {
        out.push(block("link", 0, "", label, url, false));
    }
}

fn flush_para(para: &mut Vec<String>, out: &mut Vec<NoteBlock>) {
    if para.is_empty() {
        return;
    }
    let joined = para.join("\n");
    para.clear();
    let t = joined.trim();
    let bold = t.starts_with("**") && t.ends_with("**") && t.len() > 4 && !t[2..t.len() - 2].contains("**");
    emit_inline("paragraph", 0, "", t, bold, out);
}

fn fence_prefix(t: &str) -> Option<(u8, usize)> {
    let ch = *t.as_bytes().first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let len = t.bytes().take_while(|&b| b == ch).count();
    (len >= 3 && (ch == b'~' || !t[len..].contains('`'))).then_some((ch, len))
}

pub fn render_blocks(source: &str) -> Vec<NoteBlock> {
    if source.trim().is_empty() {
        return Vec::new();
    }
    let (mut out, mut para, mut code, mut fence) = (Vec::new(), Vec::new(), Vec::new(), None::<(u8, usize)>);
    for raw in source.lines() {
        let t = raw.trim();
        if let Some((ch, min_len)) = fence {
            if t.len() >= min_len && t.bytes().all(|c| c == ch) {
                out.push(block("code", 0, "", code.join("\n"), String::new(), false));
                code.clear();
                fence = None;
            } else {
                code.push(raw.to_string());
            }
            continue;
        }
        if let Some(open) = fence_prefix(t) {
            flush_para(&mut para, &mut out);
            fence = Some(open);
            continue;
        }
        if t.is_empty() {
            flush_para(&mut para, &mut out);
            continue;
        }
        let hashes = t.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && t.as_bytes().get(hashes) == Some(&b' ') {
            flush_para(&mut para, &mut out);
            emit_inline("heading", (hashes as i32).min(3), "", t[hashes + 1..].trim(), true, &mut out);
            continue;
        }
        let rule_chars: Vec<char> = t.chars().filter(|c| !c.is_whitespace()).collect();
        if rule_chars.len() >= 3 && matches!(rule_chars[0], '-' | '*' | '_') && rule_chars.iter().all(|&c| c == rule_chars[0]) {
            flush_para(&mut para, &mut out);
            out.push(block("rule", 0, "", String::new(), String::new(), false));
            continue;
        }
        if let Some(rest) = t.strip_prefix('>') {
            flush_para(&mut para, &mut out);
            emit_inline("quote", 0, "", rest.trim(), false, &mut out);
            continue;
        }
        if t.len() >= 2 && matches!(t.as_bytes()[0], b'-' | b'*' | b'+') && t.as_bytes()[1] == b' ' {
            flush_para(&mut para, &mut out);
            let rest = t[2..].trim();
            let (pre, body) = rest
                .strip_prefix("[ ] ")
                .map(|b| ("☐", b))
                .or_else(|| rest.strip_prefix("[x] ").or_else(|| rest.strip_prefix("[X] ")).map(|b| ("☑", b)))
                .unwrap_or(("•", rest));
            emit_inline("bullet", 0, pre, body, false, &mut out);
            continue;
        }
        let digits = t.bytes().take_while(u8::is_ascii_digit).count();
        if (1..=4).contains(&digits) && matches!(t.as_bytes().get(digits), Some(b'.' | b')')) && t.as_bytes().get(digits + 1) == Some(&b' ') {
            flush_para(&mut para, &mut out);
            emit_inline("ordered", 0, &t[..=digits], t[digits + 2..].trim(), false, &mut out);
            continue;
        }
        para.push(raw.to_string());
    }
    if fence.is_some() && !code.is_empty() {
        out.push(block("code", 0, "", code.join("\n"), String::new(), false));
    }
    flush_para(&mut para, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texifies_math_and_preserves_code_and_urls() {
        assert_eq!(texify_line(r"$X_{12}$ + $Y^2$ = \alpha \times \sqrt{x}"), "X₁₂ + Y² = α × √(x)");
        assert_eq!(texify_line(r"\sqrt{x_{1}} + \sqrt{a^2}"), "√(x₁) + √(a²)");
        assert_eq!(texify_line("a_1 + b^2 and `a_1 \\alpha`"), "a₁ + b² and `a_1 \\alpha`");
        assert_eq!(texify_line(r"see https://example.com/a_1/\alpha now"), r"see https://example.com/a_1/\alpha now");
        assert_eq!(texify_line(r"[link](https://example.com/a_1) and \pi"), "[link](https://example.com/a_1) and π");
    }

    #[test]
    fn parses_blocks_fences_and_links() {
        let md = "# Title\n\n- [x] Done\n- [ ] Todo\n\n> Quote \\approx 3\n\n```\nx_1 = \\alpha\n```\n\n[Docs](https://example.com)\n";
        let blocks = render_blocks(md);
        assert_eq!((blocks[0].kind.as_str(), blocks[0].text.as_str()), ("heading", "Title"));
        assert_eq!((blocks[1].prefix.as_str(), blocks[2].prefix.as_str()), ("☑", "☐"));
        assert_eq!((blocks[3].kind.as_str(), blocks[3].text.as_str()), ("quote", "Quote ≈ 3"));
        assert_eq!((blocks[4].kind.as_str(), blocks[4].text.as_str()), ("code", "x_1 = \\alpha"));
        assert_eq!((blocks[5].kind.as_str(), blocks[5].url.as_str()), ("link", "https://example.com"));
    }

    #[test]
    fn handles_edge_cases_in_inline_and_fences() {
        let blocks = render_blocks(
            "[foo] and [bar](https://en.wikipedia.org/wiki/Rust_(programming_language))\n\n\
             2*3 + 4*5 and __init__ and *em*\n\n\
             ```inline_code```\n\n\
             ````\n```\ninner\n```\n````\n",
        );
        assert_eq!(blocks[0].text.as_str(), "[foo] and bar");
        assert_eq!(blocks[1].url.as_str(), "https://en.wikipedia.org/wiki/Rust_(programming_language)");
        assert_eq!(blocks[2].text.as_str(), "2*3 + 4*5 and __init__ and em");
        assert_eq!((blocks[3].kind.as_str(), blocks[3].text.as_str()), ("paragraph", "inline_code"));
        assert_eq!((blocks[4].kind.as_str(), blocks[4].text.as_str()), ("code", "```\ninner\n```"));
    }

    #[test]
    fn unicode_text_and_links_survive_preview() {
        let blocks = render_blocks("Olá, 世界 🌍! **ação** and `x_1`\n\n[日本語](https://example.org/日本語)");
        assert_eq!(blocks[0].text.as_str(), "Olá, 世界 🌍! ação and x_1");
        assert_eq!(blocks[1].text.as_str(), "日本語");
        assert_eq!(blocks[1].url.as_str(), "https://example.org/日本語");
        assert_eq!(texify_line("à https://example.org/π\u{2003}x_2"), "à https://example.org/π\u{2003}x₂");
    }

    #[test]
    fn unsupported_superscripts_do_not_shift_the_rest_of_the_alphabet() {
        assert_eq!(texify_line("x^q x^r x^z"), "x^q xʳ xᶻ");
    }
}
