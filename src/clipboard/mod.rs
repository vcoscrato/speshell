//! Clipboard history. Each copy stays whole, in every format its app offered, until the session
//! ends. Copying an entry back offers all of them again, and when the app that owned the clipboard
//! quits, the newest entry takes its place. The launcher's Clipboard section shows the history.

use std::{
    cell::RefCell,
    fs,
    hash::{DefaultHasher, Hasher},
    io::Cursor,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use slint::SharedString;

use crate::LauncherScope;
use crate::core::{self, compositor, files, ipc, launch, paths};
use crate::launcher::apps;
use crate::platform::clipboard::{self as wayland, Formats, Offer, Selection, TEXT};

/// The most copies kept.
const MAX_ENTRIES: usize = 100;
/// The most one copy keeps, across its formats.
const MAX_ENTRY_BYTES: usize = 16 << 20;
/// The most the history keeps; it lives in the runtime directory, so in memory.
const MAX_TOTAL_BYTES: usize = 128 << 20;
/// How much of a text the launcher shows, and how much it searches.
const SHOWN_CHARS: usize = 4000;
const SEARCHED_CHARS: usize = 16 << 10;
/// How long a key press may take, and how long an app that reads a paste has for all of it.
const PASTE_TIME: Duration = Duration::from_secs(1);
/// How long a busy app has to start reading what Speshell pastes into it.
const PASTE_WAIT: Duration = Duration::from_secs(4);
/// Password managers mark their copies with this, and those stay out of the history.
const SECRET: &str = "x-kde-passwordManagerHint";
/// Picture encodings by preference. A copy keeps one of those its app offers.
const PICTURES: [&str; 5] = ["image/png", "image/jpeg", "image/webp", "image/gif", "image/bmp"];

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Text,
    Link,
    Files,
    Image,
    Data,
}

/// A copy in the history, as index.json keeps it. Its formats are files named by its id and their place.
#[derive(Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    pub kind: Kind,
    /// The line the history lists it by.
    pub title: SharedString,
    /// What it holds, to read whole: the text, the link, or the files' paths.
    pub body: SharedString,
    /// The file of its picture, for an image.
    pub picture: Option<PathBuf>,
    /// What searches match.
    pub search: String,
    detail: String,
    copied: u64,
    formats: Vec<String>,
    size: usize,
    hash: u64,
}

impl Entry {
    /// What it is, how big, and how long ago it was copied.
    pub fn about(&self) -> String {
        format!("{} · {}", self.detail, crate::notifications::ago(UNIX_EPOCH + Duration::from_secs(self.copied)))
    }
}

#[derive(Default)]
struct History {
    entries: Vec<Entry>,
    last_id: u64,
    /// Counts selections, so a copy still being read is dropped once another arrives.
    generation: u64,
}

thread_local! {
    static HISTORY: RefCell<History> = RefCell::default();
}

