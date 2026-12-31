//! Default speaker and microphone volume/mute and device switching over pipewire-pulse
//! (pulse.rs), driven by PulseAudio subscribe events.

use std::{cell::RefCell, ffi::CString, rc::Rc, time::Duration};

use pulseaudio::protocol::{self as pa, Command, SubscriptionEventFacility, TagStructRead};
use slint::{ModelRc, VecModel};

use super::{
    apps,
    pulse::{self, Conn},
};
use crate::bar::panels;
use crate::core::{Task, ipc, settings, watch, windows};
use crate::launcher::Ask;
use crate::notifications::osd;
use crate::{AudioDevice, AudioEndpoint, AudioKind as Kind, AudioState, PanelName};

impl Kind {
    const ALL: [Kind; 2] = [Kind::Output, Kind::Input];

    fn key(self) -> &'static str {
        if self == Kind::Output { "output" } else { "input" }
    }

    fn noun(self) -> &'static str {
        if self == Kind::Output { "speaker" } else { "microphone" }
    }

    /// The devices it switches between, and what they're called.
    fn settings(self, audio: &settings::Audio) -> (&[String], &[(String, String)]) {
        match self {
            Kind::Output => (&audio.quick_switch, &audio.device_names),
            Kind::Input => (&audio.input_quick_switch, &audio.input_device_names),
        }
    }
}

#[derive(Clone, PartialEq)]
struct Device {
    index: u32,
    name: String,
    description: String,
    volume: pa::ChannelVolume,
    muted: bool,
    shape: Shape,
}

const NORM: u64 = 0x10000;

/// What a device looks like in the list.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Plain,
    Headphones,
    Screen,
}

/// The loudest of its channels, as the level of them all.
fn loudest(volume: &pa::ChannelVolume) -> u64 {
    volume.channels().iter().map(|v| v.as_u32()).max().unwrap_or(0) as u64
}

pub(super) fn percent(volume: &pa::ChannelVolume) -> i32 {
    ((loudest(volume) * 100 + NORM / 2) / NORM).min(100) as i32
}

/// `volume` brought to `percent`, with the balance between its channels.
pub(super) fn at_percent(volume: &pa::ChannelVolume, percent: i32) -> pa::ChannelVolume {
    let target = percent.clamp(0, 100) as u64 * NORM / 100;
    let loudest = loudest(volume);
    let mut new = pa::ChannelVolume::empty();
    for channel in volume.channels() {
        let raw = (channel.as_u32() as u64 * target).checked_div(loudest).unwrap_or(target);
        new.push(pa::Volume::from_u32_clamped(raw as u32));
    }
    if volume.channels().is_empty() {
        new.push(pa::Volume::from_u32_clamped(target as u32));
    }
    new
}

impl Device {
    fn new(index: u32, name: &CString, description: &Option<CString>, volume: pa::ChannelVolume, muted: bool, props: &pa::Props) -> Self {
        let description = description.as_ref().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        let name = name.to_string_lossy().into_owned();
        let prop = |prop| props.get(prop).map(|v| String::from_utf8_lossy(v).trim_end_matches('\0').to_lowercase()).unwrap_or_default();
        let (form, bus, lower) = (prop(pa::Prop::DeviceFormFactor), prop(pa::Prop::DeviceBus), name.to_lowercase());
        let screen = lower.contains("hdmi") || lower.contains("displayport");
        let bluetooth = bus == "bluetooth" || lower.starts_with("bluez");
        let shape = if screen {
            Shape::Screen
        } else if ["headset", "headphone", "hands-free"].contains(&form.as_str())
            || (bluetooth && !["speaker", "portable", "hifi", "car"].contains(&form.as_str()))
        {
            Shape::Headphones
        } else {
            Shape::Plain
        };
        Device { index, name, description, volume, muted, shape }
    }

    fn icon(&self, kind: Kind) -> &'static str {
        match (self.shape, kind) {
            (Shape::Headphones, _) => "device-headphones",
            (Shape::Screen, _) => "display",
            (Shape::Plain, Kind::Output) => "device-speaker",
            (Shape::Plain, Kind::Input) => "audio-input",
        }
    }

    fn percent(&self) -> i32 {
        percent(&self.volume)
    }

    fn candidates(&self) -> impl Iterator<Item = &str> {
        let description = (self.description != self.name).then_some(self.description.as_str());
        std::iter::once(self.name.as_str()).chain(description).filter(|n| !n.is_empty())
    }

    fn raw_label(&self) -> &str {
        [&self.description, &self.name].into_iter().find(|s| !s.is_empty()).map_or("Unknown", String::as_str)
    }

    fn label(&self, names: &[(String, String)]) -> String {
        self.candidates().find_map(|c| names.iter().find(|(k, _)| k == c).map(|(_, v)| v.clone())).unwrap_or_else(|| self.raw_label().to_string())
    }
}

