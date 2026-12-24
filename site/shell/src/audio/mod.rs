//! A speaker and headphones, a microphone, and a player, with nothing behind them.
pub mod media;

use std::{cell::RefCell, rc::Rc};

use slint::{ModelRc, VecModel};

use crate::core::{ipc, settings, windows};
use crate::notifications::osd;
use crate::{AudioDevice, AudioEndpoint, AudioState};

struct End {
    key: &'static str,
    header: &'static str,
    icon: &'static str,
    /// Name, link and icon.
    devices: &'static [[&'static str; 3]],
    current: usize,
    /// Each device's own.
    volume: [i32; 2],
    muted: bool,
}

thread_local! {
    static ENDS: RefCell<[End; 2]> = const { RefCell::new([
        End {
            key: "output",
            header: "Speaker",
            icon: "audio-output",
            devices: &[["Speakers", "Built-in", "audio-output"], ["Headphones", "Bluetooth", "device-headphones"]],
            current: 0,
            volume: [48, 30],
            muted: false,
        },
        End {
            key: "input",
            header: "Microphone",
            icon: "audio-input",
            devices: &[["Microphone", "Built-in", "audio-input"], ["Headset", "Bluetooth", "device-headphones"]],
            current: 0,
            volume: [70, 60],
            muted: false,
        },
    ]) };
    static LISTS: [Rc<VecModel<AudioDevice>>; 2] = Default::default();
}

fn with<T>(output: bool, f: impl FnOnce(&mut End) -> T) -> T {
    ENDS.with_borrow_mut(|e| f(&mut e[usize::from(!output)]))
}

fn publish() {
    let [output, input] = [true, false].map(|output| {
        with(output, |e| {
            let rows = e.devices.iter().enumerate().map(|(i, [name, link, icon])| AudioDevice {
                name: (*name).into(),
                label: (*name).into(),
                detail: (*link).into(),
                icon: (*icon).into(),
                current: i == e.current,
            });
            LISTS.with(|l| crate::components::sync_rows(&l[usize::from(!output)], rows.collect()));
            let [name, link, _] = e.devices[e.current];
            AudioEndpoint { present: true, volume: e.volume[e.current] as f32, muted: e.muted, label: name.into(), detail: link.into() }
        })
    });
    let state = AudioState { available: true, step: step(), output, input };
    windows::publish("audio", move |w| w.global::<crate::Audio>().set_state(state.clone()));
}

fn step() -> i32 {
    settings::get().audio.scroll_step as i32
}

/// Sets the volume, or mutes and back.
fn change(output: bool, volume: Option<i32>) {
    with(output, |e| match volume {
        Some(v) => (e.volume[e.current], e.muted) = (v.clamp(0, 100), e.muted && v <= 0),
        None => e.muted = !e.muted,
    });
    publish();
}

fn volume(output: bool) -> i32 {
    with(output, |e| e.volume[e.current])
}

fn pick(output: bool, to: impl FnOnce(&End) -> Option<usize>) {
    with(output, |e| e.current = to(e).unwrap_or(e.current));
    publish();
}

fn command(output: bool, args: &str) -> Option<String> {
    match args.split_once(' ').unwrap_or((args, "")) {
        ("", _) => {}
        ("up", _) => change(output, Some(volume(output) + step())),
        ("down", _) => change(output, Some(volume(output) - step())),
        ("mute", _) => change(output, None),
        ("set", n) => change(output, Some(n.trim_end_matches('%').parse().ok()?)),
        _ => return None,
    }
    let (key, muted) = with(output, |e| (e.key, e.muted));
    if !args.is_empty() {
        osd::show_level(key);
    }
    Some(format!("{}%{}", volume(output), if muted { " muted" } else { "" }))
}

pub const VOLUME: ipc::Command = ipc::Command::new("volume", "[up | down | mute | set PERCENT]", |args| command(true, args));
pub const MIC: ipc::Command = ipc::Command::new("mic", "[up | down | mute | set PERCENT]", |args| command(false, args));

fn level(output: bool) -> osd::Level {
    with(output, |e| {
        let value = e.volume[e.current];
        let kind = match (e.muted, output, value) {
            (true, ..) => "-muted",
            (_, true, ..=35) => "-low",
            (_, true, _) => "-high",
            _ => "",
        };
        let text = if e.muted { "Muted".into() } else { format!("{value}%") };
        osd::Level { header: e.header.into(), icon: format!("{}{kind}", e.icon), value: value as f32, maximum: 100.0, text }
    })
}

pub fn start() {
    for output in [true, false] {
        osd::register_level(with(output, |e| e.key), move || Some(level(output)), move |v| change(output, Some(v.round() as i32)));
    }
    let [outputs, inputs] = LISTS.with(Clone::clone);
    windows::publish("audio.lists", move |w| {
        crate::slint_set!(w.global::<crate::Audio>(),
            set_outputs => ModelRc::from(outputs.clone()), set_inputs => ModelRc::from(inputs.clone()),
            on_set_volume => |o, v| change(o, Some(v.round() as i32)),
            on_toggle_mute => |o| change(o, None),
            on_step_volume => |o, d| change(o, Some(volume(o) + d.signum() * step())),
            on_pick => |o, name| pick(o, |e| e.devices.iter().position(|d| name == d[0])),
            on_cycle => |o| pick(o, |e| Some((e.current + 1) % e.devices.len())),
        );
    });
    for panel in ["audio", "microphone"] {
        crate::bar::panels::register(panel, |_| {});
    }
    settings::on_change(|_| publish());
    publish();
    media::start();
}
