//! The displays' brightness and the keyboard's light. A laptop's own go through sysfs and logind's
//! `Session.SetBrightness`, with a netlink uevent watcher for changes from outside; an external
//! monitor takes its own over the cable (`ddc`).

use std::{
    cell::RefCell,
    collections::BTreeMap,
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use async_io::Async;
use slint::{ModelRc, SharedString, VecModel};

use super::{ddc, monitors};
use crate::BacklightState;
use crate::components::sync_rows;
use crate::core::{self, Coalesce, bus, compositor, settings, windows};
use crate::notifications::osd;
use crate::platform;

/// How long a monitor's level is taken to be what it was set to, as asking is slow.
const FRESH: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// The laptop's own.
    Screen,
    Keyboard,
    /// The external monitor on this output.
    Monitor(String),
}

impl Kind {
    fn key(&self) -> &'static str {
        if *self == Kind::Keyboard { "keyboard" } else { "brightness" }
    }

    /// The lowest level: the laptop's display goes dark below it, a monitor has a lowest of its own.
    fn min(&self) -> i32 {
        if *self == Kind::Screen { 5 } else { 0 }
    }
}

#[derive(Clone, Debug)]
enum At {
    Sys { subsystem: &'static str, name: String },
    Wire(ddc::Wire),
}

#[derive(Clone, Debug)]
struct Device {
    at: At,
    max: u32,
}

impl Device {
    fn find(subsystem: &'static str, wanted: &str, fits: impl Fn(&str) -> bool) -> Option<Device> {
        let entries = std::fs::read_dir(format!("/sys/class/{subsystem}")).ok()?;
        let mut names: Vec<String> = entries.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| fits(n)).collect();
        names.sort();
        let name = names.iter().find(|n| *n == wanted).or(names.first())?.clone();
        let max = std::fs::read_to_string(format!("/sys/class/{subsystem}/{name}/max_brightness")).ok()?.trim().parse().ok().filter(|m| *m > 0)?;
        Some(Device { at: At::Sys { subsystem, name }, max })
    }

    fn name(&self) -> String {
        match &self.at {
            At::Sys { name, .. } => name.clone(),
            At::Wire(wire) => format!("{wire:?}"),
        }
    }

    /// Where it is in sysfs.
    fn dir(&self) -> Option<PathBuf> {
        let At::Sys { subsystem, name } = &self.at else { return None };
        Some(PathBuf::from(format!("/sys/class/{subsystem}/{name}")))
    }

    /// Its level now; slow, for a thread.
    fn read(&self) -> io::Result<u32> {
        match (&self.at, self.dir()) {
            (At::Wire(wire), _) => Ok(wire.read()?.0),
            (_, Some(dir)) => std::fs::read_to_string(dir.join("brightness"))?.trim().parse().map_err(io::Error::other),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }
}

#[derive(Default)]
struct Level {
    device: Option<Device>,
    value: i32,
    known: bool,
    wanted: Option<u32>,
    writing: bool,
    /// When it was last set or read.
    touched: Option<Instant>,
    read_coalesce: Coalesce,
    restore: Option<i32>,
}

impl Level {
    fn value_of(&self, kind: &Kind, raw: u32) -> i32 {
        let max = self.device.as_ref().map_or(1, |d| d.max);
        match kind {
            Kind::Keyboard => raw.min(max) as i32,
            _ => ((raw as f64 * 100.0 / max as f64).round() as i32).clamp(0, 100),
        }
    }

    fn clamp(&self, kind: &Kind, value: i32) -> i32 {
        match kind {
            Kind::Keyboard => value.clamp(0, self.device.as_ref().map_or(0, |d| d.max as i32)),
            _ => value.clamp(kind.min(), 100),
        }
    }

