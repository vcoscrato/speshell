//! The laptop's own display and its lid: with the lid closed and another display on, the
//! laptop's display turns off, and comes back as it was once the lid opens or the last other
//! display goes. How it was is kept in `<dataDir>/lid.json`, as Speshell keeps it, so a shell
//! started with it off still brings it back. Laptops under Hyprland only.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
};

use serde_json::Value;

use crate::core::{files, hyprland, paths};
use crate::display::monitors::{self, Monitor};

fn parked_path() -> PathBuf {
    paths::data_dir().join("lid.json")
}

/// Keeps how the laptop's display was, or that none is parked.
fn park(monitor: Option<Monitor>) {
    let path = parked_path();
    let text = monitor.as_ref().map_or_else(|| "null".to_string(), |m| m.to_json().to_string());
    if let Err(e) = files::write_atomic(&path, text) {
        eprintln!("speshell: {}: {e}", path.display());
    }
    PARKED.with(|p| *p.borrow_mut() = Some(monitor));
}

thread_local! {
    /// The laptop's display as it was before the lid turned it off; None until lid.json is read.
    static PARKED: RefCell<Option<Option<Monitor>>> = const { RefCell::new(None) };
    static DUE: Cell<bool> = const { Cell::new(false) };
    static RUNNING: Cell<bool> = const { Cell::new(false) };
}

pub fn describe() -> String {
    let parked = PARKED.with(|p| p.borrow().clone().flatten().map(|m| m.name));
    format!("lid_closed={:?}, parked={}", super::session::lid_closed(), parked.as_deref().unwrap_or("none"))
}

/// Turns the laptop's display off or brings it back, as the lid and the displays say now;
/// not while the Displays panel changes them, which calls again once done.
pub fn follow() {
    if !hyprland::running() || !super::battery::available() || super::session::lid_closed().is_none() || monitors::holds_lid() {
        return;
    }
    DUE.set(true);
    if RUNNING.replace(true) {
        return;
    }
    let _ = slint::spawn_local(async {
        while DUE.replace(false) {
            let Some(monitors) = monitors::read(&hyprland::json("monitors all").await).filter(|m| !m.is_empty()) else { continue };
            let parked = PARKED.with(|p| {
                p.borrow_mut()
                    .get_or_insert_with(|| {
                        std::fs::read_to_string(parked_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).and_then(|v: Value| Monitor::from_json(&v))
                    })
                    .clone()
            });
            let closed = super::session::lid_closed() == Some(true);
            let others_on = monitors.iter().any(|m| m.on && !m.internal());
            match (parked, monitors.iter().find(|m| m.on && m.internal())) {
                (None, Some(internal)) if closed && others_on => {
                    park(Some(internal.clone()));
                    set(internal.off()).await;
                }
                (Some(parked), _) if !closed || !others_on => {
                    park(None);
                    set(parked).await;
                }
                _ => {}
            }
        }
        RUNNING.set(false);
    });
}

async fn set(monitor: Monitor) {
    if let Err(e) = monitors::apply(&[monitor]).await {
        eprintln!("speshell: lid: {e}");
    }
}

pub fn start() {
    hyprland::on_monitors_changed(follow);
}
