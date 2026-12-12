//! The screen's backlight and the keyboard's: read from sysfs, written through logind's
//! Session.SetBrightness, which needs no process and no udev rule. The kernel announces each
//! change of a backlight with a uevent, which a netlink socket filtered to this one device
//! hears, so a change from the brightness keys or another tool shows the OSD without polling.
//! The keyboard's LEDs send none: they are read again when the panel opens and when a
//! brightness command runs. Idling dims both, and unplugging lowers the screen to [Backlight]
//! batteryPercent until plugged in. A machine without them shows none of it.

use std::{
    cell::RefCell,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::PathBuf,
};

use async_io::Async;
use slint::{ModelRc, SharedString, VecModel};

use crate::core::{self, bus, settings, windows};
use crate::notifications::osd;

/// The dimmest the screen is set to.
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
    /// `wanted`, or the first that `fits`, by name.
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

/// One of the two: the screen in percent, the keyboard in its firmware's steps.
#[derive(Default)]
struct Level {
    device: Option<Device>,
    value: i32,
    known: bool,
    /// What waits to be written, and whether a write is out.
    wanted: Option<u32>,
    writing: bool,
    reading: bool,
    read_due: bool,
    /// While dimmed: the level to come back to.
    restore: Option<i32>,
}

impl Level {
    fn value_of(&self, kind: Kind, raw: u32) -> i32 {
        let max = self.device.as_ref().map_or(1, |d| d.max);
        match kind {
            Kind::Screen => ((raw as f64 * 100.0 / max as f64).round() as i32).clamp(0, 100),
            Kind::Keyboard => (raw.min(max)) as i32,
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
    /// On battery: the screen's level to come back to once plugged in.
    plugged: Option<i32>,
    /// [Backlight] device as last looked for, and what hears the screen's uevents.
    wanted: Option<String>,
    uevents: Option<core::Task>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn level<T>(kind: Kind, f: impl FnOnce(&mut Level) -> T) -> T {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        f(if kind == Kind::Screen { &mut s.screen } else { &mut s.keyboard })
    })
}

/// Whether there is a screen backlight.
pub fn available() -> bool {
    level(Kind::Screen, |l| l.device.is_some())
}

/// Sets a level at once, and writes it: one write out at a time, the latest level next, and
/// a read after the last.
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

/// Reads a level now, off the loop: a backlight read may wait on the firmware or a monitor's
/// DDC/CI.
async fn read_now(kind: Kind) {
    let Some(device) = level(kind, |l| l.device.clone()) else { return };
    let path = device.dir().join("brightness");
    let Some(raw) = blocking::unblock(move || std::fs::read_to_string(path).ok()?.trim().parse::<u32>().ok()).await else { return };
    let (value, first) = level(kind, |l| {
        let value = l.value_of(kind, raw);
        let first = !std::mem::replace(&mut l.known, true);
        // A read while a newer level waits to be written would pull a dragged slider back;
        // the read after the last write settles it.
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

/// Reads a level again; asked while it reads, it reads once more after.
fn reread(kind: Kind) {
    let start = level(kind, |l| {
        l.read_due = l.device.is_some();
        l.read_due && !std::mem::replace(&mut l.reading, true)
    });
    if start {
        let _ = slint::spawn_local(async move {
            while level(kind, |l| std::mem::take(&mut l.read_due)) {
                read_now(kind).await;
            }
            level(kind, |l| l.reading = false);
        });
    }
}

/// Reads both again, as the panel opens.
pub fn refresh() {
    reread(Kind::Screen);
    reread(Kind::Keyboard);
}

/// A step of 5 % up (1) or down (-1), from the bar's wheel.
pub fn step(direction: i32) {
    let value = level(Kind::Screen, |l| l.value);
    set(Kind::Screen, value + direction.signum() * 5);
}

/// Dims the screen to a quarter and turns the keyboard's backlight off while idle; back as
/// they were on input.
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

/// Unplugged, the screen goes down to [Backlight] batteryPercent if above it; plugged in, it
/// comes back, unless turned up past that on battery. While dimmed, this moves the level
/// undimming comes back to.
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

/// The keyboard's steps by name: a few firmware steps have words, more have percents.
fn steps(max: u32) -> Vec<SharedString> {
    let named: [&[&str]; 3] = [&["Off", "On"], &["Off", "Low", "High"], &["Off", "Low", "Medium", "High"]];
    let names = (max as usize).checked_sub(1).and_then(|i| named.get(i)).copied().unwrap_or_default();
    let percent = |i| if i == 0 { "Off".into() } else { format!("{}%", (i as f64 * 100.0 / max as f64).round()) };
    (0..=max).map(|i| names.get(i as usize).map_or_else(|| percent(i), |n| n.to_string()).into()).collect()
}

fn publish() {
    let (screen, percent, kb_max, kb_level) = STATE.with(|s| {
        let s = s.borrow();
        (s.screen.device.is_some(), s.screen.value, s.keyboard.device.as_ref().map_or(0, |d| d.max), s.keyboard.value)
    });
    windows::publish("display.backlight", move |w| {
        let g = w.global::<crate::Display>();
        g.set_backlight(screen);
        g.set_brightness(percent as f32);
        g.set_keyboard_max(kb_max as i32);
        g.set_keyboard_level(kb_level);
        g.set_keyboard_steps(ModelRc::new(VecModel::from(steps(kb_max))));
    });
    super::publish_bar();
}

/// `msg brightness`, for the laptop's keys: each change shows the OSD.
pub fn command(args: &str) -> String {
    let screen = available();
    let mut words = args.split_whitespace();
    match (words.next().unwrap_or("get"), words.next()) {
        // A key does nothing where there is no backlight, as with Speshell.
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
        ("set", Some(n)) => match n.trim_end_matches('%').parse() {
            Ok(n) => {
                set(Kind::Screen, n);
                osd::show_level("brightness");
                String::new()
            }
            Err(_) => format!("error: not a percent: {n}"),
        },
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
        _ => "usage: brightness [get|up|down|set PERCENT|keyboard]".into(),
    }
}

pub fn describe() -> String {
    STATE.with(|s| {
        let s = s.borrow();
        let one =
            |l: &Level| l.device.as_ref().map_or_else(|| "none".to_string(), |d| format!("{} max={} value={} restore={:?}", d.name, d.max, l.value, l.restore));
        format!("screen=({}), keyboard=({}), dimmed={}, plugged={:?}, uevents={}", one(&s.screen), one(&s.keyboard), s.dimmed, s.plugged, s.uevents.is_some())
    })
}

/// A socket filter that passes only messages beginning with `header`: classic BPF, comparing
/// four bytes at a time, then the rest one by one. None when too long to jump over.
fn only(header: &[u8]) -> Option<Vec<libc::sock_filter>> {
    let words = header.len() / 4;
    let checks: Vec<(u32, u32, u32)> = (0..words)
        .map(|i| (libc::BPF_W, i as u32 * 4, u32::from_be_bytes(header[i * 4..i * 4 + 4].try_into().unwrap_or_default())))
        .chain((words * 4..header.len()).map(|i| (libc::BPF_B, i as u32, header[i] as u32)))
        .collect();
    let n = checks.len();
    if 2 * n > 256 {
        return None;
    }
    let op = |code: u32, jf: usize, k: u32| libc::sock_filter { code: code as u16, jt: 0, jf: jf as u8, k };
    let mut prog: Vec<libc::sock_filter> = checks
        .iter()
        .enumerate()
        .flat_map(|(j, &(size, offset, value))| {
            [op(libc::BPF_LD | size | libc::BPF_ABS, 0, offset), op(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 2 * (n - j) - 1, value)]
        })
        .collect();
    prog.push(op(libc::BPF_RET | libc::BPF_K, 0, u32::MAX));
    prog.push(op(libc::BPF_RET | libc::BPF_K, 0, 0));
    Some(prog)
}

/// The kernel's uevents that begin with `header`. Only a privileged process can send on that
/// group, so none comes from a client.
fn uevents(header: &str) -> std::io::Result<Async<OwnedFd>> {
    let fd = unsafe { libc::socket(libc::AF_NETLINK, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK, libc::NETLINK_KOBJECT_UEVENT) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut header = header.as_bytes().to_vec();
    header.push(0);
    if let Some(prog) = only(&header) {
        let fprog = libc::sock_fprog { len: prog.len() as u16, filter: prog.as_ptr() as *mut libc::sock_filter };
        let size = std::mem::size_of::<libc::sock_fprog>() as libc::socklen_t;
        if unsafe { libc::setsockopt(fd.as_raw_fd(), libc::SOL_SOCKET, libc::SO_ATTACH_FILTER, (&raw const fprog).cast(), size) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    addr.nl_family = libc::AF_NETLINK as u16;
    addr.nl_groups = 1;
    let size = std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t;
    if unsafe { libc::bind(fd.as_raw_fd(), (&raw const addr).cast(), size) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Async::new(fd)
}

/// Follows the screen's backlight through the kernel's change uevents for its device.
fn follow(device: &Device) -> Option<core::Task> {
    let canonical = std::fs::canonicalize(device.dir()).ok()?;
    let devpath = canonical.strip_prefix("/sys").ok()?;
    let socket = uevents(&format!("change@/{}", devpath.display())).map_err(|e| eprintln!("speshell: brightness: uevents: {e}")).ok()?;
    Some(core::spawn(async move {
        let mut buf = [0u8; 2048];
        while socket.readable().await.is_ok() {
            while unsafe { libc::recv(socket.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT) } > 0 {}
            reread(Kind::Screen);
        }
    }))
}

/// Finds the backlights ([Backlight] device, or the first; the first keyboard LED), off the
/// loop, and reads them.
fn find() {
    let wanted = settings::get().backlight.device.clone();
    if STATE.with(|s| s.borrow_mut().wanted.replace(wanted.clone())).as_ref() == Some(&wanted) {
        return;
    }
    let _ = slint::spawn_local(async move {
        let looked = wanted.clone();
        let (screen, keyboard) =
            blocking::unblock(move || (Device::find("backlight", &looked, |_| true), Device::find("leds", "", |n| n.ends_with("kbd_backlight")))).await;
        if !wanted.is_empty() && screen.as_ref().is_none_or(|d| d.name != wanted) {
            eprintln!("speshell: the configured backlight device '{wanted}' was not found");
        }
        let uevents = screen.as_ref().and_then(follow);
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
    for kind in [Kind::Screen, Kind::Keyboard] {
        osd::register_level(kind.key(), move || osd_level(kind), move |value| set(kind, value.round() as i32));
    }
    settings::on_change(|_| find());
    find();
}
