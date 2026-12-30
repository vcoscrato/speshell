//! Gemini hears nobody here: a page has no microphone to give it, and no key of anyone's.
use std::cell::RefCell;

use async_channel::Receiver;

use crate::core::settings::Tools;

pub(super) async fn transcribe(_: &RefCell<Vec<u8>>, _: &Receiver<()>, _: &Tools) -> Result<String, String> {
    Err("This page can’t reach Gemini. Clear dictationApiKey to dictate.".into())
}
