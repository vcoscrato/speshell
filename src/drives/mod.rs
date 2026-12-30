//! USB drives and memory cards, through UDisks: each has an icon in the tray while it is plugged in, with a
//! menu that opens and ejects it, and a toast says when it comes.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use zbus::zvariant::Value;

use crate::bar::tray;
use crate::components::icons;
use crate::core::{
    bus::{self, Follow, Mirror, News, Part, Props},
    ipc, launch, spawn,
};
use crate::notifications::{dismiss_notice, lasting_toast, shows_toast, toast};
use crate::{TrayItemData, TrayMenuEntry};

const ROOT: &str = "/org/freedesktop/UDisks2";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const TABLE: &str = "org.freedesktop.UDisks2.PartitionTable";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const ENCRYPTED: &str = "org.freedesktop.UDisks2.Encrypted";
/// No object, where a property names one.
const NONE: &str = "/";
/// How long a drive that came has to show all of its partitions.
const SETTLE: Duration = Duration::from_millis(700);
/// Ejecting for longer than this, there are still files to write.
const SLOW: Duration = Duration::from_millis(1500);

/// A part of a drive that opens as a folder.
#[derive(Clone)]
struct Volume {
    /// Its filesystem's object, or that of what is encrypted until it's unlocked.
    path: String,
    label: String,
    size: u64,
    /// Where it is mounted, if it is.
    at: Option<String>,
    locked: bool,
}

#[derive(Clone)]
struct Drive {
    path: String,
    model: String,
    size: u64,
    card: bool,
    /// What lets it go once nothing of it is open.
    release: Option<&'static str>,
    volumes: Vec<Volume>,
    /// The filesystems that are mounted, also those the menu leaves out, each as often as it is.
    mounted: Vec<String>,
    /// The encrypted parts that are unlocked.
    unlocked: Vec<String>,
}

/// What an entry of a drive's menu does.
enum Deed {
    Open(Volume),
    Eject,
    /// It is being ejected.
    Wait,
}

#[derive(Default)]
struct State {
    /// The drives that were plugged in when last heard.
    known: HashSet<String>,
    ejecting: HashSet<String>,
    /// The toast about each that is of no use once it left.
    told: HashMap<String, String>,
    /// The encrypted volume whose password the menu of a drive asks for.
    asking: Option<(String, Volume)>,
    follow: Option<Follow>,
}

thread_local! {
    static DISKS: Mirror = Mirror::new("org.freedesktop.UDisks2", ROOT);
    static STATE: RefCell<State> = RefCell::default();
}

