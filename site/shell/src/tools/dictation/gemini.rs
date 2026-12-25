//! Gemini hears nobody here: a page has no microphone to give it, and no key of anyone's.
use std::cell::RefCell;

use async_channel::Receiver;

use super::audio::Audio;

pub(super) async fn transcribe(_: &RefCell<Audio>, _: &Receiver<()>, _: &str, _: &str) -> Result<String, String> {
    Err("This page can’t reach Gemini. Clear dictationApiKey to dictate.".into())
}