#[derive(Default)]
enum Phase {
    Connecting,
    Ready(Rc<Conn>),
    #[default]
    Gone,
}

const SERVER: u8 = 1;
const SINKS: u8 = 2;
const SOURCES: u8 = 4;
const STREAMS: u8 = 8;
/// How many times to retry a sound server that doesn't answer, waiting twice as long each time.
const RETRIES: u32 = 3;

/// The speakers, or the microphones.
#[derive(Default)]
struct End {
    devices: Vec<Device>,
    default: String,
    /// The default device the OSD last heard of, and its volume then.
    seen: String,
    percent: i32,
    /// Those on offer, for the panel.
    list: Rc<VecModel<AudioDevice>>,
}

#[derive(Default)]
struct Sound {
    phase: Phase,
    /// By `Kind`.
    ends: [End; 2],
    due: u8,
    reading: bool,
    retry: slint::Timer,
    /// On the server's socket; None without its directory.
    watch: Option<Task>,
    failures: u32,
}

thread_local! {
    static SOUND: RefCell<Sound> = RefCell::default();
}

fn with<T>(f: impl FnOnce(&mut Sound) -> T) -> T {
    SOUND.with_borrow_mut(f)
}

fn conn() -> Option<Rc<Conn>> {
    with(|s| match &s.phase {
        Phase::Ready(conn) => Some(conn.clone()),
        _ => None,
    })
}

impl End {
    fn current(&self) -> Option<&Device> {
        self.devices.iter().find(|d| d.name == self.default)
    }

    /// The devices to switch between: those `quick` names, in its order, and the default one.
    fn offered(&self, quick: &[String]) -> Vec<&Device> {
        let mut list: Vec<(usize, &Device)> = self
            .devices
            .iter()
            .filter_map(|d| {
                if quick.is_empty() {
                    return Some((0, d));
                }
                let names: Vec<String> = d.candidates().map(str::to_lowercase).collect();
                let at = quick.iter().position(|needle| names.iter().any(|n| n.contains(&needle.to_lowercase())));
                at.or((d.name == self.default).then_some(usize::MAX)).map(|at| (at, d))
            })
            .collect();
        list.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.raw_label().to_lowercase().cmp(&b.1.raw_label().to_lowercase())));
        list.into_iter().map(|(_, d)| d).collect()
    }

    fn endpoint(&self, kind: Kind, names: &[(String, String)]) -> AudioEndpoint {
        match self.current() {
            Some(d) => AudioEndpoint {
                present: true,
                volume: d.percent() as f32,
                muted: d.muted,
                label: d.label(names).into(),
                icon: icon(kind, d.percent(), d.muted).into(),
            },
            None => AudioEndpoint { icon: icon(kind, 0, false).into(), ..Default::default() },
        }
    }
}

fn icon(kind: Kind, percent: i32, muted: bool) -> &'static str {
    match (kind, muted) {
        (Kind::Output, true) => "audio-output-muted",
        (Kind::Output, false) if percent <= 35 => "audio-output-low",
        (Kind::Output, false) => "audio-output-high",
        (Kind::Input, true) => "audio-input-muted",
        (Kind::Input, false) => "audio-input",
    }
}

impl Sound {
    fn end(&mut self, kind: Kind) -> &mut End {
        &mut self.ends[kind as usize]
    }

    /// Notes what `kind` reads now via `osd::changed`; silences device switches and initial reads.
    /// The volume before, if the OSD is to show the change.
    fn observe(&mut self, kind: Kind) -> Option<f32> {
        let end = self.end(kind);
        let percent = end.current().map_or(0, Device::percent);
        let before = std::mem::replace(&mut end.percent, percent);
        let (device, reads) = match end.current() {
            Some(d) => (d.name.clone(), Some((if kind == Kind::Output { percent } else { 0 }, d.muted))),
            None => (String::new(), None),
        };
        let key = kind.key();
        if end.seen != device {
            end.seen = device;
            osd::quiet(key);
            osd::changed(key, None);
        }
        osd::changed(key, reads).then_some(before as f32)
    }
}

fn osd_level(kind: Kind) -> Option<osd::Level> {
    let (percent, muted) = level(kind)?;
    let header = if kind == Kind::Output { "Speaker" } else { "Microphone" };
    Some(osd::Level { header, icon: icon(kind, percent, muted), value: percent as f32, maximum: 100.0, muted, text: format!("{percent}%") })
}

