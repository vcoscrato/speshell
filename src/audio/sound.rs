//! The default speaker and microphone: their volume and mute, and the devices to switch
//! between. It talks to PipeWire through its PulseAudio service (pipewire-pulse), speaking the
//! protocol itself over the socket on the shell's loop, with the pulseaudio crate's messages:
//! no thread and no C library. The server's change events drive it; nothing polls.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::CString,
    os::unix::net::UnixStream,
    path::PathBuf,
    rc::Rc,
    task::{Poll, Waker},
    time::{Duration, Instant},
};

use async_io::Async;
use futures_lite::{AsyncReadExt, AsyncWriteExt};
use pulseaudio::protocol::{self as pa, Command, CommandTag, SubscriptionEventFacility, SubscriptionMask, TagStructRead};
use slint::{ModelRc, SharedString, VecModel};

use crate::AudioDevice;
use crate::core::{ipc, settings, watch, windows};
use crate::notifications::osd;

/// The speaker or the microphone.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Output,
    Input,
}

impl Kind {
    fn index(self) -> usize {
        self as usize
    }

    fn of(output: bool) -> Self {
        if output { Kind::Output } else { Kind::Input }
    }
}

/// A sink or a source, as the server last described it.
#[derive(Clone, PartialEq)]
struct Device {
    index: u32,
    name: String,
    description: String,
    volume: pa::ChannelVolume,
    muted: bool,
}

const NORM: u64 = 0x10000;

impl Device {
    fn new(index: u32, name: &CString, description: &Option<CString>, volume: pa::ChannelVolume, muted: bool) -> Self {
        let description = description.as_ref().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        Device { index, name: name.to_string_lossy().into_owned(), description, volume, muted }
    }

    /// Its loudest channel, in percent, held to 0-100 as the panels show it.
    fn percent(&self) -> i32 {
        let loudest = self.volume.channels().iter().map(|v| v.as_u32()).max().unwrap_or(0) as u64;
        ((loudest * 100 + NORM / 2) / NORM).min(100) as i32
    }

    /// Its channels at `percent`, keeping their balance.
    fn at_percent(&self, percent: i32) -> pa::ChannelVolume {
        let target = percent.clamp(0, 100) as u64 * NORM / 100;
        let loudest = self.volume.channels().iter().map(|v| v.as_u32()).max().unwrap_or(0) as u64;
        let mut volume = pa::ChannelVolume::empty();
        for channel in self.volume.channels() {
            let raw = (channel.as_u32() as u64 * target).checked_div(loudest).unwrap_or(target);
            volume.push(pa::Volume::from_u32_clamped(raw as u32));
        }
        if self.volume.channels().is_empty() {
            volume.push(pa::Volume::from_u32_clamped(target as u32));
        }
        volume
    }

    /// Its own name and its description, the names config.ini may know it by.
    fn candidates(&self) -> impl Iterator<Item = &str> {
        let description = (self.description != self.name).then_some(self.description.as_str());
        std::iter::once(self.name.as_str()).chain(description).filter(|n| !n.is_empty())
    }

    fn raw_label(&self) -> &str {
        if !self.description.is_empty() {
            &self.description
        } else if !self.name.is_empty() {
            &self.name
        } else {
            "Unknown"
        }
    }

    /// Its name from [Audio.DeviceNames] or [Audio.InputDeviceNames], else the server's.
    fn label(&self, names: &[(String, String)]) -> String {
        self.candidates().find_map(|c| names.iter().find(|(k, _)| k == c).map(|(_, v)| v.clone())).unwrap_or_else(|| self.raw_label().to_string())
    }
}

/// A reply's payload after its sequence number, or the server's error.
type Reply = Result<Vec<u8>, String>;

#[derive(Default)]
struct Slot {
    reply: RefCell<Option<Reply>>,
    waker: RefCell<Option<Waker>>,
}

