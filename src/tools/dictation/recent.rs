//! The last dictations, for when one doesn't end up where it should. They stay until the session ends.

use std::{fs, path::PathBuf, time::SystemTime};

use serde::{Deserialize, Serialize};

use crate::core::{files, paths};

const KEPT: usize = 5;

#[derive(Serialize, Deserialize)]
pub struct Dictation {
    pub text: String,
    pub at: SystemTime,
}

fn path() -> PathBuf {
    paths::own_runtime_dir().join("dictations.json")
}

/// The words of a dictation under way, on file in case the shell goes down with them.
fn draft_path() -> PathBuf {
    paths::own_runtime_dir().join("dictation.txt")
}

/// The last dictations, newest first.
pub fn all() -> Vec<Dictation> {
    fs::read(path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

pub(super) fn draft(words: &str) {
    let _ = files::write_atomic(&draft_path(), words);
}

/// Keeps the words of a dictation that ended, in place of its draft.
pub(super) fn keep(words: String) {
    if !words.trim().is_empty() {
        let mut kept = all();
        kept.retain(|d| d.text != words);
        kept.insert(0, Dictation { text: words, at: SystemTime::now() });
        kept.truncate(KEPT);
        if let Ok(bytes) = serde_json::to_vec(&kept) {
            let _ = files::write_atomic(&path(), bytes);
        }
    }
    let _ = fs::remove_file(draft_path());
}

/// Keeps what a crash or a relaunch cut short.
pub(super) fn recover() {
    if let Ok(words) = fs::read_to_string(draft_path()) {
        keep(words);
    }
}
