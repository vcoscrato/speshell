//! Clamshell manager: turns the laptop's internal display off while the lid is closed and
//! an external display is on, restoring it when the lid opens or the last external leaves.

use std::{cell::RefCell, path::PathBuf};

use serde_json::Value;

use crate::core::{Coalesce, compositor, files, paths};
use crate::display::monitors::{self, Monitor};

fn parked_path() -> PathBuf {
    paths::data_dir().join("lid.json")
}

/// The laptop's display as it was when the lid closed, to turn back on.
#[derive(Clone)]
struct Parked {
    monitor: Monitor,
    /// The user turned it on again behind the closed lid.
    kept_on: bool,
}

thread_local! {
    static PARKED: RefCell<Option<Option<Parked>>> = const { RefCell::new(None) };
    static COALESCE: Coalesce = Coalesce::default();
}

fn parked() -> Option<Parked> {
    let read = || {
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(parked_path()).ok()?).ok()?;
        Some(Parked { monitor: Monitor::from_json(&saved)?, kept_on: saved["keptOn"] == true })
    };
    PARKED.with_borrow_mut(|p| p.get_or_insert_with(read).clone())
}

fn park(parked: Option<Parked>) {
    let path = parked_path();
    let saved = parked.as_ref().map_or(Value::Null, |p| {
        let mut saved = p.monitor.to_json();
        saved["keptOn"] = p.kept_on.into();
        saved
    });
    if let Err(e) = files::write_atomic(&path, saved.to_string()) {
        eprintln!("speshell: {}: {e}", path.display());
    }
    PARKED.set(Some(parked));
}

/// The user keeps the displays as they are `now`. The laptop's, turned on behind the closed lid, stays on until the lid opens.
pub fn arranged(was: &[Monitor], now: &[Monitor]) {
    if super::session::lid_closed() != Some(true) {
        return;
    }
    let internal = |monitors: &[Monitor]| monitors.iter().find(|m| m.on && m.internal()).cloned();
    match (parked(), internal(now)) {
        (Some(parked), None) if parked.kept_on => park(Some(Parked { kept_on: false, ..parked })),
        (parked, Some(monitor)) if parked.is_some() || internal(was).is_none() => park(Some(Parked { monitor, kept_on: true })),
        _ => {}
    }
}

pub fn describe() -> String {
    let parked = parked().map_or("none".into(), |p| if p.kept_on { format!("{} (kept on)", p.monitor.name) } else { p.monitor.name });
    format!("lid_closed={:?}, parked={parked}", super::session::lid_closed())
}

pub fn follow() {
    if !compositor::available() || !super::battery::available() || super::session::lid_closed().is_none() || monitors::holds_lid() {
        return;
    }
    COALESCE.with(|c| c.run(sync_lid));
    monitors::refresh_soon();
}

async fn sync_lid() {
    if monitors::holds_lid() {
        return;
    }
    let Some(monitors) = monitors::read().await.filter(|m| !m.is_empty()) else { return };
    if monitors::holds_lid() {
        return;
    }
    let parked = parked();
    let internal = monitors.iter().find(|m| m.on && m.internal());
    let others_on = monitors.iter().any(|m| m.on && !m.internal());
    let closed = super::session::lid_closed() == Some(true);
    if closed && let Some(kept) = parked.as_ref().filter(|p| p.kept_on) {
        if internal.is_none() {
            apply_one(kept.monitor.clone()).await;
        }
    } else if closed && others_on {
        let Some(internal) = internal else { return };
        // It is on though parked when the compositor read its config again: what was parked stays.
        if apply_one(internal.off()).await && parked.is_none() {
            park(Some(Parked { monitor: internal.clone(), kept_on: false }));
        }
    } else if let Some(parked) = parked
        && (internal.is_some() || apply_one(parked.monitor).await)
    {
        park(None);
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
    compositor::on_reloaded(follow);
}