/// The connection: requests go out in order through one writer, and the reader hands each
/// reply to the request waiting on its sequence number.
struct Conn {
    stream: Async<UnixStream>,
    version: Cell<u16>,
    seq: Cell<u32>,
    pending: RefCell<HashMap<u32, Rc<Slot>>>,
    out: RefCell<Vec<u8>>,
    writing: Cell<bool>,
}

impl Conn {
    fn send(self: &Rc<Self>, command: &Command) -> Rc<Slot> {
        let seq = self.seq.get();
        self.seq.set(seq.wrapping_add(1) & 0x7fff_ffff);
        let slot = Rc::new(Slot::default());
        if pa::write_command_message(&mut *self.out.borrow_mut(), seq, command, self.version.get()).is_err() {
            *slot.reply.borrow_mut() = Some(Err("could not encode the request".into()));
            return slot;
        }
        self.pending.borrow_mut().insert(seq, slot.clone());
        if !self.writing.replace(true) {
            let this = self.clone();
            let _ = slint::spawn_local(async move {
                loop {
                    let chunk = std::mem::take(&mut *this.out.borrow_mut());
                    if chunk.is_empty() || (&this.stream).write_all(&chunk).await.is_err() {
                        break;
                    }
                }
                this.writing.set(false);
            });
        }
        slot
    }

    /// Sends `command` and waits for its reply's payload.
    async fn call(self: &Rc<Self>, command: Command) -> Reply {
        let slot = self.send(&command);
        futures_lite::future::poll_fn(|cx| match slot.reply.borrow_mut().take() {
            Some(reply) => Poll::Ready(reply),
            None => {
                *slot.waker.borrow_mut() = Some(cx.waker().clone());
                Poll::Pending
            }
        })
        .await
    }

    /// Sends `command` and reads its reply as a `T`.
    async fn request<T: TagStructRead>(self: &Rc<Self>, command: Command) -> Result<T, String> {
        let payload = self.call(command).await?;
        let version = self.version.get();
        T::read(&mut pa::TagStructReader::new(&mut payload.as_slice(), version), version).map_err(|e| e.to_string())
    }

    fn answer(&self, seq: u32, reply: Reply) {
        let Some(slot) = self.pending.borrow_mut().remove(&seq) else { return };
        *slot.reply.borrow_mut() = Some(reply);
        if let Some(waker) = slot.waker.borrow_mut().take() {
            waker.wake();
        }
    }

    /// Reads packets until the connection ends: replies go to their requests, change events
    /// to the service.
    async fn read(self: Rc<Self>) {
        let mut head = [0u8; pa::DESCRIPTOR_SIZE];
        loop {
            if (&self.stream).read_exact(&mut head).await.is_err() {
                break;
            }
            let Ok(descriptor) = pa::read_descriptor(&mut head.as_slice()) else { break };
            if descriptor.length as usize > pa::MAX_MEMBLOCKQ_LENGTH {
                break;
            }
            let mut body = vec![0u8; descriptor.length as usize];
            if (&self.stream).read_exact(&mut body).await.is_err() {
                break;
            }
            // Audio data comes on a channel; this client opens no streams.
            if descriptor.channel != u32::MAX {
                continue;
            }
            let mut rest = body.as_slice();
            let version = self.version.get();
            let mut ts = pa::TagStructReader::new(&mut rest, version);
            let (Ok(tag), Ok(seq)) = (ts.read_enum::<CommandTag>(), ts.read_u32()) else { continue };
            match tag {
                CommandTag::Error => {
                    let code = ts.read_u32().unwrap_or(0);
                    self.answer(seq, Err(format!("server error {code}")));
                }
                CommandTag::SubscribeEvent => {
                    if let Ok(event) = ts.read::<pa::SubscriptionEvent>() {
                        heard(event.event_facility);
                    }
                }
                CommandTag::Reply => self.answer(seq, Ok(rest.to_vec())),
                _ => {}
            }
        }
        // What still waits fails with the connection.
        let waiting: Vec<u32> = self.pending.borrow().keys().copied().collect();
        for seq in waiting {
            self.answer(seq, Err("the sound server went away".into()));
        }
        lost();
    }
}

