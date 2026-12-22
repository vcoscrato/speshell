//! Screen and keyboard backlights via sysfs + logind `Session.SetBrightness`, with a
//! netlink uevent watcher for external brightness changes.

use std::{
    cell::RefCell,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::PathBuf,
    rc::Rc,
};

use async_io::Async;
use slint::{ModelRc, SharedString, VecModel};

use crate::BacklightState;
use crate::components::sync_rows;
use crate::core::{self, Coalesce, bus, settings, windows};
use crate::notifications::osd;

const MIN: i32 = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Screen,
    Keyboard,
}

impl Kind {
    fn key(self) -> &'static str {
        if self == Kind::Screen { "brightness" } else { "keyboard" }
    }
}

#[derive(Clone, Debug)]
struct Device {
    subsystem: &'static str,
    name: String,
    max: u32,
}

impl Device {
    fn find(subsystem: &'static str, wanted: &str, fits: impl Fn(&str) -> bool) -> Option<Device> {
        let entries = std::fs::read_dir(format!("/sys/class/{subsystem}")).ok()?;
        let mut names: Vec<String> = entries.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| fits(n)).collect();
        names.sort();
        let name = names.iter().find(|n| *n == wanted).or(names.first())?.clone();
        let max = std::fs::read_to_string(format!("/sys/class/{subsystem}/{name}/max_brightness")).ok()?.trim().parse().ok().filter(|m| *m > 0)?;
        Some(Device { subsystem, name, max })
    }

    fn dir(&self) -> PathBuf {
        PathBuf::from(format!("/sys/class/{}/{}", self.subsystem, self.name))
    }
}

#[derive(Default)]
struct Level {
    device: Option<Device>,
    value: i32,
    known: bool,
    wanted: Option<u32>,
    writing: bool,
    read_coalesce: Coalesce,
    restore: Option<i32>,
}

impl Level {
    fn value_of(&self, kind: Kind, raw: u32) -> i32 {
        let max = self.device.as_ref().map_or(1, |d| d.max);
        match kind {
            Kind::Screen => ((raw as f64 * 100.0 / max as f64).round() as i32).clamp(0, 100),
            Kind::Keyboard => raw.min(max) as i32,
        }
    }

    fn clamp(&self, kind: Kind, value: i32) -> i32 {
        match kind {
            Kind::Screen => value.clamp(MIN, 100),
            Kind::Keyboard => value.clamp(0, self.device.as_ref().map_or(0, |d| d.max as i32)),
        }
    }

    fn raw(&self, kind: Kind, value: i32) -> u32 {
        let max = self.device.as_ref().map_or(1, |d| d.max);
        match kind {
            Kind::Screen => (value as f64 * max as f64 / 100.0).round() as u32,
            Kind::Keyboard => value as u32,
        }
    }
}

#[derive(Default)]
struct State {
    screen: Level,
    keyboard: Level,
    dimmed: bool,
    plugged: Option<i32>,
    wanted: Option<String>,
    uevents: Option<core::Task>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static KB_STEPS: Rc<VecModel<SharedString>> = Rc::new(VecModel::default());
}

fn level<T>(kind: Kind, f: impl FnOnce(&mut Level) -> T) -> T {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        f(if kind == Kind::Screen { &mut s.screen } else { &mut s.keyboard })
    })
}

pub fn available() -> bool {
    level(Kind::Screen, |l| l.device.is_some())
}

pub fn set(kind: Kind, value: i32) {
    let start = level(kind, |l| {
        l.device.as_ref()?;
        l.value = l.clamp(kind, value);
        l.wanted = Some(l.raw(kind, l.value));
        Some(!std::mem::replace(&mut l.writing, true))
    });
    let Some(start) = start else { return };
    osd::quiet(kind.key());
    publish();
    if start {
        let _ = slint::spawn_local(write(kind));
    }
}

async fn write(kind: Kind) {
    while let Some((device, raw)) = level(kind, |l| Some((l.device.clone()?, l.wanted.take()?))) {
        if let Err(e) = set_brightness(&device, raw).await {
            eprintln!("speshell: brightness: {}: {e}", device.name);
        }
    }
    level(kind, |l| l.writing = false);
    reread(kind);
}

async fn set_brightness(device: &Device, raw: u32) -> zbus::Result<()> {
    let session = crate::power::session::session();
    if session.is_empty() {
        return Err(zbus::Error::Failure("no logind session".into()));
    }
    let conn = bus::system().await?;
    bus::call(&conn, "org.freedesktop.login1", &session, "org.freedesktop.login1.Session", "SetBrightness", &(device.subsystem, device.name.as_str(), raw))
        .await
}