fn with<T>(f: impl FnOnce(&mut History) -> T) -> T {
    HISTORY.with(|h| f(&mut h.borrow_mut()))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn dir() -> PathBuf {
    paths::own_runtime_dir().join("clipboard")
}

fn data_path(id: u64, format: usize) -> PathBuf {
    dir().join(format!("{id}.{format}"))
}

fn index_path() -> PathBuf {
    dir().join("index.json")
}

fn hash(data: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    hasher.write(data);
    hasher.finish()
}

fn format_bytes(b: usize) -> String {
    match b {
        0..1024 => format!("{b} B"),
        1024..1048576 => format!("{} KiB", b.div_ceil(1024)),
        _ => format!("{:.1} MiB", b as f64 / 1048576.0),
    }
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

fn is_text(mime: &str) -> bool {
    TEXT.iter().any(|t| mime.eq_ignore_ascii_case(t))
}

fn is_picture(mime: &str) -> bool {
    mime.starts_with("image/") && mime != "image/svg+xml"
}

/// The formats worth keeping from an offer, in reading order: its text once, its picture in one
/// encoding, then every other format, leaving out X11's protocol targets and Qt's image copy.
fn keep(mimes: &[String]) -> Vec<String> {
    let text = TEXT.iter().find_map(|t| mimes.iter().find(|m| m.eq_ignore_ascii_case(t)));
    let picture = PICTURES.iter().find_map(|p| mimes.iter().find(|m| m == p)).or_else(|| mimes.iter().find(|m| is_picture(m)));
    let rest = mimes
        .iter()
        .filter(|m| m.contains('/') && !is_text(m) && !m.to_ascii_lowercase().starts_with("text/plain") && !is_picture(m) && *m != "application/x-qt-image");
    text.into_iter().chain(picture).chain(rest).cloned().collect()
}

/// The paths of a `text/uri-list` of local files; None when it lists anything else.
fn file_paths(list: &[u8]) -> Option<Vec<String>> {
    let found = std::str::from_utf8(list)
        .ok()?
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|uri| paths::from_file_url(uri).map(|path| path.to_string_lossy().into_owned()))
        .collect::<Option<Vec<_>>>()?;
    (!found.is_empty()).then_some(found)
}

fn first_line(text: &str) -> String {
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or_default();
    line.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect()
}

/// A text as the launcher shows it: tabs as spaces, cut to what a preview can hold.
fn shown(text: &str) -> SharedString {
    let text = text.trim_end().replace("\r\n", "\n").replace('\t', "    ");
    match text.char_indices().nth(SHOWN_CHARS) {
        Some((cut, _)) => format!("{}…", &text[..cut]).into(),
        None => text.into(),
    }
}

fn describe(id: u64, copied: u64, formats: &Formats) -> Option<Entry> {
    let find = |mime: &str| formats.iter().find(|(m, _)| m == mime).map(|(_, data)| &data[..]);
    let text = find(TEXT[0]).and_then(|data| std::str::from_utf8(data).ok());
    let mut entry = Entry {
        id,
        kind: Kind::Text,
        title: SharedString::default(),
        body: SharedString::default(),
        picture: None,
        search: String::new(),
        detail: String::new(),
        copied,
        formats: formats.iter().map(|(mime, _)| mime.clone()).collect(),
        size: formats.iter().map(|(_, data)| data.len()).sum(),
        hash: 0,
    };
    if let Some(list) = find("text/uri-list")
        && let Some(paths) = file_paths(list)
    {
        let name = Path::new(&paths[0]).file_name().map_or_else(|| paths[0].clone(), |n| n.to_string_lossy().into_owned());
        entry.kind = Kind::Files;
        entry.title = if paths.len() == 1 { name } else { format!("{name} and {} more", paths.len() - 1) }.into();
        entry.body = paths.join("\n").into();
        entry.detail = plural(paths.len(), "file");
        entry.hash = hash(list);
    } else if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
        let link = text.trim();
        if (link.starts_with("http://") || link.starts_with("https://")) && !link.contains(char::is_whitespace) {
            entry.kind = Kind::Link;
            entry.detail = "Link".into();
        } else {
            let rich = formats.iter().any(|(mime, _)| matches!(mime.as_str(), "text/html" | "text/rtf" | "text/richtext"));
            let lines = text.trim_end().lines().count();
            let size = if lines > 1 { plural(lines, "line") } else { plural(text.chars().count(), "character") };
            entry.detail = format!("{} · {size}", if rich { "Rich text" } else { "Text" });
        }
        entry.title = first_line(text).into();
        entry.body = shown(text);
        entry.hash = hash(text.as_bytes());
    } else if let Some(n) = formats.iter().position(|(mime, _)| is_picture(mime)) {
        let (mime, data) = &formats[n];
        let format = mime.trim_start_matches("image/").split(';').next().unwrap_or_default().to_ascii_uppercase();
        let size = image::ImageReader::new(Cursor::new(&data[..])).with_guessed_format().ok().and_then(|r| r.into_dimensions().ok());
        entry.kind = Kind::Image;
        entry.title = size.map_or_else(|| "Image".into(), |(w, h)| format!("Image · {w} × {h}")).into();
        entry.detail = format!("{format} · {}", format_bytes(data.len()));
        entry.picture = Some(data_path(id, n));
        entry.hash = hash(data);
    } else if let Some(text) = text {
        entry.title = "Whitespace".into();
        entry.detail = format!("Text · {}", plural(text.chars().count(), "character"));
        entry.hash = hash(text.as_bytes());
    } else {
        let (mime, data) = formats.first()?;
        entry.kind = Kind::Data;
        entry.title = mime.as_str().into();
        entry.detail = format_bytes(data.len());
        entry.hash = hash(data);
    }
    entry.search = match text {
        Some(text) if entry.kind != Kind::Files => text.chars().take(SEARCHED_CHARS).collect(),
        _ => format!("{} {}", entry.title, entry.body),
    };
    Some(entry)
}

fn ensure_dir() -> std::io::Result<()> {
    fs::create_dir_all(dir())?;
    fs::set_permissions(dir(), fs::Permissions::from_mode(0o700))
}

fn remove_files(entry: &Entry) {
    for n in 0..entry.formats.len() {
        let _ = fs::remove_file(data_path(entry.id, n));
    }
}