/// pipewire-pulse's socket, where libpulse looks for it: PULSE_SERVER's unix: path, else native
/// in PULSE_RUNTIME_PATH, else in XDG_RUNTIME_DIR/pulse.
fn socket() -> Option<PathBuf> {
    if let Some(path) = std::env::var("PULSE_SERVER").ok().and_then(|s| s.strip_prefix("unix:").map(PathBuf::from)) {
        return Some(path);
    }
    let dir =
        std::env::var_os("PULSE_RUNTIME_PATH").map(PathBuf::from).or_else(|| std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("pulse")))?;
    Some(dir.join("native"))
}

async fn connect() -> Result<Rc<Conn>, String> {
    let path = socket().ok_or("no PulseAudio socket")?;
    let stream = Async::<UnixStream>::connect(&path).await.map_err(|e| format!("{}: {e}", path.display()))?;
    let conn = Rc::new(Conn {
        stream,
        version: Cell::new(pa::MAX_VERSION),
        seq: Cell::new(0),
        pending: RefCell::default(),
        out: RefCell::default(),
        writing: Cell::new(false),
    });
    let _ = slint::spawn_local(conn.clone().read());
    // PipeWire takes any cookie; PulseAudio itself wants the user's.
    let cookie = pulseaudio::cookie_path_from_env().and_then(|p| std::fs::read(p).ok()).unwrap_or_else(|| vec![0; 256]);
    let auth: pa::AuthReply =
        conn.request(Command::Auth(pa::AuthParams { version: pa::MAX_VERSION, supports_shm: false, supports_memfd: false, cookie })).await?;
    conn.version.set(auth.version.min(pa::MAX_VERSION));
    let mut props = pa::Props::new();
    props.set(pa::Prop::ApplicationName, c"Speshell");
    props.set(pa::Prop::ApplicationId, c"speshell");
    let _: pa::SetClientNameReply = conn.request(Command::SetClientName(props)).await?;
    conn.call(Command::Subscribe(SubscriptionMask::SINK | SubscriptionMask::SOURCE | SubscriptionMask::SERVER)).await?;
    Ok(conn)
}

/// The service's lifecycle.
enum Phase {
    Connecting,
    Ready(Rc<Conn>),
    /// No server answers; it tries again (retry) and when the socket is made anew.
    Gone,
}

/// What a level last read, to tell a change made outside Speshell's panels.
#[derive(Default)]
struct Seen {
    device: String,
    value: Option<(i32, bool)>,
    /// Until when a change keeps quiet: one Speshell's panels made, or a device switch.
    quiet_until: Option<Instant>,
}

const SERVER: u8 = 1;
const SINKS: u8 = 2;
const SOURCES: u8 = 4;

struct Sound {
    phase: Phase,
    /// The sinks and the sources (monitors left out), and the default of each, by name.
    devices: [Vec<Device>; 2],
    defaults: [String; 2],
    seen: [Seen; 2],
    /// What the next read fetches, and whether a read runs.
    due: u8,
    reading: bool,
    lists: [Rc<VecModel<AudioDevice>>; 2],
    /// The next try to connect, and how many in a row have failed.
    retry: Option<slint::Timer>,
    failures: u32,
}

thread_local! {
    static SOUND: RefCell<Sound> = RefCell::new(Sound {
        phase: Phase::Gone,
        devices: Default::default(),
        defaults: Default::default(),
        seen: Default::default(),
        due: 0,
        reading: false,
        lists: [Rc::new(VecModel::default()), Rc::new(VecModel::default())],
        retry: None,
        failures: 0,
    });
}

fn with<T>(f: impl FnOnce(&mut Sound) -> T) -> T {
    SOUND.with(|s| f(&mut s.borrow_mut()))
}

