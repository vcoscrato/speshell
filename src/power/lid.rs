//! Clamshell manager: turns the laptop's internal display off while the lid is closed and
//! an external display is on, restoring it when the lid opens or the last external leaves.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
};

use serde_json::Value;

use crate::core::{Coalesce, compositor, files, paths};
use crate::display::monitors::{self, Monitor};

fn parked_path() -> PathBuf {
    paths::data_dir().join("lid.json")
}

fn park(monitor: Option<Monitor>) {
    let path = parked_path();
    let text = monitor.as_ref().map_or_else(|| "null".to_string(), |m| m.to_json().to_string());
    if let Err(e) = files::write_atomic(&path, text) {
        eprintln!("speshell: {}: {e}", path.display());
    }
    PARKED.with(|p| *p.borrow_mut() = Some(monitor));
}

thread_local! {
    static PARKED: RefCell<Option<Option<Monitor>>> = const { RefCell::new(None) };
    /// The displays are as the compositor's config has them, so the internal one is on though it was parked.
    static RESET: Cell<bool> = const { Cell::new(true) };
    static COALESCE: Coalesce = Coalesce::default();
}

pub fn describe() -> String {
    let parked = PARKED.with(|p| p.borrow().clone().flatten().map(|m| m.name));
    format!("lid_closed={:?}, parked={}", super::session::lid_closed(), parked.as_deref().unwrap_or("none"))
}

pub fn follow() {
    if !compositor::available() || !super::battery::available() || super::session::lid_closed().is_none() || monitors::holds_lid() {
        return;
    }
    COALESCE.with(|c| c.run(sync_lid));
    monitors::refresh_soon();
}

/// The user arranged the displays, which the lid leaves so until it moves or the config is read again.
pub fn arranged() {
    RESET.set(false);
    follow();
}

async fn sync_lid() {
    if monitors::holds_lid() {
        return;
    }
    let Some(monitors) = monitors::read().await.filter(|m| !m.is_empty()) else { return };
    if monitors::holds_lid() {
        return;
    }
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
        (parked, Some(internal)) if closed && others_on && (parked.is_none() || RESET.get()) => {
            // Before, so that a reload during it counts for the next pass.
            RESET.set(false);
            if !apply_one(internal.off()).await {
                RESET.set(true);
            } else if parked.is_none() {
                park(Some(internal.clone()));
            }
        }
        (Some(parked), None) if !closed || !others_on => {
            if apply_one(parked).await {
                park(None);
            }
        }
        (Some(_), Some(_)) if !closed || !others_on => park(None),
        _ => {}
    }
}

async fn apply_one(monitor: Monitor) -> bool {
    match monitors::apply(&[monitor]).await {
        Ok(()) => true,
        Err(e) => {
            eprintln!("speshell: lid: {e}");
            false
        }
    }
}

pub fn start() {
    compositor::on_outputs_changed(follow);
    compositor::on_reloaded(|| {
        RESET.set(true);
        follow();
    });
}
