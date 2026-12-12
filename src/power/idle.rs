//! What idling does, by `[Idle]`: dim, lock, turn the displays off (under Hyprland) and
//! sleep (while no media plays), each over an ext-idle-notify-v1 watch, so input undoes it.
//! Idling runs on battery only; Keep awake, an idle inhibitor for this session, holds it off.

use std::cell::RefCell;

use crate::audio::media;
use crate::core::{hyprland, settings, windows};
use crate::platform::{self, IdleWatchId};

#[derive(Clone, Copy, Debug)]
enum Stage {
    Dim,
    Lock,
    ScreenOff,
    Sleep,
}

const STAGES: [Stage; 4] = [Stage::Dim, Stage::Lock, Stage::ScreenOff, Stage::Sleep];

#[derive(Default)]
struct State {
    keep_awake: bool,
    screen_off: bool,
    /// Each stage's watch while it runs, with its timeout in ms.
    watches: [Option<(u32, IdleWatchId)>; 4],
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn keep_awake() -> bool {
    STATE.with(|s| s.borrow().keep_awake)
}

pub fn set_keep_awake(on: bool) {
    STATE.with(|s| s.borrow_mut().keep_awake = on);
    platform::set_idle_inhibited(on);
    sync();
    windows::publish("power.awake", move |w| w.global::<crate::Power>().set_keep_awake(on));
}

pub fn describe() -> String {
    STATE.with(|s| {
        let s = s.borrow();
        let watches: Vec<String> = STAGES.iter().zip(&s.watches).filter_map(|(stage, w)| w.map(|(ms, _)| format!("{stage:?} {ms}ms"))).collect();
        format!(
            "notify={}, inhibit={}, keep_awake={}, inhibited={}, inhibitor={}, screen_off={}, watches=[{}]",
            platform::idle_notify_supported(),
            platform::idle_inhibit_supported(),
            s.keep_awake,
            platform::idle_inhibited(),
            platform::idle_inhibitor_active(),
            s.screen_off,
            watches.join(", ")
        )
    })
}

/// Watches each stage `[Idle]` sets while idling runs; a watch whose timeout stays the same
/// keeps running.
pub fn sync() {
    let idle = settings::get().idle.clone();
    let idling = super::battery::on_battery() && !keep_awake();
    let minutes =
        [idle.dim_after, idle.lock_after, if hyprland::running() { idle.screen_off_after } else { 0.0 }, if media::playing() { 0.0 } else { idle.sleep_after }];
    for (i, stage) in STAGES.into_iter().enumerate() {
        let want = (idling && minutes[i] > 0.0).then(|| (minutes[i] * 60_000.0).clamp(1.0, u32::MAX as f64) as u32);
        let had = STATE.with(|s| s.borrow().watches[i]);
        if had.map(|(ms, _)| ms) == want {
            continue;
        }
        if let Some((_, id)) = had {
            platform::unwatch_idle(id);
            idled(stage, false);
        }
        let watch = want.and_then(|ms| Some((ms, platform::watch_idle(ms, move |idle| idled(stage, idle))?)));
        STATE.with(|s| s.borrow_mut().watches[i] = watch);
    }
}

fn idled(stage: Stage, idle: bool) {
    match stage {
        Stage::Dim => crate::display::backlight::dim(idle),
        Stage::Lock if idle => crate::lock::lock(),
        Stage::ScreenOff => set_screen_off(idle),
        Stage::Sleep if idle => {
            super::run("sleep");
        }
        _ => {}
    }
}

fn set_screen_off(off: bool) {
    if STATE.with(|s| std::mem::replace(&mut s.borrow_mut().screen_off, off)) == off || !hyprland::running() {
        return;
    }
    let action = if off { "off" } else { "on" };
    hyprland::dispatch_with_fallback(format!("hl.dsp.dpms({{ action = \"{action}\" }})"), format!("dpms {action}"));
}

/// The displays come back on before the system sleeps, so the lock can draw there.
pub fn about_to_sleep() {
    set_screen_off(false);
}

pub fn start() {
    sync();
    settings::on_change(|_| sync());
    media::on_playing_changed(|_| sync());
}