fn conn() -> Option<Rc<Conn>> {
    with(|s| match &s.phase {
        Phase::Ready(conn) => Some(conn.clone()),
        _ => None,
    })
}

impl Sound {
    fn current(&self, kind: Kind) -> Option<&Device> {
        let default = &self.defaults[kind.index()];
        self.devices[kind.index()].iter().find(|d| d.name == *default)
    }

    fn current_mut(&mut self, kind: Kind) -> Option<&mut Device> {
        let default = &self.defaults[kind.index()];
        self.devices[kind.index()].iter_mut().find(|d| d.name == *default)
    }

    /// The devices offered, in [Audio.QuickSwitch] order (all of them, by name, when it's
    /// empty); the one in use shows even when the list leaves it out, last.
    fn offered(&self, kind: Kind, audio: &settings::Audio) -> Vec<&Device> {
        let quick = if kind == Kind::Output { &audio.quick_switch } else { &audio.input_quick_switch };
        let default = &self.defaults[kind.index()];
        let mut list: Vec<(usize, &Device)> = self.devices[kind.index()]
            .iter()
            .filter_map(|d| {
                if quick.is_empty() {
                    return Some((0, d));
                }
                let names: Vec<String> = d.candidates().map(str::to_lowercase).collect();
                let at = quick.iter().position(|needle| names.iter().any(|n| n.contains(&needle.to_lowercase())));
                at.or((d.name == *default).then_some(usize::MAX)).map(|at| (at, d))
            })
            .collect();
        list.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.raw_label().to_lowercase().cmp(&b.1.raw_label().to_lowercase())));
        list.into_iter().map(|(_, d)| d).collect()
    }

    fn hush(&mut self, kind: Kind) {
        self.seen[kind.index()].quiet_until = Some(Instant::now() + Duration::from_millis(1200));
    }

    /// Notes what `kind` reads now; true when it changed from outside Speshell's panels: not
    /// its first reading, not a device switch, not while it keeps quiet. Only the microphone's
    /// mute is watched: apps set its level themselves.
    fn observe(&mut self, kind: Kind) -> bool {
        let (device, value) = match self.current(kind) {
            Some(d) => (d.name.clone(), Some((if kind == Kind::Output { d.percent() } else { 0 }, d.muted))),
            None => (String::new(), None),
        };
        let seen = &mut self.seen[kind.index()];
        let switched = seen.device != device;
        let changed = !switched && seen.value.is_some() && value.is_some() && seen.value != value;
        seen.device = device;
        seen.value = value;
        if switched {
            self.hush(kind);
        }
        changed && !self.seen[kind.index()].quiet_until.is_some_and(|until| Instant::now() < until)
    }
}

/// A level changed from outside Speshell's panels: a key through "msg volume", another app,
/// pactl. The OSD shows it.
fn changed_outside(kind: Kind) {
    osd::show_level(osd_key(kind));
}

fn osd_key(kind: Kind) -> &'static str {
    if kind == Kind::Output { "output" } else { "input" }
}

/// The level as the OSD shows it, the way the bar's buttons pick their icons.
fn osd_level(kind: Kind) -> Option<osd::Level> {
    let (percent, muted) = level(kind)?;
    let (header, base) = if kind == Kind::Output { ("Speaker", "audio-output") } else { ("Microphone", "audio-input") };
    let icon = match (kind, muted) {
        (_, true) => format!("{base}-muted"),
        (Kind::Output, false) if percent <= 35 => "audio-output-low".into(),
        (Kind::Output, false) => "audio-output-high".into(),
        (_, false) => base.into(),
    };
    let text = if muted { "Muted".into() } else { format!("{percent}%") };
    Some(osd::Level { header: header.into(), header_icon: base.into(), icon, value: percent as f32, maximum: 100.0, text })
}

