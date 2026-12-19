//! Default speaker and microphone volume/mute and device switching over pipewire-pulse's
//! native Unix socket, driven by PulseAudio subscribe events, and the apps recording from a
//! microphone for the bar's privacy item.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::CString,
    os::unix::net::UnixStream,
    path::PathBuf,
    rc::Rc,
    task::{Poll, Waker},
    time::Duration,
};

use async_io::Async;
use futures_lite::{AsyncReadExt, AsyncWriteExt};
use pulseaudio::protocol::{self as pa, Command, CommandTag, SubscriptionEventFacility, SubscriptionMask, TagStructRead};
use slint::{ModelRc, SharedString, VecModel};

use crate::AudioDevice;
use crate::core::{ipc, settings, watch, windows};
use crate::notifications::osd;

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

    fn key(self) -> &'static str {
        if self == Kind::Output { "output" } else { "input" }
    }
}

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

    fn percent(&self) -> i32 {
        let loudest = self.volume.channels().iter().map(|v| v.as_u32()).max().unwrap_or(0) as u64;
        ((loudest * 100 + NORM / 2) / NORM).min(100) as i32
    }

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

type Reply = Result<Vec<u8>, String>;

#[derive(Default)]
struct Slot {
    reply: RefCell<Option<Reply>>,
    waker: RefCell<Option<Waker>>,
}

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

    async fn read(self: Rc<Self>) {
        let mut head = [0u8; pa::DESCRIPTOR_SIZE];
        while (&self.stream).read_exact(&mut head).await.is_ok() {
            let Ok(descriptor) = pa::read_descriptor(&mut head.as_slice()) else { break };
            if descriptor.length as usize > pa::MAX_MEMBLOCKQ_LENGTH {
                break;
            }
            let mut body = vec![0u8; descriptor.length as usize];
            if (&self.stream).read_exact(&mut body).await.is_err() {
                break;
            }
            if descriptor.channel != u32::MAX {
                continue;
            }
            let mut rest = body.as_slice();
            let mut ts = pa::TagStructReader::new(&mut rest, self.version.get());
            let (Ok(tag), Ok(seq)) = (ts.read_enum::<CommandTag>(), ts.read_u32()) else { continue };
            match tag {
                CommandTag::Error => self.answer(seq, Err(format!("server error {}", ts.read_u32().unwrap_or(0)))),
                CommandTag::SubscribeEvent => {
                    if let Ok(event) = ts.read::<pa::SubscriptionEvent>() {
                        heard(event.event_facility);
                    }
                }
                CommandTag::Reply => self.answer(seq, Ok(rest.to_vec())),
                _ => {}
            }
        }
        let waiting: Vec<u32> = self.pending.borrow().keys().copied().collect();
        waiting.into_iter().for_each(|seq| self.answer(seq, Err("the sound server went away".into())));
        lost(&self);
    }
}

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
    let cookie = pulseaudio::cookie_path_from_env().and_then(|p| std::fs::read(p).ok()).unwrap_or_else(|| vec![0; 256]);
    let auth: pa::AuthReply =
        conn.request(Command::Auth(pa::AuthParams { version: pa::MAX_VERSION, supports_shm: false, supports_memfd: false, cookie })).await?;
    conn.version.set(auth.version.min(pa::MAX_VERSION));
    let mut props = pa::Props::new();
    props.set(pa::Prop::ApplicationName, c"Speshell");
    props.set(pa::Prop::ApplicationId, c"speshell");
    let _: pa::SetClientNameReply = conn.request(Command::SetClientName(props)).await?;
    conn.call(Command::Subscribe(SubscriptionMask::SINK | SubscriptionMask::SOURCE | SubscriptionMask::SOURCE_OUTPUT | SubscriptionMask::SERVER)).await?;
    Ok(conn)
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
const CAPTURES: u8 = 8;

#[derive(Default)]
struct Sound {
    phase: Phase,
    devices: [Vec<Device>; 2],
    defaults: [String; 2],
    /// Running capture streams: the source each reads and the app's binary and name.
    captures: Vec<(u32, [String; 2])>,
    seen_device: [String; 2],
    due: u8,
    reading: bool,
    lists: [Rc<VecModel<AudioDevice>>; 2],
    retry: Option<slint::Timer>,
    failures: u32,
}

