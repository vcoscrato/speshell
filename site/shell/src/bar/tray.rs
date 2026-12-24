//! The page's apps keep nothing in the tray.
use crate::core::compositor::Window;
use crate::launcher::apps::App;

pub async fn is_hidden_app(_: &App) -> bool {
    false
}

pub fn hidden_apps(_: &[App], _: &[Window]) -> Vec<usize> {
    Vec::new()
}

pub fn start() {}
