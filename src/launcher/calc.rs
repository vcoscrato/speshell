//! Expression calculator for the launcher.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CalcResult {
    NotCandidate,
    Ok { expression: String, result: String },
    Err { expression: String, error: String },
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Ident(String),
    Op(char),
    End,
}

const KEYWORDS: &[&str] = &["floor", "round", "sqrt", "ceil", "abs", "sin", "cos", "tan", "log", "min", "max", "ln", "pi", "e"];

fn tokenize(src: &str) -> Result<Vec<Token>, String> {
    let (mut tokens, b, mut i) = (Vec::new(), src.as_bytes(), 0);
    while i < b.len() {
        if tokens.len() >= 512 {
            return Err("Expression is too long.".into());
        }
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b[i].is_ascii_digit() || (b[i] == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let start = i;
            i += b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
            if b.get(i) == Some(&b'.') {
                i += 1 + b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
            }
            if matches!(b.get(i), Some(b'e' | b'E')) {
                let mut e = i + 1 + usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
                let d0 = e;
                e += b[e..].iter().take_while(|c| c.is_ascii_digit()).count();
                if e > d0 {
                    i = e;
                }
            }
            let num: f64 = src[start..i].parse().map_err(|_| format!("Invalid number '{}'.", &src[start..i]))?;
            tokens.push(Token::Number(num));
            continue;
        }
        if b[i].is_ascii_alphabetic() {
            let start = i;
            i += 1 + b[i + 1..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'_').count();
            tokens.push(Token::Ident(src[start..i].to_ascii_lowercase()));
            continue;
        }
        if "+-*/%^(),".contains(b[i] as char) {
            tokens.push(Token::Op(b[i] as char));
            i += 1;
            continue;
        }
        let ch = src[i..].chars().next().unwrap_or('?');
        return Err(format!("Unexpected character '{ch}'."));
    }
    tokens.push(Token::End);
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    index: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        self.tokens.get(self.index).unwrap_or(&Token::End)
    }
    fn take_op(&mut self, op: char) -> bool {
        if *self.peek() == Token::Op(op) {
            self.index += 1;
            true
        } else {
            false
        }
    }
    fn expect_op(&mut self, op: char, label: &str) -> Result<(), String> {
        if self.take_op(op) { Ok(()) } else { Err(format!("Expected {label}.")) }
    }

    fn expr(&mut self) -> Result<f64, String> {
        let mut v = self.term()?;
        loop {
            if self.take_op('+') {
                v += self.term()?;
            } else if self.take_op('-') {
                v -= self.term()?;
            } else {
                return Ok(v);
            }
        }
    }

    fn term(&mut self) -> Result<f64, String> {
        let mut v = self.unary()?;
        loop {
            if self.take_op('*') {
                v *= self.unary()?;
            } else if self.take_op('/') {
                let d = self.unary()?;
                if d == 0.0 {
                    return Err("Division by zero.".into());
                }
                v /= d;
            } else if self.take_op('%') {
                let m = self.unary()?;
                if m == 0.0 {
                    return Err("Modulo by zero.".into());
                }
                v %= m;
            } else {
                return Ok(v);
            }
        }
    }

    fn unary(&mut self) -> Result<f64, String> {
        if self.take_op('+') {
            self.unary()
        } else if self.take_op('-') {
            Ok(-self.unary()?)
        } else {
            self.power()
        }
    }

    fn power(&mut self) -> Result<f64, String> {
        let base = self.primary()?;
        if self.take_op('^') { Ok(base.powf(self.unary()?)) } else { Ok(base) }
    }

    fn primary(&mut self) -> Result<f64, String> {
        if let Token::Number(n) = *self.peek() {
            self.index += 1;
            return Ok(n);
        }
        if self.take_op('(') {
            let v = self.expr()?;
            self.expect_op(')', "')'")?;
            return Ok(v);
        }
        if let Token::Ident(name) = self.peek().clone() {
            self.index += 1;
            if name == "pi" {
                return Ok(std::f64::consts::PI);
            }
            if name == "e" {
                return Ok(std::f64::consts::E);
            }
            self.expect_op('(', &format!("'(' after {name}"))?;
            let mut args = Vec::new();
            if *self.peek() != Token::Op(')') {
                args.push(self.expr()?);
                while self.take_op(',') {
                    args.push(self.expr()?);
                }
            }
            self.expect_op(')', "')'")?;
            return apply_fn(&name, &args);
        }
        Err("Expected a number, constant, function, or parenthesized expression.".into())
    }
}

fn snap_trig(v: f64) -> f64 {
    if v.abs() < 1e-15 { 0.0 } else { v }
}

fn apply_fn(name: &str, args: &[f64]) -> Result<f64, String> {
    match (name, args) {
        ("sqrt", [x]) => Ok(x.sqrt()),
        ("abs", [x]) => Ok(x.abs()),
        ("round", [x]) => Ok(x.round()),
        ("floor", [x]) => Ok(x.floor()),
        ("ceil", [x]) => Ok(x.ceil()),
        ("sin", [x]) => Ok(snap_trig(x.sin())),
        ("cos", [x]) => Ok(snap_trig(x.cos())),
        ("tan", [x]) => Ok(snap_trig(x.tan())),
        ("log", [x]) => Ok(x.log10()),
        ("ln", [x]) => Ok(x.ln()),
        ("min", [a, rest @ ..]) => Ok(rest.iter().copied().fold(*a, f64::min)),
        ("max", [a, rest @ ..]) => Ok(rest.iter().copied().fold(*a, f64::max)),
        _ => Err(format!("Unknown function or wrong argument count: {name}.")),
    }
}

