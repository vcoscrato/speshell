//! Clipboard history over Wayland `ext-data-control-v1` / `wlr-data-control-v1`: watches
//! copies in-process with zero resident helper processes, persists the newest 40 entries
//! under `$XDG_RUNTIME_DIR/speshell/clipboard`, decodes image thumbnails off the UI thread while the panel
//! is open, and copies text, images, or binary entries back via data-control.

use std::{cell::RefCell, collections::HashMap, fs, io::Cursor, os::unix::fs::PermissionsExt, path::PathBuf, rc::Rc};

use serde_json::{Value, json};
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Unavailable,
    Watching,
    Unwatched,
}

#[derive(Clone, Debug)]
struct Entry {
    id: u64,
    kind: String,
    mime: String,
    preview: String,
    size: usize,
    hash: u64,
}

struct State {
    phase: Phase,
    history: Vec<Entry>,
    next_id: u64,
    query: String,
    last_copied_id: u64,
    feedback: String,
    feedback_tone: String,
    panel_open: bool,
    open_epoch: i32,
    thumbs: HashMap<u64, Image>,
    decoding: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            phase: Phase::Unavailable,
            history: Vec::new(),
            next_id: 1,
            query: String::new(),
            last_copied_id: 0,
            feedback: String::new(),
            feedback_tone: "neutral".into(),
            panel_open: false,
            open_epoch: 0,
            thumbs: HashMap::new(),
            decoding: false,
        }
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static MODEL: Rc<VecModel<ClipboardItem>> = Rc::new(VecModel::default());
}

/// In the runtime directory: in memory, gone at logout, never on disk.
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
    let Ok(Value::Array(arr)) = fs::read_to_string(index_path()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).ok_or(()) else {
        return (Vec::new(), 1);
    };
    let (mut entries, mut max_id) = (Vec::new(), 0u64);
    for v in arr {
        let Some(id) = v["id"].as_u64() else { continue };
        max_id = max_id.max(id);
        if !data_path(id).is_file() {
            continue;
        }
        entries.push(Entry {
            id,
            kind: v["kind"].as_str().unwrap_or("text").into(),
            mime: v["mime"].as_str().unwrap_or(TEXT_MIMES[0]).into(),
            preview: v["preview"].as_str().unwrap_or("").into(),
            size: v["size"].as_u64().unwrap_or(0) as usize,
            hash: v["hash"].as_u64().unwrap_or(0),
        });
        if entries.len() >= MAX_HISTORY {
            break;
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
    if ensure_dir().is_err() {
        return;
    }
    let arr: Vec<Value> =
        entries.iter().map(|e| json!({ "id": e.id, "kind": e.kind, "mime": e.mime, "preview": e.preview, "size": e.size, "hash": e.hash })).collect();
    if let Ok(bytes) = serde_json::to_vec(&arr) {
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
            .map(|e| {
                let thumb = st.thumbs.get(&e.id).cloned();
                ClipboardItem {
                    id: e.id.to_string().into(),
                    kind: e.kind.as_str().into(),
                    preview: e.preview.as_str().into(),
                    has_thumb: thumb.is_some(),
                    thumb: thumb.unwrap_or_default(),
                    last_copied: e.id == st.last_copied_id,
                }
            })
            .collect();
        (
            st.phase != Phase::Unavailable,
            st.history.len() as i32,
            SharedString::from(st.query.as_str()),
            SharedString::from(st.feedback.as_str()),
            SharedString::from(st.feedback_tone.as_str()),
            st.open_epoch,
            rows,
        )
    });
    MODEL.with(|m| m.set_vec(rows));
    windows::publish("clipboard.state", move |w| {
        let g = w.global::<crate::Clipboard>();
        g.set_available(avail);
        g.set_total_count(total);
        g.set_query(query.clone());
        g.set_feedback(fb.clone());
        g.set_feedback_tone(tone.clone());
        g.set_open_epoch(epoch);
    });
}

