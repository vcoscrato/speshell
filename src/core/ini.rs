//! INI files: config.ini, the themes and the desktop's icon themes.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub line: usize,
    pub message: String,
}

impl Diagnostic {
    pub fn new(line: usize, message: impl Into<String>) -> Self {
        Self { line, message: message.into() }
    }

    pub fn text(&self) -> String {
        if self.line > 0 { format!("line {}: {}", self.line, self.message) } else { self.message.clone() }
    }
}

/// A text without the space about it, or the mark some editors put before one.
pub fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

enum Line<'a> {
    Blank,
    Section(Result<&'a str, &'static str>),
    Entry(Result<(&'a str, &'a str), &'static str>),
}

fn parse_line(source: &str) -> Line<'_> {
    let line = trim(source);
    if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
        return Line::Blank;
    }
    if line.starts_with('[') {
        let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')).filter(|n| !n.is_empty() && !n.contains(']')).map(trim) else {
            return Line::Section(Err("Malformed section header."));
        };
        return Line::Section(if name.is_empty() { Err("Section names must not be empty.") } else { Ok(name) });
    }
    let Some((key, value)) = source.split_once('=') else {
        return Line::Entry(Err("Expected 'key = value'."));
    };
    let key = trim(key);
    Line::Entry(if key.is_empty() { Err("Property names must not be empty.") } else { Ok((key, trim(value))) })
}

pub(super) struct Entry {
    pub key: String,
    pub value: String,
    pub line: usize,
    /// For its reader to tell the settings it knows.
    pub used: bool,
}

pub(super) struct Section {
    pub name: String,
    pub line: usize,
    pub entries: Vec<Entry>,
    /// As `Entry::used`.
    pub read: bool,
}

pub struct Ini {
    pub(super) sections: Vec<Section>,
    pub(super) errors: Vec<Diagnostic>,
}

impl Ini {
    pub fn read(text: &str) -> Self {
        let mut doc = Self { sections: Vec::new(), errors: Vec::new() };
        enum Current {
            None,
            Section(usize),
            Skipped,
        }
        let mut current = Current::None;
        for (i, source) in text.strip_prefix('\u{feff}').unwrap_or(text).split('\n').enumerate() {
            let source = source.strip_suffix('\r').unwrap_or(source);
            let number = i + 1;
            match parse_line(source) {
                Line::Blank => {}
                Line::Section(Err(msg)) => {
                    doc.errors.push(Diagnostic::new(number, msg));
                    current = Current::None;
                }
                Line::Section(Ok(name)) => {
                    if let Some(first) = doc.sections.iter().find(|s| s.name == name) {
                        doc.errors.push(Diagnostic::new(number, format!("[{name}] is there already, on line {}.", first.line)));
                        current = Current::Skipped;
                    } else {
                        doc.sections.push(Section { name: name.to_string(), line: number, entries: Vec::new(), read: false });
                        current = Current::Section(doc.sections.len() - 1);
                    }
                }
                Line::Entry(entry) => {
                    let section = match current {
                        Current::Skipped => continue,
                        Current::None => {
                            doc.errors.push(Diagnostic::new(number, "Properties must appear inside a section."));
                            continue;
                        }
                        Current::Section(index) => &mut doc.sections[index],
                    };
                    match entry {
                        Err(msg) => doc.errors.push(Diagnostic::new(number, msg)),
                        Ok((key, value)) => {
                            if let Some(first) = section.entries.iter().find(|e| e.key == key) {
                                doc.errors.push(Diagnostic::new(number, format!("'{key}' is set already, on line {}.", first.line)));
                            } else {
                                section.entries.push(Entry { key: key.to_string(), value: value.to_string(), line: number, used: false });
                            }
                        }
                    }
                }
            }
        }
        doc
    }

    pub fn errors(&self) -> Vec<String> {
        self.errors.iter().map(Diagnostic::text).collect()
    }

    pub fn section(&self, name: &str) -> impl Iterator<Item = (&str, &str, usize)> {
        self.sections.iter().find(|s| s.name == name).into_iter().flat_map(|s| &s.entries).map(|e| (e.key.as_str(), e.value.as_str(), e.line))
    }

    pub fn value(&self, section: &str, key: &str) -> &str {
        self.section(section).find(|e| e.0 == key).map_or("", |e| e.1)
    }
}

/// `text` with a property set, the rest of it as it was.
pub fn set(text: &str, section_name: &str, key_name: &str, new_value: &str) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<&str> = text.lines().collect();
    if text.ends_with('\n') {
        lines.push("");
    }
    let mut section_start: Option<usize> = None;
    let mut section_end = lines.len();
    for (i, line) in lines.iter().enumerate() {
        if let Line::Section(Ok(name)) = parse_line(line) {
            if section_start.is_some() {
                section_end = i;
                break;
            }
            if name == section_name {
                section_start = Some(i);
            }
        }
    }
    let clean_val: String = new_value.replace(['\r', '\n'], " ");
    let clean_val = clean_val.trim();
    let replacement = if clean_val.is_empty() { format!("{key_name} =") } else { format!("{key_name} = {clean_val}") };
    if let Some(start) = section_start {
        for entry in &mut lines[start + 1..section_end] {
            if matches!(parse_line(entry), Line::Entry(Ok((k, _))) if k == key_name) {
                *entry = &replacement;
                return lines.join(newline);
            }
        }
        let mut insert_at = section_end;
        while insert_at > start + 1 && trim(lines[insert_at - 1]).is_empty() {
            insert_at -= 1;
        }
        lines.insert(insert_at, &replacement);
        return lines.join(newline);
    }
    if lines.last().is_some_and(|l| !trim(l).is_empty()) {
        lines.push("");
    }
    let header = format!("[{section_name}]");
    lines.push(&header);
    lines.push(&replacement);
    if text.ends_with('\n') {
        lines.push("");
    }
    lines.join(newline)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_replaces_existing_key() {
        let ini = "# comment\n[Power]\nmode = balanced\nsaverOnBattery = true\n";
        let out = set(ini, "Power", "mode", "saver");
        assert_eq!(out, "# comment\n[Power]\nmode = saver\nsaverOnBattery = true\n");
    }

    #[test]
    fn set_inserts_into_existing_section_before_blank_lines() {
        let ini = "[Power]\nsaverOnBattery = true\n\n[Bar]\nheight = 32\n";
        let out = set(ini, "Power", "mode", "maximum");
        assert_eq!(out, "[Power]\nsaverOnBattery = true\nmode = maximum\n\n[Bar]\nheight = 32\n");
    }

    #[test]
    fn set_appends_missing_section() {
        let ini = "[Bar]\nheight = 32";
        let out = set(ini, "Power", "mode", "saver");
        assert_eq!(out, "[Bar]\nheight = 32\n\n[Power]\nmode = saver");
    }
}
