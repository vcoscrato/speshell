//! What finds a result in the launcher, and which one comes first.

use serde_json::{Map, Value, json};
use std::{collections::HashMap, path::PathBuf};

use super::search::ResultRow;
use crate::LauncherScope as Scope;
use crate::core::{apps::App, files, paths};

pub(super) fn lower(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

pub(super) fn words(text: &str) -> Vec<String> {
    lower(text).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

fn initials(name: &str) -> String {
    let mut spaced = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if prev_lower && c.is_uppercase() {
            spaced.push(' ');
        }
        prev_lower = c.is_lowercase();
        spaced.push(c);
    }
    words(&spaced).iter().filter_map(|w| w.chars().next()).collect()
}

fn subsequence_spread(text: &str, word: &str) -> Option<i32> {
    let mut chars = text.chars();
    let mut needle = word.chars();
    let first = needle.next()?;
    chars.find(|&c| c == first)?;
    needle.try_fold(0, |gaps, ch| Some(gaps + chars.position(|c| c == ch)? as i32))
}

fn word_starts(text: &str) -> impl Iterator<Item = usize> {
    let mut inside = false;
    text.char_indices().filter_map(move |(at, c)| (!std::mem::replace(&mut inside, c.is_alphanumeric()) && inside).then_some(at))
}

/// Whether each of the words begins one in `text`, which is `lower`.
pub(super) fn begins_each(text: &str, words: &[String]) -> bool {
    words.iter().all(|word| word_starts(text).any(|start| text[start..].starts_with(word.as_str())))
}

fn find(hay: &str, needle: &str) -> Option<usize> {
    hay.find(needle).map(|b| hay[..b].chars().count())
}

/// The words of an app or of another result, as a search compares them.
#[derive(Clone)]
pub(super) struct Terms {
    name: String,
    generic: String,
    initials: String,
    search: String,
}

impl Terms {
    fn new(name: &str, generic: &str, search: &str) -> Self {
        Self { name: lower(name), generic: lower(generic), initials: initials(name), search: lower(search) }
    }

    pub fn of(app: &App) -> Self {
        Self::new(&app.name, &app.generic, &app.searchable)
    }

    /// How far these words are from it, -1 if they aren't in it. A `loose` one may have letters missing.
    fn score(&self, words: &[String], loose: bool) -> i32 {
        if words.is_empty() {
            return 1000;
        }
        let mut total = 0;
        for word in words {
            let len = word.chars().count();
            let s = if self.name == *word {
                0
            } else if self.name.starts_with(word.as_str()) {
                5 + self.name.chars().count() as i32
            } else if let Some(i) = find(&self.name, word) {
                30 + i as i32
            } else if len >= 2 && self.initials.starts_with(word.as_str()) {
                60 + self.initials.chars().count() as i32
            } else if let Some(i) = find(&self.generic, word) {
                80 + i as i32
            } else if let Some(i) = find(&self.search, word) {
                140 + i as i32
            } else if loose
                && len >= 3
                && let Some(spread) = subsequence_spread(&self.name, word)
            {
                400 + spread
            } else {
                return -1;
            };
            total += s;
        }
        total
    }
}

/// A result besides the apps: its section and row, and what finds and ranks it.
pub(super) struct Extra {
    pub scope: Scope,
    pub row: ResultRow,
    id: String,
    bonus: f64,
    terms: Terms,
    found: Found,
}

/// What it takes to find something.
#[derive(Clone, Copy)]
pub(super) enum Found {
    Easily,
    /// After the apps and windows that match as well, and never by a letter or two or with some missing: an Enter
    /// too soon isn't to put the computer to sleep.
    Asked,
    /// After all that is found by its name or a keyword, by the words that begin in it. Nearly any letters are
    /// somewhere in a long text.
    Written,
}

/// The least letters that find what the shell does or what someone wrote.
pub(super) const ENOUGH: usize = 3;

pub(super) fn letters(words: &[String]) -> usize {
    words.iter().map(|w| w.chars().count()).sum()
}

impl Extra {
    pub fn new(scope: Scope, row: ResultRow, id: String, title: &str, detail: &str, keywords: &str, bonus: f64) -> Self {
        let searchable = format!("{title} {detail} {keywords}");
        Self { scope, row, id, bonus, terms: Terms::new(title, detail, &searchable), found: Found::Easily }
    }

    pub fn when(self, found: Found) -> Self {
        Self { found, ..self }
    }

    fn score(&self, words: &[String]) -> i32 {
        match self.found {
            Found::Easily => self.terms.score(words, true),
            _ if letters(words) < ENOUGH => -1,
            Found::Asked => match self.terms.score(words, false) {
                -1 => -1,
                score => score + 20,
            },
            Found::Written if begins_each(&self.terms.search, words) => 300,
            Found::Written => -1,
        }
    }

    /// Whether its text holds every word, as a search through content wants.
    pub fn contains(&self, words: &[String]) -> bool {
        words.iter().all(|w| self.terms.search.contains(w.as_str()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    App(usize),
    Extra(usize),
}

fn usage_path() -> PathBuf {
    paths::data_dir().join("launcher-usage.json")
}

pub(super) fn usage() -> HashMap<String, f64> {
    let saved: Map<String, Value> = files::read_json(&usage_path()).unwrap_or_default();
    saved.into_iter().map(|(k, v)| (k, v["count"].as_f64().unwrap_or(0.0).max(0.0))).collect()
}

pub(super) fn record_launch(app_id: &str) -> HashMap<String, f64> {
    let mut map = usage();
    if app_id.is_empty() {
        return map;
    }
    *map.entry(app_id.to_string()).or_insert(0.0) += 1.0;
    let saved: Map<String, Value> = map.iter().map(|(k, &v)| (k.clone(), json!({ "count": v as u64 }))).collect();
    files::save_json(&usage_path(), &saved);
    map
}

/// The apps, each with its terms, and the other results in sections that `include` lets in, the best first.
pub(super) fn search_with_extras(
    apps: &[App],
    terms: &[Terms],
    extras: &[Extra],
    query: &str,
    usage: &HashMap<String, f64>,
    limit: usize,
    include: impl Fn(Scope) -> bool,
) -> Vec<Hit> {
    let words = words(query);
    let cap = if words.is_empty() { 320.0 } else { 25.0 };
    let mut matches: Vec<(f64, f64, i32, Hit)> = Vec::new();
    let mut push = |id: &str, score: i32, bonus: f64, hit: Hit| {
        if score < 0 {
            return;
        }
        let launches = usage.get(id).copied().unwrap_or(0.0);
        let boost = if launches > 0.0 { ((launches + 1.0).ln() * 90.0).min(cap) } else { 0.0 };
        matches.push((score as f64 - boost - bonus, launches, score, hit));
    };
    for (i, (app, terms)) in apps.iter().zip(terms).enumerate() {
        push(&app.id, terms.score(&words, true), 0.0, Hit::App(i));
    }
    for (i, extra) in extras.iter().enumerate() {
        if include(extra.scope) {
            push(&extra.id, extra.score(&words), extra.bonus, Hit::Extra(i));
        }
    }
    let name_of = |hit: Hit| match hit {
        Hit::App(i) => terms[i].name.as_str(),
        Hit::Extra(i) => extras[i].terms.name.as_str(),
    };
    matches.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.total_cmp(&a.1)).then(a.2.cmp(&b.2)).then_with(|| name_of(a.3).cmp(name_of(b.3))));
    matches.into_iter().take(limit).map(|m| m.3).collect()
}

#[cfg(test)]
mod tests {
    use super::super::search::{Action, row};
    use super::*;

    #[test]
    fn search_preserves_unicode_and_ranks_matching_results() {
        let entries = ["Café", "東京"].map(|name| {
            let row = row(name, "", "", Action::NewTimer);
            Extra::new(Scope::Tools, row, name.into(), name, "", "", 0.0)
        });
        let search = |query| search_with_extras(&[], &[], &entries, query, &HashMap::new(), 10, |_| true);
        assert_eq!(search("cafe"), [Hit::Extra(0)]);
        assert_eq!(search("東京"), [Hit::Extra(1)]);
        assert!(search("京都").is_empty());
        assert_eq!(subsequence_spread("visual studio", "vsd"), Some(8));
        assert_eq!(subsequence_spread("editor", "tex"), None);
    }
}