fn save(entries: &[Entry]) {
    if ensure_dir().is_ok()
        && let Ok(bytes) = serde_json::to_vec(entries)
    {
        let _ = files::write_atomic(&index_path(), bytes);
    }
}

fn load() -> Vec<Entry> {
    let mut entries: Vec<Entry> = fs::read(index_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    entries.retain(|e| (0..e.formats.len()).all(|n| data_path(e.id, n).is_file()));
    // Clear out what no entry holds, such as files an older Speshell left.
    for path in fs::read_dir(dir()).into_iter().flatten().flatten().map(|e| e.path()) {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let held = name == "index.json"
            || name.split_once('.').is_some_and(|(id, n)| {
                entries.iter().any(|e| id.parse::<u64>().is_ok_and(|id| id == e.id) && n.parse::<usize>().is_ok_and(|n| n < e.formats.len()))
            });
        if !held {
            let _ = fs::remove_file(path);
        }
    }
    entries
}

/// Puts a copy at the top of the history, in place of an older one of the same content.
fn record(formats: &Formats) {
    let id = with(|h| {
        h.last_id += 1;
        h.last_id
    });
    let Some(entry) = describe(id, now(), formats) else { return };
    let written = ensure_dir().is_ok() && formats.iter().enumerate().all(|(n, (_, data))| files::write_atomic(&data_path(id, n), data).is_ok());
    if !written {
        return remove_files(&entry);
    }
    with(|h| {
        for old in h.entries.extract_if(.., |e| e.kind == entry.kind && e.hash == entry.hash) {
            remove_files(&old);
        }
        h.entries.insert(0, entry);
        while h.entries.len() > MAX_ENTRIES || (h.entries.len() > 1 && h.entries.iter().map(|e| e.size).sum::<usize>() > MAX_TOTAL_BYTES) {
            if let Some(old) = h.entries.pop() {
                remove_files(&old);
            }
        }
        save(&h.entries);
    });
    crate::launcher::clipboard_changed();
}

/// Reads the formats worth keeping, one at a time, unless another selection comes first.
async fn capture(offer: Rc<Offer>, generation: u64) {
    let current = || with(|h| h.generation) == generation;
    let mut formats = Formats::new();
    let mut total = 0;
    for mime in keep(offer.mimes()) {
        if !current() || total >= MAX_ENTRY_BYTES {
            break;
        }
        let Some(data) = offer.read(&mime, MAX_ENTRY_BYTES - total).await.filter(|d| !d.is_empty()) else { continue };
        total += data.len();
        formats.push((if is_text(&mime) { TEXT[0].into() } else { mime }, data.into()));
    }
    if current() {
        record(&formats);
    }
}

fn on_selection(selection: Selection) {
    let generation = with(|h| {
        h.generation += 1;
        h.generation
    });
    match selection {
        Selection::Theirs(offer) if !offer.mimes().iter().any(|mime| mime == SECRET) => {
            let _ = slint::spawn_local(capture(offer, generation));
        }
        Selection::Theirs(_) | Selection::Ours(_) => {}
        Selection::Empty => {
            restore();
        }
    }
}

pub fn available() -> bool {
    wayland::supported()
}

/// The history, newest first.
pub fn with_entries<T>(f: impl FnOnce(&[Entry]) -> T) -> T {
    HISTORY.with(|h| f(&h.borrow().entries))
}

/// All an entry holds.
fn formats_of(id: u64) -> Option<Formats> {
    let mimes = with(|h| h.entries.iter().find(|e| e.id == id).map(|e| e.formats.clone()))?;
    mimes.into_iter().enumerate().map(|(n, mime)| Some((mime, fs::read(data_path(id, n)).ok()?.into()))).collect()
}

/// Puts an entry back on the clipboard, in all its formats.
fn offer_entry(id: u64) -> bool {
    formats_of(id).is_some_and(offer)
}

/// Puts the newest copy back on the clipboard; false when there is none.
fn restore() -> bool {
    with(|h| h.entries.first().map(|e| e.id)).is_some_and(offer_entry)
}

/// Puts an entry back on the clipboard and at the top of the history.
pub fn copy(id: u64) -> bool {
    if !offer_entry(id) {
        return false;
    }
    with(|h| {
        if let Some(i) = h.entries.iter().position(|e| e.id == id) {
            h.entries[..=i].rotate_right(1);
            h.entries[0].copied = now();
            save(&h.entries);
        }
    });
    crate::launcher::clipboard_changed();
    true
}

/// Takes the clipboard, over any copy still being read.
fn offer(formats: Formats) -> bool {
    with(|h| h.generation += 1);
    wayland::set(formats)
}

fn copy_new(mime: &str, data: &[u8]) -> bool {
    let formats: Formats = vec![(mime.into(), data.into())];
    let offered = offer(formats.clone());
    if offered {
        record(&formats);
    }
    offered
}

pub fn copy_text(text: &str) -> bool {
    copy_new(TEXT[0], text.as_bytes())
}

pub fn copy_image(png: &[u8]) -> bool {
    copy_new("image/png", png)
}

pub fn remove(id: u64) -> bool {
    let removed = with(|h| {
        let i = h.entries.iter().position(|e| e.id == id)?;
        remove_files(&h.entries.remove(i));
        save(&h.entries);
        Some(())
    });
    if removed.is_some() {
        crate::launcher::clipboard_changed();
    }
    removed.is_some()
}

pub fn clear() {
    with(|h| {
        for entry in h.entries.drain(..) {
            remove_files(&entry);
        }
        save(&h.entries);
    });
    crate::launcher::clipboard_changed();
}

/// Whether Speshell can paste into an app.
pub fn can_paste() -> bool {
    compositor::available() || launch::has_command("wtype")
}

/// Presses a key in the focused app, which has been sent it once this ends. wtype does it where the
/// compositor can't, but there a key still held, such as Super, counts as part of the shortcut.
async fn press(mods: &[&str], key: &str) {
    if compositor::press(&mods.join(" "), key).await {
        return;
    }
    let held = mods.iter().flat_map(|m| ["-M", m]);
    let let_go = mods.iter().flat_map(|m| ["-m", m]);
    if let Ok(mut wtype) = core::command("wtype").args(held).args(["-k", key]).args(let_go).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        core::within(PASTE_TIME, wtype.status()).await;
    }
}

