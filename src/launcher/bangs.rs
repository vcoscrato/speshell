//! `!` commands, configured `[Launcher.Bangs]` shortcuts, and `?` web searches.

use crate::core::settings::Launcher as LauncherConfig;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandSpec {
    pub bang: &'static str,
    pub title: String,
    pub detail: String,
    pub icon: &'static str,
    pub keywords: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BangKind {
    Command(&'static str),
    Web(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BangItem {
    pub title: String,
    pub subtitle: String,
    pub symbol: &'static str,
    pub badge: &'static str,
    pub kind: BangKind,
    pub completion: Option<String>,
    pub complete_on_activate: bool,
}

pub fn encode_uri_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')') {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

pub fn url_from_template(template: &str, query: &str) -> String {
    template.replace("{query}", &encode_uri_component(query))
}

pub fn command_item(spec: &CommandSpec) -> BangItem {
    BangItem {
        title: spec.title.clone(),
        subtitle: format!("!{} · {}", spec.bang, spec.detail),
        symbol: spec.icon,
        badge: "ACTION",
        kind: BangKind::Command(spec.bang),
        completion: Some(format!("!{}", spec.bang)),
        complete_on_activate: false,
    }
}

fn web_item(title: String, subtitle: &str, url: String) -> BangItem {
    BangItem { title, subtitle: subtitle.into(), symbol: "web-search", badge: "WEB", kind: BangKind::Web(url), completion: None, complete_on_activate: false }
}

pub fn bang_results(query: &str, config: &LauncherConfig, commands: &[CommandSpec]) -> Vec<BangItem> {
    let raw = query.trim_start();
    let trimmed = raw.trim();
    let body = raw.strip_prefix('!').unwrap_or(raw);
    let space = body.find(char::is_whitespace);
    let alias = space.map_or(body, |i| &body[..i]).to_ascii_lowercase();
    let terms = space.map_or("", |i| body[i..].trim());

    if space.is_none() {
        let mut out: Vec<BangItem> = commands.iter().filter(|c| c.bang.starts_with(&alias)).map(command_item).collect();
        let mut bangs: Vec<(&str, &str)> = config.bangs.iter().map(|(k, v)| (k.as_str(), v.as_str())).filter(|(k, _)| k.starts_with(&alias)).collect();
        bangs.sort_by_key(|(k, _)| *k);
        for (name, url) in bangs {
            let mut item = web_item(format!("!{name}"), "Type a search for this site · Tab to complete", url_from_template(url, ""));
            item.completion = Some(format!("!{name} "));
            item.complete_on_activate = true;
            out.push(item);
        }
        if !out.is_empty() || alias.is_empty() {
            return out;
        }
    }
    if let Some(cmd) = commands.iter().find(|c| c.bang == alias) {
        return vec![command_item(cmd)];
    }
    if let Some((_, tpl)) = config.bangs.iter().find(|(k, _)| k == &alias) {
        let title = if terms.is_empty() { format!("Search !{alias}") } else { format!("Search !{alias} for “{terms}”") };
        return vec![web_item(title, "Your search shortcut", url_from_template(tpl, terms))];
    }
    vec![web_item(format!("Search “{trimmed}”"), "No shortcut by that name, so search the web for it", url_from_template(&config.search_url, trimmed))]
}

pub fn search_result(query: &str, config: &LauncherConfig) -> Vec<BangItem> {
    let terms = query.trim().strip_prefix('?').unwrap_or(query.trim()).trim();
    if terms.is_empty() {
        return Vec::new();
    }
    vec![web_item(format!("Search the web for “{terms}”"), "Open in your search engine", url_from_template(&config.search_url, terms))]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> LauncherConfig {
        LauncherConfig {
            width: 540,
            visible_rows: 5,
            search_url: "https://duckduckgo.com/?q={query}".into(),
            bangs: vec![
                ("yt".into(), "https://youtube.com/results?search_query={query}".into()),
                ("arch".into(), "https://wiki.archlinux.org/index.php?search={query}".into()),
            ],
        }
    }

    #[test]
    fn encodes_uri_and_resolves_bangs() {
        let cmds = vec![
            CommandSpec { bang: "theme", title: "Themes".into(), detail: "Pick a theme".into(), icon: "palette", keywords: "" },
            CommandSpec { bang: "apply", title: "Apply system".into(), detail: "Apply".into(), icon: "check", keywords: "" },
        ];
        assert_eq!(encode_uri_component("rust café & +"), "rust%20caf%C3%A9%20%26%20%2B");
        let all = bang_results("!", &cfg(), &cmds);
        assert_eq!(all.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), vec!["Themes", "Apply system", "!arch", "!yt"]);
        assert!(all[2].complete_on_activate && all[2].completion.as_deref() == Some("!arch "));
        let ready = bang_results("!arch ", &cfg(), &cmds);
        assert!(!ready[0].complete_on_activate && ready[0].title == "Search !arch");
        assert_eq!(bang_results("!yt lo fi", &cfg(), &cmds)[0].kind, BangKind::Web("https://youtube.com/results?search_query=lo%20fi".into()));
        assert_eq!(bang_results("!g rust", &cfg(), &cmds)[0].kind, BangKind::Web("https://duckduckgo.com/?q=!g%20rust".into()));
        assert!(search_result("?", &cfg()).is_empty());
        assert_eq!(search_result("?hello world", &cfg())[0].kind, BangKind::Web("https://duckduckgo.com/?q=hello%20world".into()));
    }
}