/// Publishes the levels and the device lists to every window, and tells of changes made
/// outside.
fn publish() {
    let audio = settings::get().audio.clone();
    let (available, levels, outside) = with(|s| {
        for kind in [Kind::Output, Kind::Input] {
            let names = if kind == Kind::Output { &audio.device_names } else { &audio.input_device_names };
            let default = &s.defaults[kind.index()];
            let rows: Vec<AudioDevice> = s
                .offered(kind, &audio)
                .into_iter()
                .map(|d| {
                    let label = d.label(names);
                    // A renamed device under its hardware name.
                    let detail = if label != d.raw_label() { d.raw_label().into() } else { SharedString::new() };
                    AudioDevice { name: d.name.as_str().into(), label: label.into(), detail, current: d.name == *default }
                })
                .collect();
            let list = &s.lists[kind.index()];
            crate::components::sync_rows(list, rows);
        }
        let level = |k: Kind| {
            let names = if k == Kind::Output { &audio.device_names } else { &audio.input_device_names };
            s.current(k).map(|d| (d.percent() as f32, d.muted, SharedString::from(d.label(names))))
        };
        let levels = [level(Kind::Output), level(Kind::Input)];
        let outside: Vec<Kind> = [Kind::Output, Kind::Input].into_iter().filter(|&k| s.observe(k)).collect();
        (matches!(s.phase, Phase::Ready(_)), levels, outside)
    });
    let step = audio.scroll_step as i32;
    let [output, input] = levels;
    windows::publish("audio", move |w| {
        let g = w.global::<crate::Audio>();
        g.set_available(available);
        g.set_step(step);
        g.set_output_present(output.is_some());
        g.set_output_volume(output.as_ref().map_or(0.0, |o| o.0));
        g.set_output_muted(output.as_ref().is_some_and(|o| o.1));
        g.set_output_label(output.as_ref().map(|o| o.2.clone()).unwrap_or_default());
        g.set_input_present(input.is_some());
        g.set_input_volume(input.as_ref().map_or(0.0, |i| i.0));
        g.set_input_muted(input.as_ref().is_some_and(|i| i.1));
        g.set_input_label(input.as_ref().map(|i| i.2.clone()).unwrap_or_default());
    });
    for kind in outside {
        changed_outside(kind);
    }
}

/// Reads again what changed; changes that come while it reads make one more read, not one
/// each.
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
            if what & SERVER != 0 {
                match conn.request::<pa::ServerInfo>(Command::GetServerInfo).await {
                    Ok(info) => {
                        let name = |n: Option<CString>| n.map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        with(|s| s.defaults = [name(info.default_sink_name), name(info.default_source_name)]);
                    }
                    Err(e) => eprintln!("speshell: sound: server info: {e}"),
                }
            }
            if what & SINKS != 0 {
                match conn.request::<pa::SinkInfoList>(Command::GetSinkInfoList).await {
                    Ok(sinks) => {
                        let outputs = sinks.iter().map(|s| Device::new(s.index, &s.name, &s.description, s.cvolume, s.muted)).collect();
                        with(|s| s.devices[0] = outputs);
                    }
                    Err(e) => eprintln!("speshell: sound: sinks: {e}"),
                }
            }
            if what & SOURCES != 0 {
                match conn.request::<pa::SourceInfoList>(Command::GetSourceInfoList).await {
                    Ok(sources) => {
                        let inputs = sources
                            .iter()
                            .filter(|s| s.monitor_of_sink_index.is_none())
                            .map(|s| Device::new(s.index, &s.name, &s.description, s.cvolume, s.muted))
                            .collect();
                        with(|s| s.devices[1] = inputs);
                    }
                    Err(e) => eprintln!("speshell: sound: sources: {e}"),
                }
            }
            publish();
        }
        with(|s| s.reading = false);
    });
}