/// Pastes `text` into the focused app; false when it didn't read it.
pub async fn paste_text(text: &str) -> bool {
    paste(vec![(TEXT[0].into(), text.as_bytes().into())], Kind::Text).await
}

/// Pastes an entry into the focused app; false when it didn't read it.
pub async fn paste_entry(id: u64) -> bool {
    let kind = with(|h| h.entries.iter().find(|e| e.id == id).map(|e| e.kind));
    let (Some(kind), Some(formats)) = (kind, formats_of(id)) else { return false };
    paste(formats, kind).await
}

/// Whether the focused app is a terminal.
async fn in_terminal() -> bool {
    let windows = compositor::open_windows().await;
    let Some(focused) = windows.first() else { return false };
    let apps = apps::current().await;
    apps::match_entry(&apps, &focused.app_id).is_some_and(|i| apps[i].terminal_emulator)
}

/// Lends `formats` to the focused app for a paste, then puts the newest copy back on the clipboard.
async fn paste(formats: Formats, kind: Kind) -> bool {
    // Shift+Insert pastes text in every app but some terminals, where it is for the primary selection,
    // which Hyprland offers only to the window under the pointer. Many apps take pictures and files with
    // Ctrl+V only, as what runs in a terminal does a picture.
    let (mods, key): (&[&str], _) = match (in_terminal().await, kind) {
        (true, Kind::Image) | (false, Kind::Files | Kind::Image | Kind::Data) => (&["ctrl"], "v"),
        (true, _) => (&["ctrl", "shift"], "v"),
        (false, Kind::Text | Kind::Link) => (&["shift"], "Insert"),
    };
    let Some((loan, reads)) = wayland::lend(formats, key == "Insert") else { return false };
    // No copy still being read is kept.
    with(|h| h.generation += 1);
    let (tell, told) = async_channel::bounded(1);
    // On its own, so the clipboard comes back even if the caller stops waiting.
    let _ = slint::spawn_local(async move {
        press(mods, key).await;
        let read = core::within(PASTE_WAIT, reads.recv()).await.is_some_and(|read| read.is_ok());
        let _ = tell.try_send(read);
        if read {
            async_io::Timer::after(PASTE_TIME).await;
        }
        // Unless something was copied since, here or in an app.
        if wayland::lends(&loan) {
            restore();
        }
        wayland::take_back(&loan);
    });
    told.recv().await.unwrap_or(false)
}

