//! What a prompt takes and shows: answers kept in memory the shell zeroes, and PAM's
//! prompts and messages as the screen shows them.

use std::ptr;

/// A password, or another answer, in memory the shell zeroes when it lets go of it. The text
/// field it was typed in is Slint's, which frees its copy without zeroing it.
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn new(text: &str) -> Secret {
        let mut bytes = Vec::with_capacity(text.len());
        bytes.extend_from_slice(text.as_bytes());
        Secret(bytes)
    }

    /// Takes bytes to zero when they go, as a message holding a password.
    pub fn from_bytes(bytes: Vec<u8>) -> Secret {
        Secret(bytes)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        for b in self.0.iter_mut() {
            // SAFETY: a valid, aligned byte of our own buffer; volatile so it isn't elided.
            unsafe { ptr::write_volatile(b, 0) };
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

/// A question as the field's placeholder shows it: "Password: " reads "Password".
pub fn clean_prompt(prompt: &str) -> String {
    prompt.trim().trim_end_matches(':').trim().to_string()
}

/// What PAM or the shell says under the field.
#[derive(Default)]
pub struct Told {
    pub text: String,
    pub is_error: bool,
}

impl Told {
    pub fn error(text: impl Into<String>) -> Told {
        Told { text: text.into(), is_error: true }
    }

    /// Adds what PAM said as a line of its own under what it said before.
    pub fn add(&mut self, text: &str, error: bool) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if !self.text.is_empty() {
            self.text.push('\n');
        }
        self.text.push_str(text);
        self.is_error |= error;
    }
}
