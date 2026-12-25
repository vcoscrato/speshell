//! The page's text fields, which the shell writes into.
use crate::core::compositor;

pub fn supported() -> bool {
    true
}

pub fn on_field(ready: impl FnOnce(bool) + 'static) {
    ready(true);
}

pub fn insert(text: &str) {
    super::host().paste(&compositor::focused_output(), text);
}

pub fn release() {}
