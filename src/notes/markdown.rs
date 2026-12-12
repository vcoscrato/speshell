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
                && let Some(end) = text[i + 6..].find('}')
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
        // Bare X_1 or X^2 on word boundaries
        if i + 2 < b.len()
            && b[i].is_ascii_alphabetic()
            && matches!(b[i + 1], b'_' | b'^')
            && b[i + 2].is_ascii_alphanumeric()
            && (i == 0 || !is_word(b[i - 1]))
            && !b.get(i + 3).is_some_and(|&c| is_word(c))
            && let Some(s) = if b[i + 1] == b'_' { to_sub(&text[i + 2..i + 3]) } else { to_sup(&text[i + 2..i + 3]) }
        {
            out.push(b[i] as char);
            out.push_str(&s);
            i += 3;
            continue;
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn url_len(text: &str) -> usize {
    text.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '(' | ')' | '[' | ']')).unwrap_or(text.len())
}

fn next_verbatim(line: &str, from: usize) -> Option<(usize, usize)> {
    let b = line.as_bytes();
    let mut i = from;
    while i < b.len() {
        if b[i] == b'`' {
            let n = b[i..].iter().take_while(|&&c| c == b'`').count();
            if let Some(rel) = line[i + n..].find(&line[i..i + n]) {
                return Some((i, i + n + rel + n));
            }
            i += n;
            continue;
        }
        if b[i] == b'<'
            && let Some(rel) = line[i + 1..].find('>')
            && rel > 0
            && !line[i + 1..i + 1 + rel].chars().any(char::is_whitespace)
        {
            return Some((i, i + 2 + rel));
        }
        if b[i] == b']'
            && b.get(i + 1) == Some(&b'(')
            && let Some(rel) = line[i + 2..].find(')')
        {
            return Some((i, i + 3 + rel));
        }
        let rest = &line[i..];
        if (i == 0 || !is_word(b[i - 1])) && (rest.starts_with("https://") || rest.starts_with("http://") || rest.starts_with("www.")) {
            let end = i + url_len(rest);
            if end > i {
                return Some((i, end));
            }
        }
        i += rest.chars().next()?.len_utf8();
    }
    None
}

fn texify_line(line: &str) -> String {
    let (mut out, mut last) = (String::with_capacity(line.len()), 0);
    while let Some((start, end)) = next_verbatim(line, last) {
        out.push_str(&texify_plain(&line[last..start]));
        out.push_str(&line[start..end]);
        last = end;
    }
    out.push_str(&texify_plain(&line[last..]));
    out
}

fn push_link(links: &mut Vec<(String, String)>, label: &str, url: &str) {
    if (url.starts_with("http://") || url.starts_with("https://")) && url.len() > 8 && !links.iter().any(|(_, u)| u == url) {
        links.push((if label.is_empty() { url } else { label }.into(), url.into()));
    }
}

fn strip_inline(text: &str, links: &mut Vec<(String, String)>) -> String {
    let (b, mut out, mut i) = (text.as_bytes(), String::with_capacity(text.len()), 0);
    while i < b.len() {
        let rest = &text[i..];
        if b[i] == b'`' {
            let n = b[i..].iter().take_while(|&&c| c == b'`').count();
            if let Some(rel) = text[i + n..].find(&text[i..i + n]) {
                out.push_str(&text[i + n..i + n + rel]);
                i += 2 * n + rel;
                continue;
            }
            out.push_str(&text[i..i + n]);
            i += n;
            continue;
        }
        if b[i] == b'['
            && let Some(mid) = text[i + 1..].find("](")
            && let Some(end) = text[i + 3 + mid..].find(')')
        {
            let (label, url) = (&text[i + 1..i + 1 + mid], text[i + 3 + mid..i + 3 + mid + end].trim());
            out.push_str(label);
            push_link(links, label, url);
            i += 4 + mid + end;
            continue;
        }
        if b[i] == b'<'
            && let Some(end) = text[i + 1..].find('>')
        {
            let inner = &text[i + 1..i + 1 + end];
            if (inner.starts_with("http://") || inner.starts_with("https://")) && !inner.chars().any(char::is_whitespace) {
                out.push_str(inner);
                push_link(links, inner, inner);
                i += end + 2;
                continue;
            }
        }
        if (i == 0 || !is_word(b[i - 1])) && (rest.starts_with("https://") || rest.starts_with("http://")) {
            let end = i + url_len(rest);
            out.push_str(&text[i..end]);
            let url = text[i..end].trim_end_matches(['.', ',', ';', ':']);
            push_link(links, url, url);
            i = end;
            continue;
        }
        if (rest.starts_with("**") || rest.starts_with("__"))
            && let Some(rel) = text[i + 2..].find(&text[i..i + 2])
            && rel > 0
        {
            out.push_str(&strip_inline(&text[i + 2..i + 2 + rel], links));
            i += 4 + rel;
            continue;
        }
        if b[i] == b'*'
            && b.get(i + 1).is_some_and(|c| !c.is_ascii_whitespace())
            && let Some(rel) = text[i + 1..].find('*')
            && rel > 0
        {
            out.push_str(&strip_inline(&text[i + 1..i + 1 + rel], links));
            i += 2 + rel;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn block(kind: &str, level: i32, prefix: &str, text: String, url: String, bold: bool) -> NoteBlock {
    NoteBlock { kind: kind.into(), level, prefix: prefix.into(), text: text.into(), url: url.into(), bold }
}

fn emit_inline(kind: &str, level: i32, prefix: &str, raw: &str, bold: bool, out: &mut Vec<NoteBlock>) {
    let mut links = Vec::new();
    let clean = strip_inline(&texify_line(raw), &mut links);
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

pub fn render_blocks(source: &str) -> Vec<NoteBlock> {
    if source.trim().is_empty() {
        return Vec::new();
    }
    let (mut out, mut para, mut code, mut in_fence, mut fence_ch) = (Vec::new(), Vec::new(), Vec::new(), false, b'`');
    for raw in source.lines() {
        let t = raw.trim();
        if in_fence {
            if t.len() >= 3 && t.as_bytes().iter().all(|&c| c == fence_ch) {
                out.push(block("code", 0, "", code.join("\n"), String::new(), false));
                code.clear();
                in_fence = false;
            } else {
                code.push(raw.to_string());
            }
            continue;
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            flush_para(&mut para, &mut out);
            in_fence = true;
            fence_ch = t.as_bytes()[0];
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
    if in_fence && !code.is_empty() {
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