fn format_num(v: f64) -> String {
    // Keep every digit of an exact integer before rounding fractional results for display.
    if v.fract() == 0.0 && v.abs() <= (1u64 << f64::MANTISSA_DIGITS) as f64 {
        return (v as i64).to_string();
    }
    let sci = format!("{v:.11e}");
    let r: f64 = sci.parse().unwrap_or(v);
    if r.abs() >= 1e-6 && r.abs() < 1e21 {
        return format!("{r}");
    }
    sci.split_once('e')
        .map_or_else(|| format!("{r}"), |(m, e)| format!("{}e{}{e}", m.trim_end_matches('0').trim_end_matches('.'), if e.starts_with('-') { "" } else { "+" }))
}

fn candidate_tokens(raw: &str) -> Option<Result<Vec<Token>, String>> {
    if let Some(rest) = raw.strip_prefix('=') {
        let expr = rest.trim();
        return Some(if expr.is_empty() { Err("Enter an expression after '='.".into()) } else { tokenize(expr) });
    }
    if !raw.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    let tokens = tokenize(raw).ok()?;
    let mut has_op = false;
    for t in &tokens {
        match t {
            Token::Number(_) | Token::End | Token::Op(',') => {}
            Token::Op(_) => has_op = true,
            Token::Ident(id) if KEYWORDS.contains(&id.as_str()) => {}
            Token::Ident(_) => return None,
        }
    }
    has_op.then_some(Ok(tokens))
}

pub fn evaluate(query: &str) -> CalcResult {
    let raw = query.trim();
    let Some(tokenized) = candidate_tokens(raw) else {
        return CalcResult::NotCandidate;
    };
    let expr = raw.strip_prefix('=').map_or(raw, str::trim);
    let res = tokenized.and_then(|tokens| {
        let mut p = Parser { tokens, index: 0 };
        let v = p.expr()?;
        if *p.peek() != Token::End {
            return Err("Expected the end of the expression.".into());
        }
        if !v.is_finite() {
            return Err("The expression has no finite result.".into());
        }
        Ok(v)
    });
    match res {
        Ok(v) => CalcResult::Ok { expression: expr.into(), result: format_num(v) },
        Err(error) => CalcResult::Err { expression: expr.into(), error },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(q: &str) -> String {
        match evaluate(q) {
            CalcResult::Ok { result, .. } => result,
            other => panic!("expected Ok for {q:?}, got {other:?}"),
        }
    }

    #[test]
    fn candidate_detection() {
        assert_eq!(evaluate("firefox"), CalcResult::NotCandidate);
        assert_eq!(evaluate("2024"), CalcResult::NotCandidate);
        assert_eq!(evaluate("3d"), CalcResult::NotCandidate);
        assert_eq!(evaluate("2e3"), CalcResult::NotCandidate);
        assert_eq!(evaluate("1sine2 + 1"), CalcResult::NotCandidate);
        assert_eq!(ok("=2024"), "2024");
        assert_eq!(ok("= pi"), "3.14159265359");
        assert!(matches!(evaluate("="), CalcResult::Err { .. }));
        assert_eq!(ok("sqrt(9)"), "3");
    }

    #[test]
    fn precedence_associativity_and_functions() {
        assert_eq!(ok("2 + 3 * 4"), "14");
        assert_eq!(ok("(2 + 3) * 4"), "20");
        assert_eq!(ok("-2^2"), "-4");
        assert_eq!(ok("(-2)^2"), "4");
        assert_eq!(ok("2^3^2"), "512");
        assert_eq!(ok("2^-3"), "0.125");
        assert_eq!(ok("10 % 3"), "1");
        assert_eq!(ok("0.1 + 0.2"), "0.3");
        assert_eq!(ok("2^40"), "1099511627776");
        assert_eq!(ok("-(2^53 - 1)"), "-9007199254740991");
        assert_eq!(evaluate("sin(pi)"), CalcResult::NotCandidate);
        assert_eq!(ok("=sin(pi)"), "0");
        assert_eq!(ok("=cos(pi / 2)"), "0");
        assert_eq!(ok("=1e-15 * 2"), "2e-15");
        assert_eq!(ok("cos(0) + abs(-4) + floor(2.9) + ceil(2.1) + round(2.5)"), "13");
        assert_eq!(ok("round(-2.5)"), "-3");
        assert_eq!(ok("log(1000) + ln(e^2)"), "5");
        assert_eq!(ok("min(4, 2, 9) + max(1, 7, 3)"), "9");
        assert_eq!(ok("1e-7 * 2"), "2e-7");
    }

    #[test]
    fn errors_reported_cleanly() {
        assert!(matches!(evaluate("1 / 0"), CalcResult::Err { error, .. } if error.contains("Division")));
        assert!(matches!(evaluate("5 % 0"), CalcResult::Err { error, .. } if error.contains("Modulo")));
        assert!(matches!(evaluate("=foo(1)"), CalcResult::Err { error, .. } if error.contains("Unknown function")));
        assert!(matches!(evaluate("=min()"), CalcResult::Err { error, .. } if error.contains("Unknown function")));
        assert!(matches!(evaluate("sqrt(-1)"), CalcResult::Err { error, .. } if error.contains("finite")));
        assert!(matches!(evaluate("=1 + @"), CalcResult::Err { error, .. } if error.contains("Unexpected")));
        assert!(matches!(evaluate("(1 + 2"), CalcResult::Err { error, .. } if error.contains("')'")));
        assert_eq!(evaluate("1 2"), CalcResult::NotCandidate);
        assert!(matches!(evaluate("=1 2"), CalcResult::Err { error, .. } if error.contains("end")));
    }

    #[test]
    fn long_pastes_are_rejected_before_recursive_parsing() {
        assert!(matches!(evaluate(&format!("={}1", "-".repeat(5000))), CalcResult::Err { .. }));
    }
}