fn disks() -> Mirror {
    DISKS.with(Clone::clone)
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

// ── Reading ───────────────────────────────────────────────────

fn on(props: &Props, name: &str) -> bool {
    bus::get(props, name).unwrap_or(false)
}

fn text(props: &Props, name: &str) -> String {
    bus::text(props, name).unwrap_or_default().trim().to_string()
}

/// Where a filesystem is mounted.
fn mounts(path: &str) -> Vec<String> {
    let mounts: Vec<Vec<u8>> = disks().get(path, FILESYSTEM, "MountPoints").unwrap_or_default();
    mounts.iter().map(|at| String::from_utf8_lossy(at).trim_end_matches('\0').to_string()).collect()
}

fn volume(path: String, block: &Props, locked: bool) -> Volume {
    Volume { label: text(block, "IdLabel"), size: bus::get(block, "Size").unwrap_or(0), at: mounts(&path).into_iter().next(), locked, path }
}

fn drive(path: String, props: &Props, blocks: &[(String, Rc<Props>)]) -> Option<Drive> {
    let disks = disks();
    let (mut volumes, mut unlocked, mut mounted) = (Vec::new(), Vec::new(), Vec::new());
    // What is unlocked on it has an object of its own.
    let on_it: Vec<&str> = blocks.iter().filter(|(_, block)| text(block, "Drive") == path).map(|(at, _)| at.as_str()).collect();
    for (at, block) in blocks {
        let direct = on_it.contains(&at.as_str());
        if direct || on_it.contains(&text(block, "CryptoBackingDevice").as_str()) {
            let mounts = mounts(at);
            // The system runs from this one, or has files on it. All that is unlocked passes for the system's.
            if mounts.iter().any(|m| m == "/" || direct && on(block, "HintSystem")) {
                return None;
            }
            mounted.extend(mounts.iter().map(|_| at.clone()));
        }
    }
    // A floppy drive has a filesystem to open even without a disk in it, but nothing was found there.
    let there = |block: &Props| !text(block, "IdUsage").is_empty() && !on(block, "HintSystem") && !on(block, "HintIgnore");
    let mine = blocks.iter().filter(|(at, block)| on_it.contains(&at.as_str()) && there(block));
    // A drive an installer was written to has a filesystem over its partitions too, with the same files.
    for (at, block) in mine.filter(|(at, _)| disks.props(at, TABLE).is_empty()) {
        if !disks.props(at, FILESYSTEM).is_empty() {
            volumes.push(volume(at.clone(), block, false));
        } else if let Some(clear) = bus::text(&disks.props(at, ENCRYPTED), "CleartextDevice") {
            if clear == NONE {
                volumes.push(volume(at.clone(), block, true));
                continue;
            }
            unlocked.push(at.clone());
            if !disks.props(&clear, FILESYSTEM).is_empty() {
                volumes.push(volume(clear.clone(), &disks.props(&clear, BLOCK), false));
            }
        }
    }
    let media: Vec<String> = bus::get(props, "MediaCompatibility").unwrap_or_default();
    let slot = text(props, "ConnectionBus") == "sdio";
    let card = slot || media.iter().any(|m| m.starts_with("flash"));
    let sibling = text(props, "SiblingId");
    let shared = !sibling.is_empty() && disks.each(DRIVE).iter().filter(|(_, other)| text(other, "SiblingId") == sibling).count() > 1;
    // Without power, a reader would take no other card and a disc would stay inside. A computer's own slot can do neither.
    let keeps_power = card || shared || media.iter().any(|m| m.starts_with("optical"));
    let release = if !keeps_power && on(props, "CanPowerOff") { Some("PowerOff") } else { (!slot && on(props, "Ejectable")).then_some("Eject") };
    let (vendor, model) = (text(props, "Vendor"), text(props, "Model"));
    let model = if model.starts_with(&vendor) { model } else { format!("{vendor} {model}").trim().to_string() };
    let size = bus::get(props, "Size").unwrap_or(0);
    (!volumes.is_empty() || !unlocked.is_empty()).then_some(Drive { path, model, size, card, release, volumes, mounted, unlocked })
}

fn drives() -> Vec<Drive> {
    let blocks = disks().each(BLOCK);
    disks().each(DRIVE).into_iter().filter_map(|(path, props)| drive(path, &props, &blocks)).collect()
}

fn find(path: &str) -> Option<Drive> {
    drives().into_iter().find(|d| d.path == path)
}

/// As it's written on the drive: in thousands, not 1024s.
fn size(bytes: u64) -> String {
    let (unit, name) = if bytes >= 995_000_000_000 {
        (1e12, "TB")
    } else if bytes >= 995_000_000 {
        (1e9, "GB")
    } else {
        (1e6, "MB")
    };
    let amount = bytes as f64 / unit;
    if name == "TB" && (amount - amount.round()).abs() > 0.05 { format!("{amount:.1} {name}") } else { format!("{amount:.0} {name}") }
}

impl Drive {
    fn title(&self) -> &str {
        match self.volumes.as_slice() {
            [only] if !only.label.is_empty() => &only.label,
            _ if !self.model.is_empty() => &self.model,
            _ if self.card => "Memory card",
            _ => "USB drive",
        }
    }

    /// The verb for a volume, with which one it is when there are more.
    fn verb(&self, volume: &Volume) -> String {
        let verb = if volume.locked { "Unlock" } else { "Open" };
        match volume {
            _ if self.volumes.len() == 1 => verb.into(),
            Volume { label, size: bytes, .. } if label.is_empty() => format!("{verb} {}", size(*bytes)),
            Volume { label, .. } => format!("{verb} {label}"),
        }
    }

    fn menu(&self) -> Vec<(String, Deed)> {
        if with(|s| s.ejecting.contains(&self.path)) {
            return vec![("Ejecting…".into(), Deed::Wait)];
        }
        let mut menu: Vec<_> = self.volumes.iter().map(|v| (self.verb(v), Deed::Open(v.clone()))).collect();
        if self.release.is_some() || !self.unlocked.is_empty() || !self.mounted.is_empty() {
            menu.push(("Eject".into(), Deed::Eject));
        }
        menu
    }
}

// ── In the tray ───────────────────────────────────────────────

/// Whether a key in the tray is a drive's; the apps' begin with a name on the bus.
pub fn owns(key: &str) -> bool {
    key.starts_with(ROOT)
}

pub fn items() -> Vec<TrayItemData> {
    let item = |d: Drive| TrayItemData {
        key: d.path.as_str().into(),
        label: d.title().into(),
        icon: icons::get(if d.card { "memory-card" } else { "usb-drive" }),
        inked: true,
    };
    drives().into_iter().map(item).collect()
}

/// A drive's name and the entries of its menu.
pub fn menu(key: &str) -> Option<(String, Vec<TrayMenuEntry>)> {
    let drive = find(key)?;
    let entry = |(id, (label, deed)): (usize, (String, Deed))| TrayMenuEntry {
        id: id as i32,
        label: label.into(),
        enabled: !matches!(deed, Deed::Wait),
        ..Default::default()
    };
    Some((drive.title().to_string(), drive.menu().into_iter().enumerate().map(entry).collect()))
}

/// Does what the entry of a drive's menu says; the menu stays for one that asks for a password.
pub fn choose(key: &str, id: i32) {
    let Some(drive) = find(key) else { return };
    match drive.menu().into_iter().nth(id as usize) {
        Some((_, Deed::Open(volume))) if volume.locked => ask(&drive, volume),
        Some((_, Deed::Open(volume))) => open(volume),
        Some((_, Deed::Eject)) => eject(drive),
        Some((_, Deed::Wait)) | None => {}
    }
}

fn ask(drive: &Drive, volume: Volume) {
    with(|s| s.asking = Some((drive.path.clone(), volume)));
    tray::ask(&drive.path, drive.title(), "");
}

/// The password that was asked for.
pub fn answer(key: &str, password: String) {
    if password.is_empty() {
        return;
    }
    // Taken, so that a second Enter doesn't unlock it again.
    let Some((key, volume)) = with(|s| s.asking.take_if(|(drive, _)| drive == key)) else { return };
    let Some(title) = find(&key).map(|d| d.title().to_string()) else { return };
    tray::ask(&key, &title, "Unlocking…");
    let _ = slint::spawn_local(async move {
        let clear = disks().call::<zbus::zvariant::OwnedObjectPath>(&volume.path, ENCRYPTED, "Unlock", &(password, options())).await;
        match clear {
            Ok(clear) => {
                tray::leave(&key);
                open(Volume { path: clear.to_string(), locked: false, ..volume });
            }
            Err(e) if refused(&e, "passphrase") => {
                tray::ask(&key, &title, "That password doesn’t open it.");
                with(|s| _ = s.asking.get_or_insert((key, volume)));
            }
            Err(e) => {
                tray::leave(&key);
                complain(&format!("Couldn’t unlock {title}"), &e);
            }
        }
    });
}

/// Has a toast last no longer than the drive is there, in place of the one before.
fn tell(drive: &str, toast: String) {
    if let Some(before) = with(|s| s.told.insert(drive.to_string(), toast)) {
        dismiss_notice(&before);
    }
}

fn untell(drive: &str) {
    if let Some(toast) = with(|s| s.told.remove(drive)) {
        dismiss_notice(&toast);
    }
}

// ── Opening and ejecting ──────────────────────────────────────

fn options() -> HashMap<&'static str, Value<'static>> {
    HashMap::new()
}

/// The last part of an error's name.
fn kind(e: &zbus::Error) -> &str {
    let name = if let zbus::Error::MethodError(name, ..) = e { name.as_str() } else { "" };
    name.rsplit('.').next().unwrap_or_default()
}

fn refused(e: &zbus::Error, why: &str) -> bool {
    bus::reason(e).is_some_and(|text| text.contains(why))
}

fn complain(what: &str, e: &zbus::Error) {
    let why = match kind(e) {
        // They closed the question themselves.
        "NotAuthorizedDismissed" => return,
        "DeviceBusy" => "A program is still using it.",
        _ if refused(e, "resource busy") => "A program is still using it.",
        _ => bus::reason(e).unwrap_or_default(),
    };
    toast(what, why, &[], None);
}

/// Shows the volume's files, mounting it first if it isn't.
fn open(volume: Volume) {
    let _ = slint::spawn_local(async move {
        let at = match volume.at {
            Some(at) => Ok(at),
            None => disks().call::<String>(&volume.path, FILESYSTEM, "Mount", &(options(),)).await,
        };
        match at {
            Ok(at) => launch::open(&at),
            // By something else that was quicker.
            Err(e) if kind(&e) == "AlreadyMounted" => mounts(&volume.path).first().into_iter().for_each(|at| launch::open(at)),
            Err(e) => complain("Couldn’t open the drive", &e),
        }
    });
}

/// Closes all of a drive and lets go of it. False when it was pulled out before that was done.
async fn let_go(drive: &Drive) -> zbus::Result<bool> {
    let disks = disks();
    for path in &drive.mounted {
        match disks.call::<()>(path, FILESYSTEM, "Unmount", &(options(),)).await {
            Err(e) if kind(&e) != "NotMounted" => return Err(e),
            _ => {}
        }
    }
    for part in &drive.unlocked {
        disks.call::<()>(part, ENCRYPTED, "Lock", &(options(),)).await?;
    }
    if find(&drive.path).is_none() {
        return Ok(false);
    }
    let Some(release) = drive.release else { return Ok(true) };
    match disks.call::<()>(&drive.path, DRIVE, release, &(options(),)).await {
        // All is written by now, and not every reader can push its card out.
        Err(e) if release == "Eject" && kind(&e) != "DeviceBusy" => {
            eprintln!("speshell: drives: {release}: {e}");
            Ok(true)
        }
        done => done.map(|()| true),
    }
}

fn eject(drive: Drive) {
    if !with(|s| s.ejecting.insert(drive.path.clone())) {
        return;
    }
    untell(&drive.path);
    tray::drives_changed();
    let _ = slint::spawn_local(async move {
        let title = drive.title().to_string();
        let slow = {
            let (path, title) = (drive.path.clone(), title.clone());
            spawn(async move {
                async_io::Timer::after(SLOW).await;
                tell(&path, lasting_toast(&format!("Still writing to {title}"), "Leave it plugged in until it’s done."));
            })
        };
        let done = let_go(&drive).await;
        drop(slow);
        with(|s| s.ejecting.remove(&drive.path));
        untell(&drive.path);
        tray::drives_changed();
        match done {
            Ok(true) => _ = toast(&format!("{title} is safe to remove"), "", &[], None),
            Ok(false) => _ = toast(&format!("{title} was pulled out too early"), "Some of its files may be incomplete.", &[], None),
            Err(e) => complain(&format!("Couldn’t eject {title}"), &e),
        }
    });
}

// ── Coming and going ──────────────────────────────────────────

fn heard(news: &News) {
    let now: HashSet<String> = drives().into_iter().map(|d| d.path).collect();
    let before = with(|s| std::mem::replace(&mut s.known, now.clone()));
    before.difference(&now).for_each(|path| untell(path));
    tray::drives_changed();
    // Those there at login are no news.
    if matches!(news, News::Changed) {
        now.difference(&before).cloned().for_each(announce);
    }
}

fn announce(path: String) {
    let _ = slint::spawn_local(async move {
        async_io::Timer::after(SETTLE).await;
        let Some(drive) = find(&path).filter(|_| shows_toast(false)) else { return };
        let title = drive.title();
        let about = if title == drive.model { size(drive.size) } else { format!("{} · {}", drive.model, size(drive.size)) };
        let verbs: Vec<(String, String)> = drive.volumes.iter().take(3).map(|v| (v.path.clone(), drive.verb(v))).collect();
        let actions: Vec<(&str, &str)> = verbs.iter().map(|(path, verb)| (path.as_str(), verb.as_str())).collect();
        let chosen = move |volume: &str| {
            let Some(drive) = find(&path) else { return };
            let Some(volume) = drive.volumes.iter().find(|v| v.path == volume).cloned() else { return };
            if volume.locked {
                tray::open(&path);
                ask(&drive, volume);
            } else {
                open(volume);
            }
        };
        tell(&drive.path, toast(title, about.trim_start_matches(" · "), &actions, Some(Rc::new(chosen))));
    });
}

fn command(args: &str) -> Option<String> {
    let (verb, name) = args.trim().split_once(' ').unwrap_or((args.trim(), ""));
    if matches!(verb, "" | "list") {
        let row = |d: Drive| format!("{}\t{}\t{}", d.path, d.title(), d.menu().into_iter().map(|(label, _)| label).collect::<Vec<_>>().join(", "));
        return Some(drives().into_iter().map(row).collect::<Vec<_>>().join("\n"));
    }
    if crate::lock::engaged() {
        return Some(crate::lock::REFUSAL.into());
    }
    let Some(drive) = drives().into_iter().find(|d| d.title() == name.trim() || d.path == name.trim()) else { return Some("error: no such drive".into()) };
    match verb {
        "menu" => tray::open(&drive.path),
        "eject" => eject(drive),
        "open" => match drive.volumes.iter().find(|v| !v.locked) {
            Some(volume) => open(volume.clone()),
            None => return Some("error: it is locked".into()),
        },
        _ => return None,
    }
    Some("ok".into())
}

pub const COMMAND: ipc::Command = ipc::Command::new("drives", "[list | menu NAME | open NAME | eject NAME]", command);

pub fn start() {
    let parts = [DRIVE, BLOCK, TABLE, FILESYSTEM, ENCRYPTED].map(|iface| Part::Under(ROOT, iface)).to_vec();
    let follow = disks().follow(parts, |news| heard(&news));
    with(|s| s.follow = Some(follow));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_as_on_the_label() {
        assert_eq!(
            [62_109_253_632, 1_000_204_886_016, 1_500_301_910_016, 999_653_638_144, 511_705_088].map(size),
            ["62 GB", "1 TB", "1.5 TB", "1 TB", "512 MB"]
        );
    }
}