async fn read_now(kind: Kind) {
    let Some(device) = level(kind, |l| l.device.clone()) else { return };
    let path = device.dir().join("brightness");
    let Some(raw) = blocking::unblock(move || std::fs::read_to_string(path).ok()?.trim().parse::<u32>().ok()).await else { return };
    let (value, first) = level(kind, |l| {
        let value = l.value_of(kind, raw);
        let first = !std::mem::replace(&mut l.known, true);
        if !l.writing && l.wanted.is_none() {
            l.value = value;
        }
        (value, first)
    });
    if osd::changed(kind.key(), Some(value as f64)) {
        osd::show_level(kind.key());
    }
    publish();
    if first && kind == Kind::Screen {
        power_source_changed();
    }
}

fn reread(kind: Kind) {
    level(kind, |l| {
        if l.device.is_some() {
            l.read_coalesce.run(move || read_now(kind));
        }
    });
}

pub fn refresh() {
    reread(Kind::Screen);
    reread(Kind::Keyboard);
}

pub fn step(direction: i32) {
    let value = level(Kind::Screen, |l| l.value);
    set(Kind::Screen, value + direction.signum() * 5);
}

pub fn dim(on: bool) {
    if STATE.with(|s| std::mem::replace(&mut s.borrow_mut().dimmed, on)) == on {
        return;
    }
    for kind in [Kind::Screen, Kind::Keyboard] {
        let next = level(kind, |l| {
            l.device.as_ref()?;
            if !on {
                return l.restore.take();
            }
            let floor = if kind == Kind::Screen { MIN } else { 0 };
            (l.value > floor).then(|| {
                l.restore = Some(l.value);
                if kind == Kind::Screen { (l.value as f64 / 4.0).round() as i32 } else { 0 }
            })
        });
        if let Some(value) = next {
            set(kind, value);
        }
    }
}

pub fn power_source_changed() {
    let limit = settings::get().backlight.battery_percent as i32;
    let on_battery = crate::power::battery::on_battery();
    let next = STATE.with(|s| {
        let s = &mut *s.borrow_mut();
        if s.screen.device.is_none() || !s.screen.known || limit == 0 || !crate::power::battery::available() {
            s.plugged = None;
            return None;
        }
        let dimmed = s.dimmed && s.screen.restore.is_some();
        let current = if dimmed { s.screen.restore.unwrap_or(0) } else { s.screen.value };
        let next = if on_battery {
            let limit = limit.clamp(MIN, 100);
            if current <= limit {
                return None;
            }
            s.plugged = Some(current);
            limit
        } else {
            current.max(s.plugged.take()?)
        };
        if dimmed {
            s.screen.restore = Some(next);
            return None;
        }
        Some(next)
    });
    if let Some(value) = next {
        set(Kind::Screen, value);
    }
}

fn osd_level(kind: Kind) -> Option<osd::Level> {
    level(kind, |l| {
        let device = l.device.as_ref().filter(|_| l.known)?;
        let max = if kind == Kind::Screen { 100 } else { device.max };
        let (header, icon) = if kind == Kind::Screen { ("Displays", "brightness") } else { ("Keyboard", "keyboard") };
        let text = if l.value == 0 { "Off".into() } else { format!("{}%", (l.value as f64 * 100.0 / max as f64).round()) };
        Some(osd::Level { header: header.into(), header_icon: icon.into(), icon: icon.into(), value: l.value as f32, maximum: max as f32, text })
    })
}

fn steps(max: u32) -> Vec<SharedString> {
    let named: [&[&str]; 3] = [&["Off", "On"], &["Off", "Low", "High"], &["Off", "Low", "Medium", "High"]];
    let names = (max as usize).checked_sub(1).and_then(|i| named.get(i)).copied().unwrap_or_default();
    let percent = |i| if i == 0 { "Off".into() } else { format!("{}%", (i as f64 * 100.0 / max as f64).round()) };
    (0..=max).map(|i| names.get(i as usize).map_or_else(|| percent(i), |n| n.to_string()).into()).collect()
}

fn view(s: &State) -> (BacklightState, Vec<SharedString>) {
    let kb_max = s.keyboard.device.as_ref().map_or(0, |d| d.max);
    let state = BacklightState {
        available: s.screen.device.is_some(),
        brightness: s.screen.value as f32,
        keyboard_max: kb_max as i32,
        keyboard_level: s.keyboard.value,
    };
    let kb_steps = if kb_max > 0 { steps(kb_max) } else { Vec::new() };
    (state, kb_steps)
}

fn publish() {
    let (state, kb_steps) = STATE.with(|s| view(&s.borrow()));
    KB_STEPS.with(|m| sync_rows(m, kb_steps));
    windows::publish("display.backlight", move |w| w.global::<crate::Display>().set_backlight(state.clone()));
    super::publish_bar();
}

