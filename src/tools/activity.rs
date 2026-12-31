//! The chips beside the clock: a tool at work, or a screen shared with an app, and for how long.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, SystemTime},
};

use slint::{Model, ModelRc, VecModel};

use super::{Mode, Tool, dictation, pipewire, recorder::Take, run};
use crate::clock::timers::format_clock;
use crate::core::{apps, windows};
use crate::{ActivityChipData, ActivityKind, Tone};

#[derive(Default)]
struct State {
    /// While a screen is shared: the apps watching it as PipeWire names them, and as people do.
    sharing: Option<(Vec<String>, String)>,
    /// The chips shown, each with when it appeared, and the ticker that counts their time.
    chips: Vec<(SystemTime, ActivityChipData)>,
    /// Those put away until they end, where there is no bar.
    put_away: Vec<ActivityKind>,
    ticker: slint::Timer,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static CHIPS: Rc<VecModel<ActivityChipData>> = Rc::new(VecModel::default());
    static LASTING: Rc<VecModel<ActivityChipData>> = Rc::new(VecModel::default());
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with_borrow_mut(f)
}

/// Shows a chip beside the clock for each tool at work, timed from when it appeared.
pub(super) fn publish() {
    let now = SystemTime::now();
    let sharing = with(|s| s.sharing.as_ref().map(|(_, names)| names.clone()));
    let chip = |kind, label: &str, icon: &str, tone, busy, about: &[&str]| ActivityChipData {
        kind,
        label: label.into(),
        icon: icon.into(),
        tone,
        busy,
        tooltip: [label].iter().chain(about).filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ").into(),
        ..Default::default()
    };
    let mut chips = Vec::new();
    if let Some(started) = Take::Recording.since() {
        chips.push((started, chip(ActivityKind::Recording, "Recording", "record", Tone::Error, false, &["Click to stop and save"])));
    }
    if let Some(started) = Take::Clips.since() {
        chips.push((
            started,
            chip(ActivityKind::Clips, "Clips", "video", Tone::Neutral, false, &["Click to save the last 30 seconds, right-click to turn off"]),
        ));
    }
    if let Some(names) = sharing {
        chips.push((now, chip(ActivityKind::Sharing, "Sharing", "screen-share", Tone::Warning, false, &[&names])));
    }
    if let Some(d) = dictation::status() {
        let hint = if d.next.is_empty() { String::new() } else { format!("Click to {}, right-click to discard", d.next.to_lowercase()) };
        chips.push((now, chip(ActivityKind::Dictation, "Dictation", d.icon, Tone::Neutral, d.busy, &[d.doing, &hint])));
    }
    let changed = with(|s| {
        s.put_away.retain(|kind| chips.iter().any(|(_, c)| c.kind == *kind));
        for (started, chip) in &mut chips {
            if let Some((was, _)) = s.chips.iter().find(|(_, c)| c.kind == chip.kind) {
                *started = *was;
            }
        }
        s.chips != chips && {
            s.chips = chips;
            true
        }
    });
    if changed {
        tick();
    }
}

/// Counts each chip's time, once a second while any shows.
fn tick() {
    let now = SystemTime::now();
    let rows = with(|s| {
        if s.chips.is_empty() {
            s.ticker.stop();
        } else if !s.ticker.running() {
            s.ticker.start(slint::TimerMode::Repeated, Duration::from_secs(1), tick);
        }
        let elapsed = |started: &SystemTime| format_clock(now.duration_since(*started).map_or(0, |d| d.as_secs())).into();
        s.chips.iter().map(|(started, chip)| ActivityChipData { elapsed: elapsed(started), ..chip.clone() }).collect::<Vec<_>>()
    });
    if CHIPS.with(|m| m.row_count()) > rows.len() {
        // It may name the one that goes.
        crate::bar::tooltip::hide();
    }
    let lasting = with(|s| rows.iter().filter(|c| c.kind != ActivityKind::Dictation && !s.put_away.contains(&c.kind)).cloned().collect());
    LASTING.with(|m| crate::components::sync_rows(m, lasting));
    CHIPS.with(|m| crate::components::sync_rows(m, rows));
}

/// Has what is under way show in the dashboard alone.
pub fn put_away() {
    with(|s| s.put_away = s.chips.iter().map(|(_, chip)| chip.kind).collect());
    tick();
}

/// A click on a chip does what the tool's key does; a right click discards a dictation or turns clips off.
fn clicked(kind: ActivityKind, right: bool) {
    let _ = match (kind, right) {
        (ActivityKind::Recording, false) => run(Tool::Record, Mode::Stop, false),
        (ActivityKind::Clips, false) => run(Tool::Clip, Mode::Usual, false),
        (ActivityKind::Clips, true) => run(Tool::Clip, Mode::Stop, false),
        (ActivityKind::Dictation, false) => run(Tool::Dictate, Mode::Usual, false),
        (ActivityKind::Dictation, true) => run(Tool::Dictate, Mode::Cancel, false),
        (ActivityKind::Recording, true) | (ActivityKind::Sharing, _) => Ok(()),
    };
}

/// The apps watching a screen or window shared through the portal, None while none is shared.
/// A share is a video source of its own, where a camera's belongs to a device.
fn screen_watchers(graph: &pipewire::Graph) -> Option<Vec<String>> {
    let shares: Vec<u32> = graph
        .iter()
        .filter(|(_, g)| g.kind == "Node" && g.get("media.class") == Some("Video/Source") && g.get("device.id").is_none())
        .map(|(&id, _)| id)
        .collect();
    if shares.is_empty() {
        return None;
    }
    let object = |g: &pipewire::Global, key| graph.get(&g.id(key)?);
    let mut watchers: Vec<String> = graph
        .values()
        .filter(|g| g.kind == "Link" && g.id("link.output.node").is_some_and(|id| shares.contains(&id)))
        .filter_map(|link| object(link, "link.input.node"))
        .filter_map(|node| node.get("application.name").or_else(|| object(node, "client.id")?.get("application.name")))
        .map(String::from)
        .collect();
    watchers.sort();
    watchers.dedup();
    Some(watchers)
}

pub(super) fn follow_shares() {
    pipewire::follow(|graph| {
        let watchers = screen_watchers(graph);
        if with(|s| s.sharing.as_ref().map(|(raw, _)| raw) == watchers.as_ref()) {
            return;
        }
        with(|s| s.sharing = watchers.clone().map(|raw| (raw, String::new())));
        publish();
        let Some(raw) = watchers.filter(|raw| !raw.is_empty()) else { return };
        let _ = slint::spawn_local(async move {
            let apps = apps::current().await;
            let mut names: Vec<&str> = raw.iter().map(|app| apps::match_entry(&apps, app).map_or(app.as_str(), |i| &apps[i].name)).collect();
            names.sort_unstable();
            names.dedup();
            let named = with(|s| s.sharing.as_mut().filter(|(watching, _)| *watching == raw).map(|(_, shown)| *shown = names.join(", ")));
            if named.is_some() {
                publish();
            }
        });
    });
}

pub(super) fn start() {
    let (chips, lasting) = (CHIPS.with(Rc::clone), LASTING.with(Rc::clone));
    windows::publish("activity", move |w| {
        crate::slint_set!(
            w.global::<crate::Activity>(),
            set_chips => ModelRc::from(chips.clone()), set_lasting => ModelRc::from(lasting.clone()), on_act => clicked,
        );
    });
}