fn set_feedback(text: &str, tone: &str) {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.feedback = text.into();
        st.feedback_tone = tone.into();
    });
    publish();
}

fn decode_missing_thumbnails() {
    let todo: Vec<(u64, PathBuf)> = STATE.with(|s| {
        let mut st = s.borrow_mut();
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
        let mut decoded = Vec::new();
        for (id, path) in todo {
            let Ok(bytes) = fs::read(&path) else { continue };
            let Ok(reader) = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format() else { continue };
            let Ok(img) = reader.decode() else { continue };
            let thumb = img.thumbnail(THUMB_W, THUMB_H).to_rgba8();
            decoded.push((id, SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(thumb.as_raw(), thumb.width(), thumb.height())));
        }
        let _ = slint::invoke_from_event_loop(move || {
            let more = STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.decoding = false;
                if !st.panel_open {
                    return false;
                }
                for (id, buf) in decoded {
                    if st.history.iter().any(|e| e.id == id) {
                        st.thumbs.insert(id, Image::from_rgba8(buf));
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

fn store_bytes(mime: &str, is_text: bool, data: Vec<u8>) -> Option<u64> {
    if data.is_empty() || ensure_dir().is_err() {
        return None;
    }
    let ((kind, preview), hash, size) = (classify(mime, is_text, &data), fnv1a(&data), data.len());
    let (id, is_img) = STATE.with(|s| {
        let mut st = s.borrow_mut();
        if let Some(pos) = st
            .history
            .iter()
            .position(|e| e.kind == kind && e.size == size && e.hash == hash && fs::read(data_path(e.id)).ok().as_deref() == Some(data.as_slice()))
        {
            let old = st.history.remove(pos);
            let _ = fs::remove_file(data_path(old.id));
            st.thumbs.remove(&old.id);
        }
        let id = st.next_id;
        st.next_id += 1;
        if files::write_atomic(&data_path(id), &data).is_err() {
            return (0, false);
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
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.phase = Phase::Unwatched;
            if st.panel_open {
                st.feedback = "Live clipboard updates are unavailable.".into();
                st.feedback_tone = "warning".into();
            }
        });
        return publish();
    };
    let Some((mime, is_text)) = choose_mime(offer.mimes()) else { return };
    let cap = if is_text { MAX_TEXT_BYTES } else { MAX_BINARY_BYTES };
    let mime_owned = mime.clone();
    offer.receive(&mime, cap, move |bytes| {
        if let Some(data) = bytes {
            store_bytes(&mime_owned, is_text, data);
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
        && let Some(id) = store_bytes(mimes[0], !image, data.to_vec())
    {
        STATE.with(|s| s.borrow_mut().last_copied_id = id);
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
        STATE.with(|s| {
            let mut st = s.borrow_mut();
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
    let removed = STATE.with(|s| {
        let mut st = s.borrow_mut();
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
    STATE.with(|s| {
        let mut st = s.borrow_mut();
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
    STATE.with(|s| {
        let mut st = s.borrow_mut();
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
        let model = model.clone();
        let g = w.global::<crate::Clipboard>();
        g.set_items(ModelRc::from(model));
        g.on_search(|q| {
            STATE.with(|s| s.borrow_mut().query = q.into());
            publish();
        });
        g.on_copy_entry(|id| {
            copy_entry(&id);
        });
        g.on_copy_selected(|i| {
            if let Some(row) = MODEL.with(|m| slint::Model::row_data(m.as_ref(), i as usize)) {
                copy_entry(&row.id);
                panels::close();
            }
        });
        g.on_remove(|id| {
            remove(&id);
        });
        g.on_clear(clear_history);
    });
    publish();

    panels::register("clipboard", |shown| {
        STATE.with(|s| {
            let mut st = s.borrow_mut();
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

        let mut png = Vec::new();
        image::RgbaImage::new(4, 2).write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let (kind, preview) = classify("image/png", false, &png);
        assert_eq!(kind, "image");
        assert!(preview.starts_with("PNG image · 4×2 · "), "preview={preview}");
    }
}