fn publish() {
    let audio = settings::get().audio.clone();
    let (state, outside) = with(|s| {
        let [output, input] = Kind::ALL.map(|kind| {
            let (quick, names) = kind.settings(&audio);
            let end = s.end(kind);
            let rows: Vec<AudioDevice> = end
                .offered(quick)
                .into_iter()
                .map(|d| AudioDevice { name: d.name.as_str().into(), label: d.label(names).into(), icon: d.icon(kind).into(), current: d.name == end.default })
                .collect();
            crate::components::sync_rows(&end.list, rows);
            end.endpoint(kind, names)
        });
        let state = AudioState { available: matches!(s.phase, Phase::Ready(_)), step: audio.scroll_step as i32, output, input };
        let outside = Kind::ALL.map(|kind| (kind, s.observe(kind)));
        (state, outside)
    });
    windows::publish("audio", move |w| w.global::<crate::Audio>().set_state(state.clone()));
    for (kind, before) in outside {
        if before.is_some() {
            osd::show_level(kind.key(), before);
        }
    }
}

/// What the server answers, or None once it is said why it didn't.
async fn ask_for<T: TagStructRead>(what: &str, conn: &Rc<Conn>, command: Command) -> Option<T> {
    conn.request(command).await.inspect_err(|e| eprintln!("speshell: sound: {what}: {e}")).ok()
}

fn fetch(what: u8) {
    let start = with(|s| {
        s.due |= what;
        !std::mem::replace(&mut s.reading, true)
    });
    if !start {
        return;
    }
    let _ = slint::spawn_local(async {
        loop {
            let what = with(|s| std::mem::take(&mut s.due));
            let Some(conn) = conn().filter(|_| what != 0) else { break };
            if what & SERVER != 0
                && let Some(info) = ask_for::<pa::ServerInfo>("server info", &conn, Command::GetServerInfo).await
            {
                let name = |n: Option<CString>| n.map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                with(|s| {
                    s.end(Kind::Output).default = name(info.default_sink_name);
                    s.end(Kind::Input).default = name(info.default_source_name);
                });
            }
            if what & SINKS != 0
                && let Some(sinks) = ask_for::<pa::SinkInfoList>("sinks", &conn, Command::GetSinkInfoList).await
            {
                let outputs = sinks.iter().map(|s| Device::new(s.index, &s.name, &s.description, s.cvolume, s.muted, &s.props)).collect();
                with(|s| s.end(Kind::Output).devices = outputs);
            }
            if what & SOURCES != 0
                && let Some(sources) = ask_for::<pa::SourceInfoList>("sources", &conn, Command::GetSourceInfoList).await
            {
                let inputs = sources
                    .iter()
                    .filter(|s| s.monitor_of_sink_index.is_none())
                    .map(|s| Device::new(s.index, &s.name, &s.description, s.cvolume, s.muted, &s.props))
                    .collect();
                with(|s| s.end(Kind::Input).devices = inputs);
            }
            if what & STREAMS != 0
                && let Some(streams) = ask_for::<pa::SinkInputInfoList>("streams", &conn, Command::GetSinkInputInfoList).await
            {
                apps::read(&streams);
            }
            if what != STREAMS {
                publish();
            }
        }
        with(|s| s.reading = false);
    });
}

pub(super) fn heard(facility: SubscriptionEventFacility) {
    match facility {
        SubscriptionEventFacility::Sink => fetch(SINKS),
        SubscriptionEventFacility::Source => fetch(SOURCES),
        SubscriptionEventFacility::Server => fetch(SERVER),
        SubscriptionEventFacility::SinkInput => fetch(STREAMS),
        _ => {}
    }
}

fn reconnect() {
    if !with(|s| matches!(s.phase, Phase::Gone).then(|| s.phase = Phase::Connecting).is_some()) {
        return;
    }
    let _ = slint::spawn_local(async {
        match pulse::connect().await {
            Ok(conn) => {
                with(|s| {
                    (s.phase, s.failures) = (Phase::Ready(conn), 0);
                    s.retry.stop();
                });
                fetch(SERVER | SINKS | SOURCES | STREAMS);
            }
            Err(e) => {
                let failures = with(|s| {
                    (s.phase, s.failures) = (Phase::Gone, s.failures.saturating_add(1));
                    s.failures
                });
                if failures == 1 {
                    eprintln!("speshell: sound: {e}");
                }
                publish();
                // For a server still starting; after that, the watch on its socket says when to try.
                if failures <= RETRIES || with(|s| s.watch.is_none()) {
                    retry(Duration::from_millis(500 << (failures - 1).min(RETRIES)));
                }
            }
        }
    });
}

