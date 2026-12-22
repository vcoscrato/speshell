//! Markdown and lightweight TeX as rows for the preview.
//!
//! pulldown-cmark finds the structure. Each row then gets a small Markdown template of its own
//! for Slint's styled text, where the note's words are only ever arguments: Slint inserts those
//! as they are, so nothing written in a note can be read as markup.

use i_slint_core::styled_text::parse_markdown;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, TextMergeWithOffset};
use slint::StyledText;

use super::tex;
use crate::{NoteBlock, NoteKind};

/// Stands for the next argument in a template of Slint's.
const ARG: char = '\u{e541}';

/// The characters of a bare URL that Markdown would take for emphasis, and the Unicode
/// noncharacters that replace them while it parses.
const MASKED: [(char, char); 3] = [('_', '\u{fdd0}'), ('*', '\u{fdd1}'), ('~', '\u{fdd2}')];

fn is_http(url: &str) -> bool {
    url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).is_some_and(|rest| !rest.is_empty())
}

/// The first bare URL in `text`. Balanced parentheses belong to it, as in `/wiki/Foo_(bar)`,
/// and the punctuation of the sentence around it does not.
fn find_url(text: &str) -> Option<std::ops::Range<usize>> {
    let bytes = text.as_bytes();
    text.match_indices("http").find_map(|(start, _)| {
        if start > 0 && tex::is_word(bytes[start - 1]) {
            return None;
        }
        let mut depth = 0usize;
        let rest = &text[start..];
        let end = rest.find(|c: char| {
            match c {
                '(' => depth += 1,
                ')' if depth > 0 => depth -= 1,
                _ => return c.is_whitespace() || matches!(c, '<' | '>' | ')' | '[' | ']'),
            }
            false
        });
        let url = rest[..end.unwrap_or(rest.len())].trim_end_matches(['.', ',', ';', ':']);
        is_http(url).then(|| start..start + url.len())
    })
}

fn mask_urls(mut source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    while let Some(url) = find_url(source) {
        // Markers at its end more likely close the emphasis around it.
        let end = url.start + source[url.clone()].trim_end_matches(['_', '*', '~', '.', ',', ';', ':']).len();
        out.push_str(&source[..url.start]);
        out.extend(source[url.start..end].chars().map(|c| MASKED.iter().find(|m| m.0 == c).map_or(c, |m| m.1)));
        source = &source[end..];
    }
    out + source
}

fn unmask(text: &str) -> String {
    text.chars().map(|c| MASKED.iter().find(|m| m.1 == c).map_or(c, |m| m.0)).collect()
}