/// A change event from the server.
fn heard(facility: SubscriptionEventFacility) {
    match facility {
        SubscriptionEventFacility::Sink => fetch(SINKS),
        SubscriptionEventFacility::Source => fetch(SOURCES),
        SubscriptionEventFacility::Server => fetch(SERVER),
        _ => {}
    }
}

/// Connects, unless connected or connecting, and reads everything.
fn reconnect() {
    let go = with(|s| {
        let go = matches!(s.phase, Phase::Gone);
        if go {
            s.phase = Phase::Connecting;
        }
        go
    });
    if !go {
        return;
    }
    let _ = slint::spawn_local(async {
        match connect().await {
            Ok(conn) => {
                with(|s| {
                    s.phase = Phase::Ready(conn);
                    s.failures = 0;
                    s.retry = None;
                });
                fetch(SERVER | SINKS | SOURCES);
            }
            Err(e) => {
                let failures = with(|s| {
                    s.phase = Phase::Gone;
                    s.failures += 1;
                    s.failures
                });
                if failures == 1 {
                    eprintln!("speshell: sound: {e}");
                }
                publish();
                retry(Duration::from_millis(500 << (failures - 1).min(6)));
            }
        }
    });
}

/// A connection that worked ended: the levels go, and it connects again in a moment, which
/// starts a socket-activated server. (One that ended while connecting is connect()'s to retry.)
fn lost() {
    let worked = with(|s| {
        let worked = matches!(s.phase, Phase::Ready(_));
        if worked {
            s.phase = Phase::Gone;
            s.devices = Default::default();
            s.defaults = Default::default();
        }
        worked
    });
    if worked {
        publish();
        retry(Duration::from_millis(500));
    }
}

/// Connects again after `wait`, or sooner when the socket appears. A server that isn't there is
/// tried again later each time, up to half a minute apart.
fn retry(wait: Duration) {
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::SingleShot, wait, reconnect);
    with(|s| s.retry = Some(timer));
}

/// `kind`'s level and mute, while it has a device.
fn level(kind: Kind) -> Option<(i32, bool)> {
    with(|s| s.current(kind).map(|d| (d.percent(), d.muted)))
}

/// Sets `kind`'s volume to `percent`, unmuting it above 0. Asked from a panel (`quiet`), the
/// OSD keeps quiet. The level after.
fn set_volume(kind: Kind, percent: i32, quiet: bool) -> Option<(i32, bool)> {
    let conn = conn()?;
    let (index, volume, unmute) = with(|s| {
        if quiet {
            s.hush(kind);
        }
        let device = s.current_mut(kind)?;
        let percent = percent.clamp(0, 100);
        let unmute = percent > 0 && device.muted;
        device.volume = device.at_percent(percent);
        device.muted &= !unmute;
        Some((device.index, device.volume, unmute))
    })?;
    if unmute {
        let mute = pa::SetDeviceMuteParams { device_index: Some(index), device_name: None, mute: false };
        conn.send(&if kind == Kind::Output { Command::SetSinkMute(mute) } else { Command::SetSourceMute(mute) });
    }
    let params = pa::SetDeviceVolumeParams { device_index: Some(index), device_name: None, volume };
    conn.send(&if kind == Kind::Output { Command::SetSinkVolume(params) } else { Command::SetSourceVolume(params) });
    publish();
    level(kind)
}

/// Moves `kind`'s volume a [Audio] scrollStep up (1) or down (-1).
fn step_volume(kind: Kind, direction: i32, quiet: bool) -> Option<(i32, bool)> {
    let step = settings::get().audio.scroll_step as i32;
    set_volume(kind, level(kind)?.0 + direction.signum() * step, quiet)
}

fn toggle_mute(kind: Kind, quiet: bool) -> Option<(i32, bool)> {
    let conn = conn()?;
    let (index, mute) = with(|s| {
        if quiet {
            s.hush(kind);
        }
        let device = s.current_mut(kind)?;
        device.muted = !device.muted;
        Some((device.index, device.muted))
    })?;
    let params = pa::SetDeviceMuteParams { device_index: Some(index), device_name: None, mute };
    conn.send(&if kind == Kind::Output { Command::SetSinkMute(params) } else { Command::SetSourceMute(params) });
    publish();
    level(kind)
}