pub(super) fn lost(closed: &Rc<Conn>) {
    if with(|s| {
        let is_current = matches!(&s.phase, Phase::Ready(cur) if Rc::ptr_eq(cur, closed));
        if is_current {
            s.phase = Phase::Gone;
            for end in &mut s.ends {
                (end.devices, end.default) = Default::default();
            }
        }
        is_current
    }) {
        apps::read(&[]);
        publish();
        retry(Duration::from_millis(500));
    }
}

fn retry(wait: Duration) {
    with(|s| s.retry.start(slint::TimerMode::SingleShot, wait, reconnect));
}

/// Asks the server for a change, which its events then tell of.
pub(super) fn ask(command: &Command) {
    if let Some(conn) = conn() {
        conn.send(command);
    }
}

fn level(kind: Kind) -> Option<(i32, bool)> {
    with(|s| s.end(kind).current().map(|d| (d.percent(), d.muted)))
}

fn send_mute(conn: &Rc<Conn>, kind: Kind, index: u32, mute: bool) {
    let p = pa::SetDeviceMuteParams { device_index: Some(index), device_name: None, mute };
    conn.send(&if kind == Kind::Output { Command::SetSinkMute(p) } else { Command::SetSourceMute(p) });
}

fn change_device(kind: Kind, quiet: bool, volume: Option<i32>) -> Option<(i32, bool)> {
    let conn = conn()?;
    let (index, mute_cmd, vol_cmd) = with(|s| {
        if quiet {
            osd::quiet(kind.key());
        }
        let end = s.end(kind);
        let d = end.devices.iter_mut().find(|d| d.name == end.default)?;
        match volume {
            Some(percent) => {
                let p = percent.clamp(0, 100);
                // A muted microphone stays so until it's asked for: someone may be listening.
                let unmute = kind == Kind::Output && p > 0 && d.muted;
                d.volume = at_percent(&d.volume, p);
                d.muted &= !unmute;
                Some((d.index, unmute.then_some(false), Some(d.volume)))
            }
            None => {
                d.muted = !d.muted;
                Some((d.index, Some(d.muted), None))
            }
        }
    })?;
    if let Some(mute) = mute_cmd {
        send_mute(&conn, kind, index, mute);
    }
    if let Some(volume) = vol_cmd {
        let p = pa::SetDeviceVolumeParams { device_index: Some(index), device_name: None, volume };
        conn.send(&if kind == Kind::Output { Command::SetSinkVolume(p) } else { Command::SetSourceVolume(p) });
    }
    publish();
    level(kind)
}

fn step_volume(kind: Kind, direction: i32, quiet: bool) -> Option<(i32, bool)> {
    let step = settings::get().audio.scroll_step as i32;
    change_device(kind, quiet, Some(level(kind)?.0 + direction.signum() * step))
}

fn pick(kind: Kind, name: &str) {
    let (Some(conn), Ok(name_c)) = (conn(), CString::new(name)) else { return };
    with(|s| s.end(kind).default = name.to_string());
    osd::quiet(kind.key());
    conn.send(&if kind == Kind::Output { Command::SetDefaultSink(name_c) } else { Command::SetDefaultSource(name_c) });
    publish();
}

fn cycle(kind: Kind) {
    let audio = settings::get().audio.clone();
    let next = with(|s| {
        let end = s.end(kind);
        let list = end.offered(kind.settings(&audio).0);
        let at = list.iter().position(|d| d.name == end.default);
        let next = list.get(at.map_or(0, |i| (i + 1) % list.len()))?;
        (next.name != end.default).then(|| next.name.clone())
    });
    if let Some(name) = next {
        pick(kind, &name);
    }
}