thread_local! {
    static SOUND: RefCell<Sound> = RefCell::default();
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

    /// Notes what `kind` reads now via `osd::changed`; silences device switches and initial reads.
    fn observe(&mut self, kind: Kind) -> bool {
        let (device, encoded) = match self.current(kind) {
            Some(d) => (d.name.clone(), Some(if kind == Kind::Output { d.percent() as f64 } else { 0.0 } + if d.muted { 1000.0 } else { 0.0 })),
            None => (String::new(), None),
        };
        let key = kind.key();
        let switched = std::mem::replace(&mut self.seen_device[kind.index()], device) != self.seen_device[kind.index()];
        if switched {
            osd::quiet(key);
            osd::changed(key, None);
        }
        osd::changed(key, encoded)
    }
}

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

fn publish() {
    let audio = settings::get().audio.clone();
    let (available, levels, outside, recording) = with(|s| {
        for kind in [Kind::Output, Kind::Input] {
            let names = if kind == Kind::Output { &audio.device_names } else { &audio.input_device_names };
            let default = &s.defaults[kind.index()];
            let rows: Vec<AudioDevice> = s
                .offered(kind, &audio)
                .into_iter()
                .map(|d| {
                    let label = d.label(names);
                    let detail = if label != d.raw_label() { d.raw_label().into() } else { SharedString::new() };
                    AudioDevice { name: d.name.as_str().into(), label: label.into(), detail, current: d.name == *default }
                })
                .collect();
            crate::components::sync_rows(&s.lists[kind.index()], rows);
        }
        let level = |k: Kind| {
            let names = if k == Kind::Output { &audio.device_names } else { &audio.input_device_names };
            s.current(k).map(|d| (d.percent() as f32, d.muted, SharedString::from(d.label(names))))
        };
        let levels = [level(Kind::Output), level(Kind::Input)];
        let outside: Vec<Kind> = [Kind::Output, Kind::Input].into_iter().filter(|&k| s.observe(k)).collect();
        // Monitor sources aren't among the inputs: capturing one records what plays, not a microphone.
        let recording = s.captures.iter().filter(|(source, _)| s.devices[1].iter().any(|d| d.index == *source)).map(|(_, app)| app.clone()).collect();
        (matches!(s.phase, Phase::Ready(_)), levels, outside, recording)
    });
    crate::bar::privacy::set_microphone(recording);
    let step = audio.scroll_step as i32;
    let [output, input] = levels;
    windows::publish("audio", move |w| {
        crate::slint_set!(w.global::<crate::Audio>(),
            set_available => available, set_step => step,
            set_output_present => output.is_some(), set_output_volume => output.as_ref().map_or(0.0, |o| o.0),
            set_output_muted => output.as_ref().is_some_and(|o| o.1), set_output_label => output.as_ref().map(|o| o.2.clone()).unwrap_or_default(),
            set_input_present => input.is_some(), set_input_volume => input.as_ref().map_or(0.0, |i| i.0),
            set_input_muted => input.as_ref().is_some_and(|i| i.1), set_input_label => input.as_ref().map(|i| i.2.clone()).unwrap_or_default(),
        );
    });
    for kind in outside {
        osd::show_level(kind.key());
    }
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
            if what & CAPTURES != 0 {
                match conn.request::<pa::SourceOutputInfoList>(Command::GetSourceOutputInfoList).await {
                    Ok(outputs) => {
                        let prop = |o: &pa::SourceOutputInfo, p| {
                            o.props.get(p).map(|v| String::from_utf8_lossy(v).trim_end_matches('\0').to_string()).unwrap_or_default()
                        };
                        let captures = outputs
                            .iter()
                            .filter(|o| !o.corked)
                            .map(|o| (o.source_index, [prop(o, pa::Prop::ApplicationProcessBinary), prop(o, pa::Prop::ApplicationName)]))
                            .collect();
                        with(|s| s.captures = captures);
                    }
                    Err(e) => eprintln!("speshell: sound: capture streams: {e}"),
                }
            }
            publish();
        }
        with(|s| s.reading = false);
    });
}