pub fn command(args: &str) -> Option<String> {
    let screen = available();
    let mut words = args.split_whitespace();
    Some(match (words.next().unwrap_or("get"), words.next()) {
        ("up" | "down", None) if !screen => String::new(),
        ("get" | "set", _) if !screen => "error: no backlight here".into(),
        ("get", None) => level(Kind::Screen, |l| l.value).to_string(),
        (dir @ ("up" | "down"), None) => {
            let direction = if dir == "up" { 1 } else { -1 };
            let _ = slint::spawn_local(async move {
                read_now(Kind::Screen).await;
                step(direction);
                osd::show_level("brightness");
            });
            String::new()
        }
        ("set", Some(n)) => {
            set(Kind::Screen, n.trim_end_matches('%').parse().ok()?);
            osd::show_level("brightness");
            String::new()
        }
        ("keyboard", None) if level(Kind::Keyboard, |l| l.device.is_some()) => {
            let _ = slint::spawn_local(async {
                read_now(Kind::Keyboard).await;
                let (now, max) = level(Kind::Keyboard, |l| (l.value, l.device.as_ref().map_or(0, |d| d.max as i32)));
                set(Kind::Keyboard, if now >= max { 0 } else { now + 1 });
                osd::show_level("keyboard");
            });
            String::new()
        }
        ("keyboard", None) => String::new(),
        _ => return None,
    })
}

pub fn describe() -> String {
    STATE.with(|s| {
        let s = s.borrow();
        let one =
            |l: &Level| l.device.as_ref().map_or_else(|| "none".into(), |d| format!("{} max={} value={} restore={:?}", d.name, d.max, l.value, l.restore));
        format!("screen=({}), keyboard=({}), dimmed={}, plugged={:?}, uevents={}", one(&s.screen), one(&s.keyboard), s.dimmed, s.plugged, s.uevents.is_some())
    })
}

fn uevents() -> std::io::Result<Async<OwnedFd>> {
    let fd = unsafe { libc::socket(libc::AF_NETLINK, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK, libc::NETLINK_KOBJECT_UEVENT) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    addr.nl_family = libc::AF_NETLINK as u16;
    addr.nl_groups = 1;
    let size = std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t;
    if unsafe { libc::bind(fd.as_raw_fd(), (&raw const addr).cast(), size) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Async::new(fd)
}

/// The start of the kernel's change uevent for a device: `change@<devpath>\0`. Reads sysfs.
fn uevent_prefix(device: &Device) -> Option<Vec<u8>> {
    let canonical = std::fs::canonicalize(device.dir()).ok()?;
    let devpath = canonical.strip_prefix("/sys").ok()?;
    let mut prefix = format!("change@/{}", devpath.display()).into_bytes();
    prefix.push(0);
    Some(prefix)
}

fn follow(prefixes: Vec<(Kind, Vec<u8>)>) -> Option<core::Task> {
    if prefixes.is_empty() {
        return None;
    }
    let socket = uevents().map_err(|e| eprintln!("speshell: brightness: uevents: {e}")).ok()?;
    Some(core::spawn(async move {
        let mut buf = [0u8; 2048];
        while socket.readable().await.is_ok() {
            let mut matched: Vec<Kind> = Vec::new();
            loop {
                let n = unsafe { libc::recv(socket.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT) };
                if n <= 0 {
                    break;
                }
                let event = &buf[..n as usize];
                for (kind, prefix) in &prefixes {
                    if event.starts_with(prefix) && !matched.contains(kind) {
                        matched.push(*kind);
                    }
                }
            }
            for kind in matched {
                reread(kind);
            }
        }
    }))
}

fn find() {
    let wanted = settings::get().backlight.device.clone();
    if STATE.with(|s| s.borrow_mut().wanted.replace(wanted.clone())).as_ref() == Some(&wanted) {
        return;
    }
    let _ = slint::spawn_local(async move {
        let looked = wanted.clone();
        let (screen, keyboard, prefixes) = blocking::unblock(move || {
            let screen = Device::find("backlight", &looked, |_| true);
            let keyboard = Device::find("leds", "", |n| n.ends_with("kbd_backlight"));
            let prefixes: Vec<(Kind, Vec<u8>)> =
                [(Kind::Screen, &screen), (Kind::Keyboard, &keyboard)].into_iter().filter_map(|(kind, d)| Some((kind, uevent_prefix(d.as_ref()?)?))).collect();
            (screen, keyboard, prefixes)
        })
        .await;
        if !wanted.is_empty() && screen.as_ref().is_none_or(|d| d.name != wanted) {
            eprintln!("speshell: the configured backlight device '{wanted}' was not found");
        }
        let uevents = follow(prefixes);
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.screen = Level { device: screen, ..Level::default() };
            s.keyboard = Level { device: keyboard, ..Level::default() };
            s.uevents = uevents;
        });
        publish();
        refresh();
    });
}

pub fn start() {
    let kb_steps = KB_STEPS.with(Rc::clone);
    windows::publish("display.backlight.lists", move |w| {
        w.global::<crate::Display>().set_keyboard_steps(ModelRc::from(kb_steps.clone()));
    });
    for kind in [Kind::Screen, Kind::Keyboard] {
        osd::register_level(kind.key(), move || osd_level(kind), move |value| set(kind, value.round() as i32));
    }
    settings::on_change(|_| find());
    find();
}