/// How an open inline element ends.
enum Close {
    /// Leaves no trace: a link that can't be opened, or bold inside bold.
    Nothing,
    Mark(&'static str),
    /// Markers that were not meant as emphasis.
    Literal(&'static str),
    Link(String),
}

#[derive(Default)]
struct Preview {
    blocks: Vec<NoteBlock>,
    /// The template of the row under way, and what goes into it.
    template: String,
    args: Vec<StyledText>,
    open: Vec<Close>,
    linked: bool,
    /// The marker of a list item whose first row is still to come.
    marker: String,
    lists: i32,
    quotes: i32,
}

impl Preview {
    fn arg(&mut self, text: &str) {
        self.template.push(ARG);
        self.args.push(StyledText::from_plain_text(&unmask(text)));
    }

    /// Whether a marker opens or closes emphasis depends on its neighbours. Empty arguments on
    /// both sides count as letters, so it always does what it was written for.
    ///
    /// Slint ends a link at the first marker inside it, so a link stops before each marker and
    /// goes on after it.
    fn mark(&mut self, mark: &str) {
        let link = self.open.iter().find_map(|c| if let Close::Link(url) = c { Some(url.clone()) } else { None });
        if let Some(url) = &link {
            self.end_link(url);
        }
        self.arg("");
        self.template.push_str(mark);
        self.arg("");
        if link.is_some() {
            self.template.push('[');
        }
    }

    fn end_link(&mut self, url: &str) {
        self.template.push_str("](");
        self.arg(url);
        self.template.push(')');
    }

    fn within(&self, mark: &str) -> bool {
        self.open.iter().any(|c| matches!(c, Close::Mark(m) if *m == mark))
    }

    fn within_link(&self) -> bool {
        self.open.iter().any(|c| matches!(c, Close::Link(_)))
    }

    fn open(&mut self, close: Close) {
        match &close {
            Close::Nothing => {}
            Close::Mark(mark) => self.mark(mark),
            Close::Literal(text) => self.arg(text),
            Close::Link(_) => {
                self.linked = true;
                self.template.push('[');
            }
        }
        self.open.push(close);
    }

    fn close(&mut self) {
        match self.open.pop() {
            None | Some(Close::Nothing) => {}
            Some(Close::Mark(mark)) => self.mark(mark),
            Some(Close::Literal(text)) => self.arg(text),
            Some(Close::Link(url)) => self.end_link(&url),
        }
    }

    fn open_emphasis(&mut self, mark: &'static str, at: &str, before: &str) {
        let inner = at.trim_matches(['*', '_']);
        // 2*3 + 4*5 is arithmetic and __init__ a name.
        let digits = before.ends_with(|c: char| c.is_ascii_digit()) && inner.starts_with(|c: char| c.is_ascii_digit());
        let name = at.starts_with("__") && mark == "**" && !inner.contains(char::is_whitespace);
        self.open(if name {
            Close::Literal("__")
        } else if digits {
            Close::Literal(mark)
        } else if self.within(mark) {
            Close::Nothing
        } else {
            Close::Mark(mark)
        });
    }

    fn open_link(&mut self, url: &str) {
        self.open(if is_http(url) && !self.within_link() { Close::Link(url.into()) } else { Close::Nothing });
    }

    fn text(&mut self, mut text: &str) {
        while let Some(url) = find_url(text) {
            self.arg(&tex::render(&text[..url.start]));
            self.open_link(&text[url.clone()]);
            self.arg(&text[url.clone()]);
            self.close();
            text = &text[url.end..];
        }
        self.arg(&tex::render(text));
    }

    fn line_break(&mut self) {
        if !self.template.is_empty() {
            self.template.push_str("\\\n");
        }
    }

    fn push(&mut self, kind: NoteKind, level: i32, text: StyledText) {
        let marker = std::mem::take(&mut self.marker);
        self.blocks.push(NoteBlock {
            kind,
            level,
            // A row without a marker lines up with the text of the item it continues.
            indent: self.lists - i32::from(!marker.is_empty()),
            marker: marker.into(),
            quoted: self.quotes > 0,
            linked: std::mem::take(&mut self.linked),
            text,
        });
    }

    fn finish_row(&mut self, kind: NoteKind, level: i32) {
        if !self.template.is_empty() {
            let text = parse_markdown(&std::mem::take(&mut self.template), &std::mem::take(&mut self.args));
            self.push(kind, level, text);
        }
    }

    /// Ends the text before a block inside the same list item.
    fn finish_text(&mut self) {
        self.finish_row(NoteKind::Paragraph, 0);
    }

    fn finish_item(&mut self) {
        self.finish_text();
        if !self.marker.is_empty() {
            self.push(NoteKind::Paragraph, 0, StyledText::default());
        }
    }

    fn parse(&mut self, source: &str, reindented: bool) {
        let source = &mask_urls(source);
        let mut code: Option<String> = None;
        let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
        for (event, range) in TextMergeWithOffset::new(Parser::new_ext(source, options).into_offset_iter()) {
            let at = &source[range.clone()];
            match event {
                Event::Text(text) => match &mut code {
                    Some(code) => code.push_str(&text),
                    None => self.text(&text),
                },
                Event::Code(text) => {
                    self.template.push('`');
                    self.arg(&text);
                    self.template.push('`');
                }
                Event::InlineHtml(tag) => self.text(&tag),
                Event::Html(line) => {
                    self.line_break();
                    self.text(line.trim());
                }
                Event::SoftBreak | Event::HardBreak => self.line_break(),
                Event::Rule => {
                    self.finish_text();
                    self.push(NoteKind::Rule, 0, StyledText::default());
                }
                Event::TaskListMarker(done) => self.marker = if done { "☑" } else { "☐" }.into(),

                Event::Start(Tag::Emphasis) => self.open_emphasis("*", at, &source[..range.start]),
                Event::Start(Tag::Strong) => self.open_emphasis("**", at, &source[..range.start]),
                Event::Start(Tag::Strikethrough) => self.open(if self.within("~~") { Close::Nothing } else { Close::Mark("~~") }),
                Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => self.open_link(&dest_url),
                Event::End(TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link | TagEnd::Image) => self.close(),

                Event::Start(Tag::Heading { .. }) => {
                    self.finish_text();
                    if !is_underlined(at) {
                        self.open(Close::Mark("**"));
                    }
                }
                // Dashes right below a paragraph are a line here, as they are everywhere else.
                Event::End(TagEnd::Heading(_)) if is_underlined(at) => {
                    self.finish_text();
                    self.push(NoteKind::Rule, 0, StyledText::default());
                }
                Event::End(TagEnd::Heading(level)) => {
                    self.close();
                    self.finish_row(NoteKind::Heading, level as i32);
                }
                Event::Start(Tag::List(_)) => {
                    self.finish_item();
                    self.lists += 1;
                }
                Event::End(TagEnd::List(_)) => self.lists -= 1,
                Event::Start(Tag::Item) => {
                    // A numbered item keeps the number it was written with.
                    let digits = at.bytes().take_while(u8::is_ascii_digit).count();
                    self.marker = if digits > 0 { at[..=digits].into() } else { "•".into() };
                }
                Event::End(TagEnd::Item) => self.finish_item(),
                Event::Start(Tag::BlockQuote(_)) => {
                    self.finish_text();
                    self.quotes += 1;
                }
                Event::End(TagEnd::BlockQuote(_)) => self.quotes -= 1,
                Event::Start(Tag::CodeBlock(_)) => {
                    self.finish_text();
                    code = Some(String::new());
                }
                Event::End(TagEnd::CodeBlock) => {
                    let code = code.take().unwrap_or_default();
                    // Indented lines are indented text in a note. Only a fence makes them code.
                    if at.starts_with(['`', '~']) {
                        self.push(NoteKind::Code, 0, StyledText::from_plain_text(&unmask(code.trim_end_matches('\n'))));
                    } else if reindented {
                        for line in code.lines() {
                            self.line_break();
                            self.text(line);
                        }
                        self.finish_text();
                    } else {
                        self.parse(&code.lines().map(str::trim).collect::<Vec<_>>().join("\n"), true);
                    }
                }
                Event::End(TagEnd::Paragraph | TagEnd::HtmlBlock) => self.finish_text(),
                _ => {}
            }
        }
    }
}

/// Whether a heading is a paragraph with dashes below it, rather than `# Title` or `Title\n===`.
fn is_underlined(heading: &str) -> bool {
    let heading = heading.trim_end();
    heading.contains('\n') && heading.ends_with('-')
}

pub(super) fn render_blocks(source: &str) -> Vec<NoteBlock> {
    let mut preview = Preview::default();
    preview.parse(source, false);
    preview.blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    use i_slint_core::styled_text::get_raw_text;

    /// Every row as its kind, marker and visible text.
    fn rows(source: &str) -> Vec<(NoteKind, String, String)> {
        render_blocks(source).into_iter().map(|b| (b.kind, b.marker.into(), get_raw_text(&b.text).into_owned())).collect()
    }

    fn texts(source: &str) -> Vec<String> {
        rows(source).into_iter().map(|(_, _, text)| text).collect()
    }

    /// Checks a row against the same text as Slint reads it from trusted Markdown.
    fn assert_styled(source: &str, expected: &str) {
        assert_eq!(render_blocks(source)[0].text, StyledText::from_markdown(expected).unwrap(), "{source}");
    }

    #[test]
    fn reads_every_kind_of_block() {
        use NoteKind::{Code, Heading, Paragraph, Rule};
        let source = "# Title\n\n- [x] Done\n- [ ] Todo\n  1) one\n  7) two\n\n> Quote \\approx 3\n\n```\nx_1 = \\alpha\n```\ntext\n---\nmore";
        let expected = [
            (Heading, "", "Title"),
            (Paragraph, "☑", "Done"),
            (Paragraph, "☐", "Todo"),
            (Paragraph, "1)", "one"),
            (Paragraph, "7)", "two"),
            (Paragraph, "", "Quote ≈ 3"),
            (Code, "", "x_1 = \\alpha"),
            (Paragraph, "", "text"),
            (Rule, "", ""),
            (Paragraph, "", "more"),
        ];
        assert_eq!(rows(source), expected.map(|(kind, marker, text)| (kind, marker.into(), text.into())));
        let blocks = render_blocks(source);
        assert_eq!(blocks.iter().map(|b| b.indent).collect::<Vec<_>>(), [0, 0, 0, 1, 1, 0, 0, 0, 0, 0]);
        assert!(blocks[5].quoted && !blocks[6].quoted);
    }

    #[test]
    fn styles_stay_inside_the_sentence() {
        assert_styled("use **`foo`** (**bar**) *a **b** c* ~~d~~", "use **`foo`** (**bar**) *a **b** c* ~~d~~");
        assert_styled("[docs `x`](https://x.org/a_(b)) here", "[docs `x`](https://x.org/a_(b)) here");
        let mixed = format!("{:?}", render_blocks("[a **b** c](https://x.org)")[0].text);
        for link in [r#"(0..2, "https://x.org")"#, r#"(2..3, "https://x.org")"#, r#"(3..5, "https://x.org")"#] {
            assert!(mixed.contains(link), "{mixed}");
        }
        assert_styled("# A **b** `c`", "**A b `c`**");
    }

    #[test]
    fn arithmetic_and_names_are_not_emphasis() {
        assert_eq!(texts("2*3 + 4*5, 2**3 + 4**5, __init__ and *em*"), ["2*3 + 4*5, 2**3 + 4**5, __init__ and em"]);
        assert_eq!(texts("`a_1 \\pi` and a_1 \\pi"), ["a_1 \\pi and a₁ π"]);
    }

    #[test]
    fn only_web_links_open() {
        let linked = |source: &str| render_blocks(source)[0].linked;
        assert!(linked("<https://x.org>") && linked("(see https://x.org).") && linked("![alt](https://x.org)"));
        assert!(!linked("[a](file:///etc/passwd) [b](javascript:x) https:// `https://x.org`"));
        assert_styled("at https://x.org/__a__/b_1_(c)*d, ok", r"at [https://x.org/\_\_a\_\_/b\_1\_(c)\*d](https://x.org/__a__/b_1_(c)*d), ok");
        assert_styled("**https://x.org/日本語**", "**[https://x.org/日本語](https://x.org/日本語)**");
    }

    #[test]
    fn a_note_cannot_inject_markup() {
        for text in ["<u>a</u> <font color=\"red\">b", "\\*a\\* \\[b\\](c)", "&lt;u&gt;", "a \u{e541} b", "<div>\n<u>x"] {
            let text = &render_blocks(text)[0].text;
            assert!(!format!("{text:?}").contains("FormattedSpan"), "{text:?}");
        }
        assert_eq!(texts("<u>a</u> \\<b \u{e541}"), ["<u>a</u> <b \u{e541}"]);
    }

    #[test]
    fn indented_text_is_not_code() {
        assert_eq!(rows("Tasks\n\n    - **a**\n    - b")[1], (NoteKind::Paragraph, "•".into(), "a".into()));
        assert_eq!(texts("````\n```\n    inner\n```\n````"), ["```\n    inner\n```"]);
    }
}