fn command(args: &str) -> Option<String> {
    let (verb, rest) = args.trim().split_once(char::is_whitespace).map_or((args.trim(), ""), |(verb, rest)| (verb, rest.trim()));
    let id = rest.parse::<u64>().ok();
    let done = |ok: bool, error: &str| if ok { "ok".to_string() } else { format!("error: {error}") };
    Some(match verb {
        "" => crate::launcher::picker(LauncherScope::Clipboard, "toggle"),
        "open" | "close" | "toggle" => crate::launcher::picker(LauncherScope::Clipboard, verb),
        "list" => with_entries(|entries| {
            let kind = |k| match k {
                Kind::Text => "text",
                Kind::Link => "link",
                Kind::Files => "files",
                Kind::Image => "image",
                Kind::Data => "data",
            };
            entries.iter().map(|e| format!("{}\t{}\t{}", e.id, kind(e.kind), e.title)).collect::<Vec<_>>().join("\n")
        }),
        "copy" => done(id.is_some_and(copy), "no such entry"),
        "text" if !rest.is_empty() => done(copy_text(rest), "no clipboard to set"),
        "delete" => done(id.is_some_and(remove), "no such entry"),
        "clear" => {
            clear();
            "ok".into()
        }
        _ => return None,
    })
}

pub const COMMAND: ipc::Command =
    ipc::Command::new("clipboard", "[list | open | close | toggle | copy ID | text TEXT | delete ID | clear]", command).public("list");

pub fn start() {
    if !available() {
        return;
    }
    let entries = load();
    with(|h| {
        h.last_id = entries.iter().map(|e| e.id).max().unwrap_or(0);
        h.entries = entries;
    });
    wayland::watch(on_selection);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn mimes(list: &[&str]) -> Vec<String> {
        list.iter().map(|m| m.to_string()).collect()
    }

    fn formats(list: &[(&str, &[u8])]) -> Formats {
        list.iter().map(|(mime, data)| (mime.to_string(), Arc::from(*data))).collect()
    }

    #[test]
    fn copies_keep_one_text_one_picture_and_every_other_format() {
        let offered = mimes(&[
            "TARGETS",
            "text/html",
            "STRING",
            "text/plain;charset=utf-8",
            "image/bmp",
            "image/png",
            "application/x-qt-image",
            "image/svg+xml",
            "text/plain",
            "x-special/gnome-copied-files",
        ]);
        assert_eq!(keep(&offered), ["text/plain;charset=utf-8", "image/png", "text/html", "image/svg+xml", "x-special/gnome-copied-files"]);
        assert_eq!(keep(&mimes(&["UTF8_STRING", "TEXT"])), ["UTF8_STRING"]);
        assert_eq!(keep(&mimes(&["image/x-xcf", "image/tiff"])), ["image/x-xcf"]);
    }

    #[test]
    fn entries_read_as_files_links_text_pictures_or_data() {
        let describe = |list: &[(&str, &[u8])]| describe(1, now(), &formats(list)).unwrap();

        let files = describe(&[("text/uri-list", b"# copied\r\nfile:///home/me/My%20Report.pdf\r\nfile://localhost/tmp/b.png\r\n"), (TEXT[0], b"x")]);
        assert!(files.kind == Kind::Files && files.title == "My Report.pdf and 1 more" && files.body == "/home/me/My Report.pdf\n/tmp/b.png");

        let link = describe(&[(TEXT[0], b"  https://example.org/a?b=c \n"), ("text/uri-list", b"https://example.org/a?b=c")]);
        assert!(link.kind == Kind::Link && link.title == "https://example.org/a?b=c");

        let text = describe(&[(TEXT[0], b"\n  first\tline \nsecond\r\n"), ("text/html", b"<b>first</b>")]);
        assert!(text.kind == Kind::Text && text.title == "first line" && text.body == "\n  first    line \nsecond");
        assert!(text.about().starts_with("Rich text · 3 lines · "));

        let mut png = Cursor::new(Vec::new());
        image::RgbImage::new(4, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let picture = describe(&[("text/html", b"<img>"), ("image/png", png.get_ref())]);
        assert!(picture.kind == Kind::Image && picture.title == "Image · 4 × 2" && picture.picture == Some(data_path(1, 1)));

        assert!(describe(&[(TEXT[0], b" \n")]).title == "Whitespace");
        assert!(describe(&[("application/x-thing", b"..")]).kind == Kind::Data);
    }

    #[test]
    fn file_lists_name_local_files_only() {
        assert_eq!(file_paths(b"file:///tmp/a%20b.txt?x=1#top\r\nfile://localhost/srv/c%23d"), Some(vec!["/tmp/a b.txt".to_string(), "/srv/c#d".to_string()]));
        assert_eq!(file_paths(b"file:///tmp/a\nfile://remote/share/b"), None);
        assert_eq!(file_paths(b"https://example.org/a"), None);
        assert_eq!(file_paths(b"# nothing\n"), None);

        let remote = describe(1, now(), &formats(&[("text/uri-list", b"file://remote/share/b"), (TEXT[0], b"file://remote/share/b")])).unwrap();
        assert!(remote.kind == Kind::Text && remote.title == "file://remote/share/b");
    }
}