    fn raw(&self, kind: &Kind, value: i32) -> u32 {
        let max = self.device.as_ref().map_or(1, |d| d.max);
        match kind {
            Kind::Keyboard => value as u32,
            _ => (value as f64 * max as f64 / 100.0).round() as u32,
        }
    }
}

#[derive(Default)]
struct State {
    screen: Level,
    keyboard: Level,
    /// The external monitors that take commands, by output.
    monitors: BTreeMap<String, Level>,
    looking: Coalesce,
    dimmed: bool,
    plugged: Option<i32>,
    wanted: Option<String>,
    uevents: Option<core::Task>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static KB_STEPS: Rc<VecModel<SharedString>> = Rc::new(VecModel::default());
}

/// None for a monitor that went.
fn level<T>(kind: &Kind, f: impl FnOnce(&mut Level) -> T) -> Option<T> {
    STATE.with(|s| {
        let s = &mut *s.borrow_mut();
        Some(f(match kind {
            Kind::Screen => &mut s.screen,
            Kind::Keyboard => &mut s.keyboard,
            Kind::Monitor(output) => s.monitors.get_mut(output)?,
        }))
    })
}

fn has(kind: &Kind) -> bool {
    level(kind, |l| l.device.is_some()) == Some(true)
}

/// What sets the brightness of the display on an output.
fn of(output: &str) -> Option<Kind> {
    let own = || monitors::internal(output) || platform::outputs().len() <= 1;
    Some(Kind::Monitor(output.into())).filter(has).or_else(|| Some(Kind::Screen).filter(|k| has(k) && own()))
}

/// What the keys and the bar set: the display in use, or else one that can be.
fn current() -> Option<Kind> {
    let any = || STATE.with(|s| s.borrow().monitors.keys().next().cloned()).map(Kind::Monitor);
    of(&compositor::focused_output()).or_else(|| Some(Kind::Screen).filter(has)).or_else(any)
}

/// What the panel sets: the display it is on.
fn shown() -> Option<Kind> {
    monitors::selected().map_or_else(current, |(output, on)| of(&output).filter(|_| on))
}

pub fn available() -> bool {
    current().is_some()
}

pub fn set(kind: &Kind, value: i32) {
    let start = level(kind, |l| {
        l.device.as_ref()?;
        l.value = l.clamp(kind, value);
        l.wanted = Some(l.raw(kind, l.value));
        l.touched = Some(Instant::now());
        Some(!std::mem::replace(&mut l.writing, true))
    });
    let Some(start) = start.flatten() else { return };
    osd::quiet(kind.key());
    publish();
    if start {
        let _ = slint::spawn_local(write(kind.clone()));
    }
}

/// Sets the display the panel is on.
pub fn set_shown(percent: f32) {
    if let Some(kind) = shown() {
        set(&kind, percent.round() as i32);
    }
}

async fn write(kind: Kind) {
    while let Some((device, raw)) = level(&kind, |l| Some((l.device.clone()?, l.wanted.take()?))).flatten() {
        if let Err(e) = set_brightness(&device, raw).await {
            eprintln!("speshell: brightness: {}: {e}", device.name());
        }
    }
    level(&kind, |l| l.writing = false);
    reread(&kind);
}

async fn set_brightness(device: &Device, raw: u32) -> zbus::Result<()> {
    let (subsystem, name) = match &device.at {
        At::Sys { subsystem, name } => (*subsystem, name.as_str()),
        At::Wire(wire) => {
            let wire = wire.clone();
            return Ok(blocking::unblock(move || wire.write(raw)).await?);
        }
    };
    let session = crate::power::session::session();
    if session.is_empty() {
        return Err(zbus::Error::Failure("no logind session".into()));
    }
    let conn = bus::system().await?;
    bus::call(&conn, "org.freedesktop.login1", &session, "org.freedesktop.login1.Session", "SetBrightness", &(subsystem, name, raw)).await
}

async fn read_now(kind: &Kind) {
    let monitor = matches!(kind, Kind::Monitor(_));
    let device = level(kind, |l| l.device.clone().filter(|_| !monitor || !l.writing && l.touched.is_none_or(|at| at.elapsed() > FRESH)));
    let Some(device) = device.flatten() else { return };
    let Ok(raw) = blocking::unblock(move || device.read()).await else { return };
    let read = level(kind, |l| {
        let (value, before) = (l.value_of(kind, raw), l.value);
        let first = !std::mem::replace(&mut l.known, true);
        if !l.writing && l.wanted.is_none() {
            l.value = value;
            l.touched = Some(Instant::now());
        }
        (value, before, first)
    });
    let Some((value, before, first)) = read else { return };
    // Nothing tells of a monitor's own buttons, so its news is old by the time it is read.
    if !monitor && osd::changed(kind.key(), Some(value as f64)) {
        osd::show_level(kind.key(), Some(before as f32));
    }
    publish();
    if first && *kind == Kind::Screen {
        power_source_changed();
    }
}

fn reread(kind: &Kind) {
    level(kind, |l| {
        if l.device.is_some() {
            let kind = kind.clone();
            l.read_coalesce.run(move || {
                let kind = kind.clone();
                async move { read_now(&kind).await }
            });
        }
    });
}

pub fn refresh() {
    let monitors: Vec<Kind> = STATE.with(|s| s.borrow().monitors.keys().cloned().map(Kind::Monitor).collect());
    for kind in [Kind::Screen, Kind::Keyboard].iter().chain(&monitors) {
        reread(kind);
    }
    look();
}

/// Finds the external monitors that take commands, asking again those that didn't answer.
fn look() {
    let looking = || async {
        let outputs: Vec<String> = platform::outputs().into_iter().filter(|o| !monitors::internal(o)).collect();
        let new: Vec<String> = STATE.with(|s| {
            let known = &mut s.borrow_mut().monitors;
            known.retain(|output, _| outputs.contains(output));
            outputs.into_iter().filter(|o| !known.contains_key(o)).collect()
        });
        for output in new {
            let asked = output.clone();
            if let Some((wire, raw, max)) = blocking::unblock(move || ddc::find(&asked)).await {
                let mut level = Level { device: Some(Device { at: At::Wire(wire), max }), known: true, touched: Some(Instant::now()), ..Level::default() };
                level.value = level.value_of(&Kind::Monitor(output.clone()), raw);
                STATE.with(|s| s.borrow_mut().monitors.insert(output, level));
            }
        }
        publish();
    };
    STATE.with(|s| s.borrow().looking.run(looking));
}

fn value(kind: &Kind) -> i32 {
    level(kind, |l| l.value).unwrap_or_default()
}

fn step(direction: i32) {
    let Some(kind) = current() else { return };
    set(&kind, value(&kind) + direction.signum() * 5);
}

/// Idling dims the laptop. A monitor may keep each change in memory that wears, and it is
/// turned off soon after.
pub fn dim(on: bool) {
    if STATE.with(|s| std::mem::replace(&mut s.borrow_mut().dimmed, on)) == on {
        return;
    }
    for kind in [Kind::Screen, Kind::Keyboard] {
        let next = level(&kind, |l| {
            l.device.as_ref()?;
            if !on {
                return l.restore.take();
            }
            (l.value > kind.min()).then(|| {
                l.restore = Some(l.value);
                if kind == Kind::Screen { (l.value as f64 / 4.0).round() as i32 } else { 0 }
            })
        });
        if let Some(value) = next.flatten() {
            set(&kind, value);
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
            let limit = limit.clamp(Kind::Screen.min(), 100);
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
        set(&Kind::Screen, value);
    }
}

fn osd_level(kind: &Kind) -> Option<osd::Level> {
    level(kind, |l| {
        let device = l.device.as_ref().filter(|_| l.known)?;
        let (header, icon, max) = if *kind == Kind::Keyboard { ("Keyboard", "keyboard", device.max) } else { ("Displays", "brightness", 100) };
        let text = if l.value == 0 { "Off".into() } else { format!("{}%", (l.value as f64 * 100.0 / max as f64).round()) };
        Some(osd::Level { header: header.into(), icon: icon.into(), value: l.value as f32, maximum: max as f32, text })
    })
    .flatten()
}

fn steps(max: u32) -> Vec<SharedString> {
    let named: [&[&str]; 3] = [&["Off", "On"], &["Off", "Low", "High"], &["Off", "Low", "Medium", "High"]];
    let names = (max as usize).checked_sub(1).and_then(|i| named.get(i)).copied().unwrap_or_default();
    let percent = |i| if i == 0 { "Off".into() } else { format!("{}%", (i as f64 * 100.0 / max as f64).round()) };
    (0..=max).map(|i| names.get(i as usize).map_or_else(|| percent(i), |n| n.to_string()).into()).collect()
}

pub fn publish() {
    let shown = shown();
    let (kb_max, kb_level) = level(&Kind::Keyboard, |l| (l.device.as_ref().map_or(0, |d| d.max), l.value)).unwrap_or_default();
    let state = BacklightState {
        shown_available: shown.is_some(),
        shown_brightness: shown.as_ref().and_then(|k| level(k, |l| l.value)).unwrap_or_default() as f32,
        shown_minimum: shown.as_ref().map_or(0, Kind::min) as f32,
        keyboard_max: kb_max as i32,
        keyboard_level: kb_level,
    };
    KB_STEPS.with(|m| sync_rows(m, if kb_max > 0 { steps(kb_max) } else { Vec::new() }));
    windows::publish("display.backlight", move |w| w.global::<crate::Display>().set_backlight(state.clone()));
    super::publish_bar();
}

pub fn command(args: &str) -> Option<String> {
    let current = current();
    let mut words = args.split_whitespace();
    Some(match (words.next().unwrap_or("get"), words.next(), current) {
        ("up" | "down", None, None) => String::new(),
        ("get" | "set", _, None) => "error: no display here lets its brightness be set".into(),
        ("get", None, Some(kind)) => value(&kind).to_string(),
        (dir @ ("up" | "down"), None, Some(kind)) => {
            let direction = if dir == "up" { 1 } else { -1 };
            let _ = slint::spawn_local(async move {
                read_now(&kind).await;
                let before = value(&kind);
                step(direction);
                osd::show_level("brightness", Some(before as f32));
            });
            String::new()
        }
        ("set", Some(n), Some(kind)) => {
            let before = value(&kind);
            set(&kind, n.trim_end_matches('%').parse().ok()?);
            osd::show_level("brightness", Some(before as f32));
            String::new()
        }
        ("keyboard", None, _) if has(&Kind::Keyboard) => {
            let _ = slint::spawn_local(async {
                read_now(&Kind::Keyboard).await;
                let (now, max) = level(&Kind::Keyboard, |l| (l.value, l.device.as_ref().map_or(0, |d| d.max as i32))).unwrap_or_default();
                set(&Kind::Keyboard, if now >= max { 0 } else { now + 1 });
                osd::show_level("keyboard", Some(now as f32));
            });
            String::new()
        }
        ("keyboard", None, _) => String::new(),
        _ => return None,
    })
}

pub fn describe() -> String {
    STATE.with(|s| {
        let s = s.borrow();
        let one =
            |l: &Level| l.device.as_ref().map_or_else(|| "none".into(), |d| format!("{} max={} value={} restore={:?}", d.name(), d.max, l.value, l.restore));
        let monitors: Vec<String> = s.monitors.iter().map(|(output, l)| format!("{output}: {}", one(l))).collect();
        format!(
            "screen=({}), keyboard=({}), monitors=[{}], dimmed={}, plugged={:?}, uevents={}",
            one(&s.screen),
            one(&s.keyboard),
            monitors.join("; "),
            s.dimmed,
            s.plugged,
            s.uevents.is_some()
        )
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
    let canonical = std::fs::canonicalize(device.dir()?).ok()?;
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
                        matched.push(kind.clone());
                    }
                }
            }
            for kind in matched {
                reread(&kind);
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
        if !wanted.is_empty() && screen.as_ref().is_none_or(|d| d.name() != wanted) {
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
    osd::register_level("brightness", || osd_level(&current()?), |value| _ = current().map(|kind| set(&kind, value.round() as i32)));
    osd::register_level("keyboard", || osd_level(&Kind::Keyboard), |value| set(&Kind::Keyboard, value.round() as i32));
    platform::on_outputs_changed(look);
    compositor::on_focus_changed(publish);
    settings::on_change(|_| find());
    find();
}
