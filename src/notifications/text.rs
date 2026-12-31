//! What a notification says, as its row and its toast show it.

use slint::SharedString;

/// The text on one line, with single spaces.
pub fn compact(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The text without the markup a notification may have in it.
pub(super) fn plain(text: &str) -> String {
    const TAGS: &[&str] = &["b", "i", "u", "s", "a", "img", "br", "p", "span", "tt", "big", "small", "sub", "sup", "em", "strong"];
    const ENTITIES: &[(&str, char)] = &[("&amp;", '&'), ("&lt;", '<'), ("&gt;", '>'), ("&quot;", '"'), ("&apos;", '\'')];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(['<', '&']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if rest.starts_with('<') {
            if let Some(end) = rest.find('>') {
                let tag = rest[1..end].trim_start_matches('/').split([' ', '/', '\t', '\n']).next().unwrap_or("").to_ascii_lowercase();
                if TAGS.contains(&tag.as_str()) {
                    if tag == "br" {
                        out.push('\n');
                    }
                    rest = &rest[end + 1..];
                    continue;
                }
            }
            out.push('<');
            rest = &rest[1..];
        } else if let Some((entity, c)) = ENTITIES.iter().find(|(e, _)| rest.starts_with(e)) {
            out.push(*c);
            rest = &rest[entity.len()..];
        } else if let Some(c) = rest
            .strip_prefix("&#")
            .and_then(|r| r.split_once(';'))
            .and_then(|(n, _)| n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok()))
            .and_then(char::from_u32)
        {
            out.push(c);
            rest = &rest[rest.find(';').unwrap_or(0) + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// What a notification's row and toast say.
#[derive(Clone)]
pub(super) struct Text {
    pub app: SharedString,
    pub summary: SharedString,
    pub body: SharedString,
    /// The one line under the summary while the row is closed.
    pub line: SharedString,
    /// Whether the app gave a summary; else another text stands in for it.
    pub titled: bool,
}

impl Text {
    pub fn new(app: &str, summary: &str, body: &str) -> Self {
        let (app, title, flat) = (compact(app), compact(summary), compact(body));
        let shown = [&title, &flat, &app].into_iter().find(|t| !t.is_empty()).map_or("Notification", String::as_str).into();
        let (body, line) = if title.is_empty() || flat.is_empty() || flat == title { ("", &app) } else { (body.trim(), &flat) };
        Self { summary: shown, body: body.into(), line: line.into(), titled: !title.is_empty(), app: app.as_str().into() }
    }
}
