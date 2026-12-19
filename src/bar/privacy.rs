//! The bar's privacy item, shown while apps record from a microphone or a camera or watch
//! the screen, and naming them on hover. Sound reports its capture streams, inotify follows
//! the camera nodes and PipeWire's registry the screen shares, so nothing runs while nothing
//! changes.

use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::OsStr,
    os::{fd::OwnedFd, unix::ffi::OsStrExt},
    path::Path,
    rc::Rc,
    time::Duration,
};

use async_io::Async;
use slint::SharedString;

use crate::core::{ipc, pipewire, watch, windows};
use crate::launcher::apps;

#[derive(Default)]
struct State {
    microphone: Vec<String>,
    camera: Vec<String>,
    /// Who watches a shared screen, None while none is.
    screen: Option<Vec<String>>,
    /// What people call each app, looked up once.
    names: HashMap<String, String>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// The desktop entry's name for the first of `ids` that has one, else the first id.
fn label(ids: &[&str]) -> Option<String> {
    let ids: Vec<&str> = ids.iter().map(|id| id.trim()).filter(|id| !id.is_empty()).collect();
    let key = ids.join("\n");
    if let Some(name) = with(|s| s.names.get(&key).cloned()) {
        return Some(name);
    }
    let name = ids.iter().find_map(|id| apps::entry_for(id)).map(|app| app.name).or_else(|| ids.first().map(|id| id.to_string()))?;
    with(|s| s.names.insert(key, name.clone()));
    Some(name)
}

fn labels<'a>(each: impl Iterator<Item = Vec<&'a str>>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in each.filter_map(|ids| label(&ids)) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn summary() -> String {
    let named = |who: &[String]| (!who.is_empty()).then(|| who.join(", "));
    with(|s| {
        let screen = s.screen.as_deref().map(|who| named(who).unwrap_or_else(|| "shared".into()));
        [("Microphone", named(&s.microphone)), ("Camera", named(&s.camera)), ("Screen", screen)]
            .into_iter()
            .filter_map(|(what, who)| Some(format!("{what}: {}", who?)))
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn update(f: impl FnOnce(&mut State) -> bool) {
    if !with(f) {
        return;
    }
    let (microphone, camera, screen) = with(|s| (!s.microphone.is_empty(), !s.camera.is_empty(), s.screen.is_some()));
    let summary = SharedString::from(summary());
    windows::publish("privacy", move |w| {
        crate::slint_set!(w.global::<crate::Privacy>(),
            set_microphone => microphone, set_camera => camera, set_screen => screen, set_summary => summary.clone());
    });
}

/// The apps recording from a microphone: each stream's binary and app name, either may be empty.
pub fn set_microphone(streams: Vec<[String; 2]>) {
    let names = labels(streams.iter().map(|[binary, name]| vec![binary.as_str(), name.as_str()]));
    update(|s| {
        let changed = s.microphone != names;
        s.microphone = names;
        changed
    });
}

fn is_camera(name: &OsStr) -> bool {
    name.as_bytes().strip_prefix(b"video").is_some_and(|n| !n.is_empty() && n.iter().all(u8::is_ascii_digit))
}

/// The apps holding a camera open. Only the user's own processes can be read, which covers
/// the apps on this desktop; PipeWire holds it for the apps that ask it for video.
fn camera_users() -> Vec<String> {
    let holds = |pid: &Path| {
        let camera = |to: &Path| to.parent() == Some(Path::new("/dev")) && to.file_name().is_some_and(is_camera);
        std::fs::read_dir(pid.join("fd")).into_iter().flatten().flatten().any(|fd| std::fs::read_link(fd.path()).is_ok_and(|to| camera(&to)))
    };
    let comms: Vec<String> = std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|p| p.file_name().as_bytes().iter().all(u8::is_ascii_digit) && holds(&p.path()))
        .filter_map(|p| std::fs::read_to_string(p.path().join("comm")).ok())
        .map(|comm| if comm.trim() == "pipewire" { "an app through PipeWire".into() } else { comm.trim().to_string() })
        .collect();
    labels(comms.iter().map(|comm| vec![comm.as_str()]))
}

const DEV: &str = "/dev";
const USE: u32 = libc::IN_OPEN | libc::IN_CLOSE_WRITE | libc::IN_CLOSE_NOWRITE;

/// Follows /dev for cameras coming and going, and each camera for opens and closes.
fn watch_cameras() {
    let Some(fd) = watch::inotify().filter(|fd| watch::add(fd, Path::new(DEV), libc::IN_CREATE | libc::IN_DELETE | libc::IN_ONLYDIR)) else { return };
    for entry in std::fs::read_dir(DEV).into_iter().flatten().flatten().filter(|e| is_camera(&e.file_name())) {
        watch::add(&fd, &entry.path(), USE);
    }
    let fd = Rc::new(fd);
    slint::Timer::single_shot(Duration::from_millis(150), move || settle(fd, (0, true)));
}

/// How many more cameras a batch of events leaves open, and whether one came or went.
type Tally = (i32, bool);

fn tally(fd: &Async<OwnedFd>, events: &[u8], (opened, changed): &mut Tally) {
    for (mask, name) in watch::events(events) {
        match name {
            Some(name) if is_camera(name) => {
                *changed = true;
                if mask & libc::IN_CREATE != 0 {
                    watch::add(fd, &Path::new(DEV).join(name), USE);
                }
            }
            Some(_) => {}
            None if mask & libc::IN_OPEN != 0 => *opened += 1,
            None if mask & (libc::IN_CLOSE_WRITE | libc::IN_CLOSE_NOWRITE) != 0 => *opened -= 1,
            None => *changed |= mask & libc::IN_Q_OVERFLOW != 0,
        }
    }
}

/// Waits for the cameras' next events, then takes all that come within 150 ms as one batch.
/// Apps probing the cameras open and close them in bursts, as Discord's VideoDevicePoll
/// thread does twice every three seconds; that costs one wakeup and a timer, and only a batch
/// that leaves a different number open can change who uses one.
fn wait(fd: Rc<Async<OwnedFd>>) {
    let _ = slint::spawn_local(async move {
        let mut buf = [0u8; 4096];
        let Some(n) = watch::read(&fd, &mut buf).await else { return };
        let mut seen = (0, false);
        tally(&fd, &buf[..n], &mut seen);
        slint::Timer::single_shot(Duration::from_millis(150), move || settle(fd, seen));
    });
}

fn settle(fd: Rc<Async<OwnedFd>>, mut seen: Tally) {
    let mut buf = [0u8; 4096];
    while let n @ 1.. = watch::queued(&fd, &mut buf) {
        tally(&fd, &buf[..n], &mut seen);
    }
    if seen != (0, false) {
        let users = camera_users();
        update(|s| {
            let changed = s.camera != users;
            s.camera = users;
            changed
        });
    }
    wait(fd);
}

/// Who watches a screen or window shared through the portal, None while nothing is shared.
/// A share is a video source of its own, where a camera is one of a device.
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
    let watchers = graph
        .values()
        .filter(|g| g.kind == "Link" && g.id("link.output.node").is_some_and(|id| shares.contains(&id)))
        .filter_map(|link| object(link, "link.input.node"))
        .filter_map(|node| node.get("application.name").or_else(|| object(node, "client.id")?.get("application.name")));
    Some(labels(watchers.map(|name| vec![name])))
}

pub fn start() {
    watch_cameras();
    pipewire::follow(|graph| {
        let screen = screen_watchers(graph);
        update(|s| {
            let changed = s.screen != screen;
            s.screen = screen;
            changed
        });
    });
    ipc::register("privacy", "", |_| match summary() {
        s if s.is_empty() => "none".into(),
        s => s,
    });
}