/// What the launcher finds: muting, and each device to switch to.
pub fn asks() -> Vec<Ask> {
    let audio = settings::get().audio.clone();
    let of = |kind: Kind| {
        let (quick, names) = kind.settings(&audio);
        let what = kind.noun();
        let panel = if kind == Kind::Output { PanelName::Audio } else { PanelName::Microphone };
        let mute = level(kind).map(|(percent, muted)| {
            let does = if muted { "Unmute" } else { "Mute" };
            let flip = move || {
                let (_, now) = level(kind).ok_or(format!("There is no {what} any more."))?;
                // A key may have done it since.
                if now == muted {
                    change_device(kind, false, None);
                }
                Ok(())
            };
            let about = if muted { "Muted".into() } else { format!("{percent}%") };
            // By one name either way, for "mute" to find the speaker before the microphone.
            Ask::new(icon(kind, percent, !muted), format!("{does} the {what}"), does, flip)
                .named(format!("Mute the {what}"))
                .words("unmute sound silence")
                .about(about)
        });
        let device = |d: &Device, current: &str| {
            let (name, label, icon) = (d.name.clone(), d.label(names), d.icon(kind));
            let words = format!("{what} sound audio {}", icon.replace('-', " "));
            let ask = if name == current {
                let open = move || {
                    panels::open_at(panel, "", None);
                    Ok(())
                };
                Ask::new(icon, label, "Open", open).about(format!("The {what} in use"))
            } else {
                let shown = label.clone();
                let switch = move || {
                    if !with(|s| s.end(kind).devices.iter().any(|d| d.name == name)) {
                        return Err(format!("{shown} is no longer connected."));
                    }
                    pick(kind, &name);
                    osd::show(icon, &shown, &format!("The {what} in use"));
                    Ok(())
                };
                Ask::new(icon, label, "Switch", switch).about(format!("Use as the {what}"))
            };
            ask.words(words)
        };
        let devices = with(|s| {
            let end = s.end(kind);
            end.offered(quick).into_iter().map(|d| device(d, &end.default)).collect::<Vec<_>>()
        });
        mute.into_iter().chain(devices)
    };
    Kind::ALL.into_iter().flat_map(of).collect()
}

fn command(kind: Kind, args: &str) -> Option<String> {
    let mut words = args.split_whitespace();
    let result = match (words.next(), words.next()) {
        (None, _) => level(kind),
        (Some("up"), None) => step_volume(kind, 1, false),
        (Some("down"), None) => step_volume(kind, -1, false),
        (Some("mute"), None) => change_device(kind, false, None),
        (Some("set"), Some(n)) => change_device(kind, false, Some(n.trim_end_matches('%').parse().ok()?)),
        _ => return None,
    };
    Some(match result {
        Some((percent, muted)) => format!("{percent}%{}", if muted { " muted" } else { "" }),
        None if conn().is_none() => "error: no sound server".to_string(),
        None => format!("error: no {}", kind.noun()),
    })
}

pub const SPEAKERS: panels::Panel = panels::Panel {
    name: PanelName::Audio,
    id: "audio",
    title: "Speaker",
    icon: "audio-output",
    description: "Volume, output devices and apps",
    words: "sound volume output headphones speakers mixer apps",
    available: || true,
    shown: |_| {},
};
pub const MICROPHONES: panels::Panel = panels::Panel {
    name: PanelName::Microphone,
    id: "microphone",
    title: "Microphone",
    icon: "audio-input",
    description: "Volume and input devices",
    words: "input sound mic volume",
    available: || true,
    shown: |_| {},
};

pub const VOLUME: ipc::Command = ipc::Command::new("volume", "[up | down | mute | set PERCENT]", |args| command(Kind::Output, args));
pub const MIC: ipc::Command = ipc::Command::new("mic", "[up | down | mute | set PERCENT]", |args| command(Kind::Input, args));

pub fn start() {
    for kind in Kind::ALL {
        osd::register_level(
            kind.key(),
            move || osd_level(kind),
            move |percent| {
                change_device(kind, true, Some(percent.round() as i32));
            },
        );
    }
    let [outputs, inputs] = with(|s| Kind::ALL.map(|kind| s.end(kind).list.clone()));
    windows::publish("audio.lists", move |w| {
        crate::slint_set!(w.global::<crate::Audio>(),
            set_outputs => ModelRc::from(outputs.clone()), set_inputs => ModelRc::from(inputs.clone()),
            on_set_volume => |kind, p| { change_device(kind, true, Some(p.round() as i32)); },
            on_toggle_mute => |kind| { change_device(kind, true, None); },
            on_step_volume => |kind, d| { step_volume(kind, d, true); },
            on_pick => |kind, n| pick(kind, &n), on_cycle => cycle,
            set_apps => ModelRc::from(apps::list()),
            on_set_app_volume => |app, p| apps::set_volume(&app, p.round() as i32), on_toggle_app_mute => |app| apps::toggle_mute(&app),
        );
    });
    settings::on_change(|_| publish());
    if let Some(path) = pulse::socket() {
        let watch = watch::file_task(&path, || {
            with(|s| s.failures = 0);
            reconnect();
        });
        with(|s| s.watch = watch);
    }
    publish();
    reconnect();
}
