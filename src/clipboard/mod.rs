//! Clipboard history over Wayland `ext-data-control-v1` / `wlr-data-control-v1`.

use std::{cell::RefCell, collections::HashMap, fs, io::Cursor, os::unix::fs::PermissionsExt, path::PathBuf, rc::Rc};

use serde::{Deserialize, Serialize};
use slint::{Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};

use crate::ClipboardItem;
use crate::bar::panels;
use crate::core::{files, ipc, paths, windows};
use crate::platform;

const MAX_HISTORY: usize = 40;
const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;
const MAX_BINARY_BYTES: usize = 16 * 1024 * 1024;
const THUMB_W: u32 = 224;
const THUMB_H: u32 = 128;
const TEXT_MIMES: &[&str] = &["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
const IMAGE_MIMES: &[&str] = &["image/png", "image/jpeg", "image/webp", "image/gif", "image/bmp"];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Unavailable,
    Watching,
    Unwatched,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Entry {
    id: u64,
    #[serde(default = "default_kind")]
    kind: String,
    #[serde(default = "default_mime")]
    mime: String,
    #[serde(default)]
    preview: String,
    #[serde(default)]
    size: usize,
    #[serde(default)]
    hash: u64,
}

fn default_kind() -> String {
    "text".into()
}
fn default_mime() -> String {
    TEXT_MIMES[0].into()
}

#[derive(Default)]
struct State {
    phase: Phase,
    history: Vec<Entry>,
    next_id: u64,
    selection_gen: u64,
    query: String,
    last_copied_id: u64,
    feedback: String,
    feedback_tone: String,
    panel_open: bool,
    open_epoch: i32,
    /// `None` marks a failed/unsupported decode so it is never retried in a loop.
    thumbs: HashMap<u64, Option<Image>>,
    decoding: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static MODEL: Rc<VecModel<ClipboardItem>> = Rc::new(VecModel::default());
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn dir() -> PathBuf {
    paths::own_runtime_dir().join("clipboard")
}
fn data_path(id: u64) -> PathBuf {
    dir().join(format!("{id}.dat"))
}
fn index_path() -> PathBuf {
    dir().join("index.json")
}

fn ensure_dir() -> std::io::Result<PathBuf> {
    let d = dir();
    fs::create_dir_all(&d)?;
    let _ = fs::set_permissions(&d, fs::Permissions::from_mode(0o700));
    Ok(d)
}

fn fnv1a(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

pub(crate) fn format_bytes(b: usize) -> String {
    if b < 1024 {
        format!("{b} B")
    } else if b < 1024 * 1024 {
        format!("{} KiB", (b + 512) / 1024)
    } else {
        format!("{:.1} MiB", b as f64 / (1024.0 * 1024.0))
    }
}

pub(crate) fn choose_mime(mimes: &[String]) -> Option<(String, bool)> {
    if mimes.iter().any(|m| m == platform::CLIPBOARD_SELF_MIME || m == "x-kde-passwordManagerHint") {
        return None;
    }
    if let Some(&m) = TEXT_MIMES.iter().find(|&&w| mimes.iter().any(|m| m == w)) {
        return Some((m.into(), true));
    }
    if let Some(&m) = IMAGE_MIMES.iter().find(|&&w| mimes.iter().any(|m| m == w)) {
        return Some((m.into(), false));
    }
    if let Some(m) = mimes.iter().find(|m| m.starts_with("image/")) {
        return Some((m.clone(), false));
    }
    mimes
        .iter()
        .find(|m| m.contains('/') && !m.starts_with("x-special/") && !m.starts_with("chromium/") && !m.starts_with("text/_moz"))
        .map(|m| (m.clone(), false))
}

pub(crate) fn classify(mime: &str, is_text: bool, data: &[u8]) -> (String, String) {
    if is_text && let Ok(text) = std::str::from_utf8(data) {
        let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if compact.is_empty() {
            return ("text".into(), "Whitespace".into());
        }
        let link = (compact.starts_with("http://") || compact.starts_with("https://")) && !compact.contains(' ') && compact.len() > 8;
        return (if link { "link" } else { "text" }.into(), compact.chars().take(300).collect());
    }
    if mime.starts_with("image/") {
        let sub = mime.strip_prefix("image/").unwrap_or("").split(';').next().unwrap_or("").trim();
        let fmt = if sub.is_empty() { "IMAGE".into() } else { sub.to_ascii_uppercase() };
        let size = format_bytes(data.len());
        let dims = image::ImageReader::new(Cursor::new(data)).with_guessed_format().ok().and_then(|r| r.into_dimensions().ok());
        return ("image".into(), dims.map_or_else(|| format!("{fmt} image · {size}"), |(w, h)| format!("{fmt} image · {w}×{h} · {size}")));
    }
    ("binary".into(), format!("Binary data · {}", format_bytes(data.len())))
}

fn load_disk() -> (Vec<Entry>, u64) {
    let raw: Vec<Entry> = fs::read_to_string(index_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let mut max_id = 0u64;
    let mut entries = Vec::new();
    for e in raw {
        max_id = max_id.max(e.id);
        if data_path(e.id).is_file() {
            entries.push(e);
            if entries.len() >= MAX_HISTORY {
                break;
            }
        }
    }
    if let Ok(read) = fs::read_dir(dir()) {
        for p in read.flatten().map(|e| e.path()) {
            if p.extension().is_some_and(|e| e == "dat")
                && p.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse::<u64>().ok()).is_none_or(|id| !entries.iter().any(|e| e.id == id))
            {
                let _ = fs::remove_file(p);
            }
        }
    }
    (entries, max_id + 1)
}

fn save_disk(entries: &[Entry]) {
    if ensure_dir().is_ok()
        && let Ok(bytes) = serde_json::to_vec(entries)
    {
        let _ = files::write_atomic(&index_path(), &bytes);
    }
}

fn publish() {
    let (avail, total, query, fb, tone, epoch, rows) = STATE.with(|s| {
        let st = s.borrow();
        let needle = st.query.trim().to_lowercase();
        let rows: Vec<ClipboardItem> = st
            .history
            .iter()
            .filter(|e| needle.is_empty() || e.preview.to_lowercase().contains(&needle))
            .map(|e| ClipboardItem {
                id: e.id.to_string().into(),
                kind: e.kind.as_str().into(),
                preview: e.preview.as_str().into(),
                thumb: st.thumbs.get(&e.id).and_then(Option::clone).unwrap_or_default(),
                last_copied: e.id == st.last_copied_id,
            })
            .collect();
        (
            st.phase != Phase::Unavailable,
            st.history.len() as i32,
            SharedString::from(st.query.as_str()),
            SharedString::from(st.feedback.as_str()),
            SharedString::from(if st.feedback_tone.is_empty() { "neutral" } else { &st.feedback_tone }),
            st.open_epoch,
            rows,
        )
    });
    MODEL.with(|m| m.set_vec(rows));
    windows::publish("clipboard.state", move |w| {
        crate::slint_set!(w.global::<crate::Clipboard>(),
            set_available => avail, set_total_count => total, set_query => query.clone(),
            set_feedback => fb.clone(), set_feedback_tone => tone.clone(), set_open_epoch => epoch,
        );
    });
}

fn set_feedback(text: &str, tone: &str) {
    with(|st| {
        st.feedback = text.into();
        st.feedback_tone = tone.into();
    });
    publish();
}

fn decode_missing_thumbnails() {
    let todo: Vec<(u64, PathBuf)> = with(|st| {
        if !st.panel_open || st.decoding {
            return Vec::new();
        }
        let list: Vec<_> = st.history.iter().filter(|e| e.kind == "image" && !st.thumbs.contains_key(&e.id)).map(|e| (e.id, data_path(e.id))).collect();
        if !list.is_empty() {
            st.decoding = true;
        }
        list
    });
    if todo.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let decoded: Vec<(u64, Option<SharedPixelBuffer<Rgba8Pixel>>)> = todo
            .into_iter()
            .map(|(id, path)| {
                let buf = fs::read(&path)
                    .ok()
                    .and_then(|bytes| image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok())
                    .and_then(|r| r.decode().ok())
                    .map(|img| {
                        let thumb = img.thumbnail(THUMB_W, THUMB_H).to_rgba8();
                        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(thumb.as_raw(), thumb.width(), thumb.height())
                    });
                (id, buf)
            })
            .collect();
        let _ = slint::invoke_from_event_loop(move || {
            let more = with(|st| {
                st.decoding = false;
                if !st.panel_open {
                    return false;
                }
                for (id, buf) in decoded {
                    if st.history.iter().any(|e| e.id == id) {
                        st.thumbs.insert(id, buf.map(Image::from_rgba8));
                    }
                }
                st.history.iter().any(|e| e.kind == "image" && !st.thumbs.contains_key(&e.id))
            });
            publish();
            if more {
                decode_missing_thumbnails();
            }
        });
    });
}

fn store_bytes(mime: &str, is_text: bool, data: Vec<u8>, external: bool) -> Option<u64> {
    if data.is_empty() || ensure_dir().is_err() {
        return None;
    }
    let ((kind, preview), hash, size) = (classify(mime, is_text, &data), fnv1a(&data), data.len());
    let (id, is_img) = with(|st| {
        let id = st.next_id.max(1);
        st.next_id = id + 1;
        if files::write_atomic(&data_path(id), &data).is_err() {
            return (0, false);
        }
        if let Some(pos) = st
            .history
            .iter()
            .position(|e| e.kind == kind && e.size == size && e.hash == hash && fs::read(data_path(e.id)).ok().as_deref() == Some(data.as_slice()))
        {
            let old = st.history.remove(pos);
            let _ = fs::remove_file(data_path(old.id));
            st.thumbs.remove(&old.id);
        }
        if external {
            st.last_copied_id = 0;
        }
        let is_img = kind == "image";
        st.history.insert(0, Entry { id, kind, mime: mime.into(), preview, size, hash });
        while st.history.len() > MAX_HISTORY {
            if let Some(ev) = st.history.pop() {
                let _ = fs::remove_file(data_path(ev.id));
                st.thumbs.remove(&ev.id);
            }
        }
        save_disk(&st.history);
        (id, is_img)
    });
    if id == 0 {
        return None;
    }
    publish();
    if is_img {
        decode_missing_thumbnails();
    }
    Some(id)
}

fn on_selection(offer: Option<platform::SelectionOffer>) {
    let Some(offer) = offer else {
        with(|st| {
            st.phase = Phase::Unwatched;
            if st.panel_open {
                st.feedback = "Live clipboard updates are unavailable.".into();
                st.feedback_tone = "warning".into();
            }
        });
        return publish();
    };
    let epoch = with(|st| {
        st.selection_gen = st.selection_gen.wrapping_add(1);
        st.selection_gen
    });
    let Some((mime, is_text)) = choose_mime(offer.mimes()) else { return };
    let cap = if is_text { MAX_TEXT_BYTES } else { MAX_BINARY_BYTES };
    let mime_owned = mime.clone();
    offer.receive(&mime, cap, move |bytes| {
        if let Some(data) = bytes
            && STATE.with(|s| s.borrow().selection_gen == epoch)
        {
            store_bytes(&mime_owned, is_text, data, true);
        }
    });
}

pub fn copy_text(text: &str) -> bool {
    copy_data(text.as_bytes(), false)
}

pub fn copy_data(data: &[u8], image: bool) -> bool {
    if data.is_empty() {
        return false;
    }
    let mimes: &[&str] = if image { &["image/png"] } else { TEXT_MIMES };
    let ok = platform::set_clipboard(mimes, data.to_vec());
    if ok
        && data.len() <= if image { MAX_BINARY_BYTES } else { MAX_TEXT_BYTES }
        && STATE.with(|s| s.borrow().phase != Phase::Unavailable)
        && let Some(id) = store_bytes(mimes[0], !image, data.to_vec(), false)
    {
        with(|st| st.last_copied_id = id);
        publish();
    }
    ok
}

fn copy_entry(id_str: &str) -> bool {
    let Ok(id) = id_str.parse::<u64>() else { return false };
    let Some(entry) = STATE.with(|s| s.borrow().history.iter().find(|e| e.id == id).cloned()) else { return false };
    let Ok(data) = fs::read(data_path(id)) else {
        set_feedback("Copy failed.", "error");
        return false;
    };
    let ok = if entry.kind == "text" || entry.kind == "link" {
        platform::set_clipboard(TEXT_MIMES, data)
    } else {
        platform::set_clipboard(&[entry.mime.as_str()], data)
    };
    if ok {
        with(|st| {
            st.last_copied_id = id;
            st.feedback = "Copied to the clipboard.".into();
            st.feedback_tone = "success".into();
        });
        publish();
    } else {
        set_feedback("Copy failed.", "error");
    }
    ok
}

fn remove(id_str: &str) -> bool {
    let Ok(id) = id_str.parse::<u64>() else { return false };
    let removed = with(|st| {
        let before = st.history.len();
        st.history.retain(|e| e.id != id);
        if st.history.len() == before {
            return false;
        }
        st.thumbs.remove(&id);
        let _ = fs::remove_file(data_path(id));
        if st.history.is_empty() {
            st.query.clear();
        }
        save_disk(&st.history);
        true
    });
    if removed {
        publish();
    }
    removed
}

fn clear_history() {
    with(|st| {
        for e in st.history.drain(..) {
            let _ = fs::remove_file(data_path(e.id));
        }
        st.thumbs.clear();
        st.query.clear();
        st.last_copied_id = 0;
        st.feedback.clear();
        st.feedback_tone = "neutral".into();
        save_disk(&st.history);
    });
    publish();
}

fn handle_ipc(args: &str) -> String {
    let (cmd, rest) = args.trim().split_once(char::is_whitespace).map_or((args.trim(), ""), |(c, r)| (c, r.trim()));
    match cmd {
        "" | "panel" => {
            panels::toggle_on_focused("clipboard");
            if panels::showing() == "clipboard" { "open" } else { "closed" }.into()
        }
        "list" => STATE.with(|s| s.borrow().history.iter().map(|e| format!("{}\t{}\t{}", e.id, e.kind, e.preview)).collect::<Vec<_>>().join("\n")),
        "copy" if !rest.is_empty() => if copy_entry(rest) { "ok" } else { "error: copy failed" }.into(),
        "text" if !rest.is_empty() => if copy_text(rest) { "ok" } else { "error: copy failed" }.into(),
        "delete" if !rest.is_empty() => if remove(rest) { "ok" } else { "error: unknown entry" }.into(),
        "clear" => {
            clear_history();
            "ok".into()
        }
        _ => "clipboard [panel|list|copy ID|text TEXT|delete ID|clear]".into(),
    }
}

pub fn start() {
    let supported = platform::data_control_supported();
    with(|st| {
        st.phase = if supported { Phase::Watching } else { Phase::Unavailable };
        if supported {
            let (entries, next_id) = load_disk();
            st.history = entries;
            st.next_id = next_id;
        }
    });
    if supported {
        platform::watch_clipboard(on_selection);
    }

    let model = MODEL.with(Rc::clone);
    windows::publish("clipboard", move |w| {
        crate::slint_set!(w.global::<crate::Clipboard>(),
            set_items => ModelRc::from(model.clone()),
            on_search => |q| { with(|st| st.query = q.into()); publish(); },
            on_copy_entry => |id| { copy_entry(&id); },
            on_copy_selected => |i| if let Some(row) = MODEL.with(|m| slint::Model::row_data(m.as_ref(), i as usize)) { copy_entry(&row.id); panels::close(); },
            on_remove => |id| { remove(&id); },
            on_clear => clear_history,
        );
    });
    publish();

    panels::register("clipboard", |shown| {
        with(|st| {
            st.panel_open = shown;
            st.feedback.clear();
            st.feedback_tone = "neutral".into();
            if shown {
                st.open_epoch = st.open_epoch.wrapping_add(1);
                st.query.clear();
                if st.phase == Phase::Unwatched {
                    st.feedback = "Live clipboard updates are unavailable.".into();
                    st.feedback_tone = "warning".into();
                }
            } else {
                st.thumbs.clear();
            }
        });
        publish();
        if shown {
            decode_missing_thumbnails();
        }
    });
    ipc::register("clipboard", "[panel|list|copy ID|text TEXT|delete ID|clear]", handle_ipc);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_selection_and_classification() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(choose_mime(&s(&["text/plain;charset=utf-8", platform::CLIPBOARD_SELF_MIME])), None);
        assert_eq!(choose_mime(&s(&["text/plain;charset=utf-8", "x-kde-passwordManagerHint"])), None);
        assert_eq!(choose_mime(&s(&["text/html", "image/png"])), Some(("image/png".into(), false)));
        assert_eq!(choose_mime(&s(&["text/plain;charset=utf-8", "image/png"])), Some(("text/plain;charset=utf-8".into(), true)));

        assert_eq!(classify("text/plain;charset=utf-8", true, b"  hello\n\tworld  "), ("text".into(), "hello world".into()));
        assert_eq!(classify("text/plain;charset=utf-8", true, b"   \n\t "), ("text".into(), "Whitespace".into()));
        assert_eq!(classify("text/plain;charset=utf-8", true, b"https://example.com/a"), ("link".into(), "https://example.com/a".into()));
        assert_eq!(classify("application/octet-stream", false, &vec![0u8; 2048]), ("binary".into(), "Binary data · 2 KiB".into()));
    }

    #[test]
    fn every_preferred_image_format_has_a_thumbnail_decoder() {
        for mime in IMAGE_MIMES {
            let format = image::ImageFormat::from_mime_type(mime).unwrap();
            let mut data = Cursor::new(Vec::new());
            image::RgbImage::new(4, 2).write_to(&mut data, format).unwrap();
            let bytes = data.get_ref();
            let (kind, preview) = classify(mime, false, bytes);
            assert_eq!(kind, "image");
            assert!(preview.contains("4×2"), "{preview}");
            assert_eq!(image::load_from_memory(bytes).unwrap().width(), 4);
        }
    }
}