fn heard(facility: SubscriptionEventFacility) {
    match facility {
        SubscriptionEventFacility::Sink => fetch(SINKS),
        SubscriptionEventFacility::Source => fetch(SOURCES),
        SubscriptionEventFacility::SourceOutput => fetch(CAPTURES),
        SubscriptionEventFacility::Server => fetch(SERVER),
        _ => {}
    }
}

fn reconnect() {
    if !with(|s| matches!(s.phase, Phase::Gone).then(|| s.phase = Phase::Connecting).is_some()) {
        return;
    }
    let _ = slint::spawn_local(async {
        match connect().await {
            Ok(conn) => {
                with(|s| (s.phase, s.failures, s.retry) = (Phase::Ready(conn), 0, None));
                fetch(SERVER | SINKS | SOURCES | CAPTURES);
            }
            Err(e) => {
                let failures = with(|s| {
                    (s.phase, s.failures) = (Phase::Gone, s.failures + 1);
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

fn lost(closed: &Rc<Conn>) {
    if with(|s| {
        let is_current = matches!(&s.phase, Phase::Ready(cur) if Rc::ptr_eq(cur, closed));
        if is_current {
            (s.phase, s.devices, s.defaults, s.captures) = (Phase::Gone, Default::default(), Default::default(), Vec::new());
        }
        is_current
    }) {
        publish();
        retry(Duration::from_millis(500));
    }
}

fn retry(wait: Duration) {
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::SingleShot, wait, reconnect);
    with(|s| s.retry = Some(timer));
}

fn level(kind: Kind) -> Option<(i32, bool)> {
    with(|s| s.current(kind).map(|d| (d.percent(), d.muted)))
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
        let d = s.current_mut(kind)?;
        match volume {
            Some(percent) => {
                let p = percent.clamp(0, 100);
                let unmute = p > 0 && d.muted;
                d.volume = d.at_percent(p);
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
    with(|s| s.defaults[kind.index()] = name.to_string());
    osd::quiet(kind.key());
    conn.send(&if kind == Kind::Output { Command::SetDefaultSink(name_c) } else { Command::SetDefaultSource(name_c) });
    publish();
}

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

fn command(kind: Kind, args: &str) -> String {
    let mut words = args.split_whitespace();
    let result = match (words.next(), words.next()) {
        (None, _) => level(kind),
        (Some("up"), None) => step_volume(kind, 1, false),
        (Some("down"), None) => step_volume(kind, -1, false),
        (Some("mute"), None) => change_device(kind, false, None),
        (Some("set"), Some(n)) => match n.trim_end_matches('%').parse() {
            Ok(n) => change_device(kind, false, Some(n)),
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

pub fn start() {
    for kind in [Kind::Output, Kind::Input] {
        osd::register_level(
            kind.key(),
            move || osd_level(kind),
            move |percent| {
                change_device(kind, true, Some(percent.round() as i32));
            },
        );
    }
    let lists = with(|s| s.lists.clone());
    windows::publish("audio.lists", move |w| {
        crate::slint_set!(w.global::<crate::Audio>(),
            set_outputs => ModelRc::from(lists[0].clone()), set_inputs => ModelRc::from(lists[1].clone()),
            on_set_volume => |o, p| { change_device(Kind::of(o), true, Some(p.round() as i32)); },
            on_toggle_mute => |o| { change_device(Kind::of(o), true, None); },
            on_step_volume => |o, d| { step_volume(Kind::of(o), d, true); },
            on_pick => |o, n| pick(Kind::of(o), &n), on_cycle => |o| cycle(Kind::of(o)),
        );
    });
    for panel in ["audio", "microphone"] {
        crate::bar::panels::register(panel, |_| {});
    }
    ipc::register("volume", "[up|down|mute|set PERCENT]", |args| command(Kind::Output, args));
    ipc::register("mic", "[up|down|mute|set PERCENT]", |args| command(Kind::Input, args));
    settings::on_change(|_| publish());
    if let Some(path) = socket()
        && let (Some(dir), Some(name)) = (path.parent(), path.file_name())
    {
        watch::file(dir, name.to_owned(), reconnect);
    }
    publish();
    reconnect();
}
