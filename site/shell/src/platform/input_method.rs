//! The page's text fields, which the shell writes into.
pub fn supported() -> bool {
    true
}

pub fn on_field(ready: impl FnOnce(bool) + 'static) {
    ready(true);
}

pub fn insert(text: &str) {
    super::host().paste(text);
}

pub fn release() {}