/// Makes the device named `name` the default speaker or microphone.
fn pick(kind: Kind, name: &str) {
    let (Some(conn), Ok(name_c)) = (conn(), CString::new(name)) else { return };
    with(|s| {
        s.defaults[kind.index()] = name.to_string();
        s.hush(kind);
    });
    conn.send(&if kind == Kind::Output { Command::SetDefaultSink(name_c) } else { Command::SetDefaultSource(name_c) });
    publish();
}

/// Switches to the next device offered after the one in use.
fn cycle(kind: Kind) {
    let audio = settings::get().audio.clone();
    let next = with(|s| {
        let list = s.offered(kind, &audio);
        let at = list.iter().position(|d| d.name == s.defaults[kind.index()]);
        let next = list.get(at.map_or(0, |i| (i + 1) % list.len()))?;
        (next.name != s.defaults[kind.index()]).then(|| next.name.clone())
    });
    if let Some(name) = next {
        pick(kind, &name);
    }
}

/// What "msg volume" and "msg mic" answer: the level after the command.
fn command(kind: Kind, args: &str) -> String {
    let mut words = args.split_whitespace();
    let result = match (words.next(), words.next()) {
        (None, _) => level(kind),
        (Some("up"), None) => step_volume(kind, 1, false),
        (Some("down"), None) => step_volume(kind, -1, false),
        (Some("mute"), None) => toggle_mute(kind, false),
        (Some("set"), Some(n)) => match n.trim_end_matches('%').parse() {
            Ok(n) => set_volume(kind, n, false),
            Err(_) => return format!("not a percent: {n}"),
        },
        _ => return "usage: [up|down|mute|set PERCENT]".to_string(),
    };
    match result {
        Some((percent, muted)) => format!("{percent}%{}", if muted { " muted" } else { "" }),
        None if conn().is_none() => "no sound server".to_string(),
        None => format!("no {}", if kind == Kind::Output { "speaker" } else { "microphone" }),
    }
}

/// Follows the sound server into the Audio global, and answers its callbacks and the
/// commands for the laptop's keys.
pub fn start() {
    for kind in [Kind::Output, Kind::Input] {
        osd::register_level(
            osd_key(kind),
            move || osd_level(kind),
            move |percent| {
                set_volume(kind, percent.round() as i32, true);
            },
        );
    }
    windows::publish("audio.lists", |w| {
        let lists = with(|s| s.lists.clone());
        let g = w.global::<crate::Audio>();
        g.set_outputs(ModelRc::from(lists[0].clone()));
        g.set_inputs(ModelRc::from(lists[1].clone()));
        g.on_set_volume(|output, percent| {
            set_volume(Kind::of(output), percent.round() as i32, true);
        });
        g.on_toggle_mute(|output| {
            toggle_mute(Kind::of(output), true);
        });
        g.on_step_volume(|output, direction| {
            step_volume(Kind::of(output), direction, true);
        });
        g.on_pick(|output, name| pick(Kind::of(output), &name));
        g.on_cycle(|output| cycle(Kind::of(output)));
    });
    for panel in ["audio", "microphone"] {
        crate::bar::panels::register(panel, |_| {});
    }
    ipc::register("volume", "[up|down|mute|set PERCENT]", |args| command(Kind::Output, args));
    ipc::register("mic", "[up|down|mute|set PERCENT]", |args| command(Kind::Input, args));
    settings::on_change(|_| publish());
    // A server that starts later, or again, makes its socket anew.
    if let Some(path) = socket()
        && let (Some(dir), Some(name)) = (path.parent(), path.file_name())
    {
        watch::file(dir, name.to_owned(), reconnect);
    }
    publish();
    reconnect();
}
