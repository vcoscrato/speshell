//! Lightweight TeX as Unicode: symbols, `\sqrt` and one-token sub- and superscripts.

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

pub(super) fn is_word(b: u8) -> bool {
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

pub(super) fn render(text: &str) -> String {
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
                out.push_str(&render(&text[i + 6..i + 6 + end]));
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

#[cfg(test)]
mod tests {
    use super::render;

    #[test]
    fn renders_scripts_symbols_and_roots() {
        assert_eq!(render(r"$X_{12}$ + $Y^2$ = \alpha \times \sqrt{x}"), "X₁₂ + Y² = α × √(x)");
        assert_eq!(render(r"\sqrt{x_{1}} + \sqrt{a^2}"), "√(x₁) + √(a²)");
        assert_eq!(render("à x_2 snake_case \\alphabet"), "à x₂ snake_case \\alphabet");
    }

    #[test]
    fn unsupported_superscripts_do_not_shift_the_rest_of_the_alphabet() {
        assert_eq!(render("x^q x^r x^z"), "x^q xʳ xᶻ");
    }
}
