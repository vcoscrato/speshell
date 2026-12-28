//! The clipboard and the primary selection through `ext-data-control-v1`: what other clients
//! offer, read on request, and what Speshell offers itself, served from memory.

use std::{
    cell::RefCell,
    fs::File,
    io::{ErrorKind, Read, Write},
    os::{
        fd::{AsFd, AsRawFd, OwnedFd},
        unix::fs::FileTypeExt,
    },
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use async_channel::{Receiver, Sender};
use async_io::Async;
use futures_lite::{AsyncReadExt, AsyncWriteExt};
use slint::platform::Clipboard as Kind;
use smithay_client_toolkit::dispatch2::Dispatch2;
use wayland_client::{Connection, Proxy, QueueHandle, backend::ObjectData, globals::GlobalList, protocol::wl_seat::WlSeat};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};

use super::{Noop, Shell};

/// The names plain text goes by, the UTF-8 ones first. Speshell offers its text under all of them.
pub const TEXT: [&str; 5] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "TEXT", "STRING"];
/// Marks Speshell's own offers, so it knows their selection events for its own.
const OWN: &str = "application/x-speshell-self";
const PASTE_IDLE: Duration = Duration::from_millis(100);
const PASTE_TOTAL: Duration = Duration::from_millis(250);
const PASTE_MAX: usize = 4 << 20;
const READ_IDLE: Duration = Duration::from_millis(500);
const READ_TOTAL: Duration = Duration::from_secs(2);
const SEND_TIMEOUT: Duration = Duration::from_secs(2);

/// A selection's data: each format by MIME type.
pub type Formats = Vec<(String, Arc<[u8]>)>;

/// What a selection holds.
#[derive(Clone, Default)]
pub enum Selection {
    /// Another client's offer, readable while a handle to it lives.
    Theirs(Rc<Offer>),
    /// What Speshell offered.
    Ours(Arc<Formats>),
    /// Nothing: its owner cleared it or went away.
    #[default]
    Empty,
}

/// Another client's selection, withdrawn when its last handle drops.
pub struct Offer {
    offer: ExtDataControlOfferV1,
    mimes: Vec<String>,
    conn: Connection,
}

impl Drop for Offer {
    fn drop(&mut self) {
        self.offer.destroy();
    }
}

impl Offer {
    pub fn mimes(&self) -> &[String] {
        &self.mimes
    }

    /// One format, or None past `max` bytes or when its owner stalls.
    pub async fn read(&self, mime: &str, max: usize) -> Option<Vec<u8>> {
        let mut pipe = Async::new(File::from(self.request(mime)?)).ok()?;
        crate::core::within(READ_TOTAL, read_async(&mut pipe, max)).await.flatten()
    }

    /// One format at once, for a paste the shell waits on, so with tight bounds.
    fn read_now(&self, mime: &str) -> Option<Vec<u8>> {
        read_blocking(self.request(mime)?, PASTE_IDLE, PASTE_TOTAL, PASTE_MAX)
    }

    fn request(&self, mime: &str) -> Option<OwnedFd> {
        let (reader, writer) = std::io::pipe().ok()?;
        self.offer.receive(mime.into(), writer.as_fd());
        drop(writer);
        self.conn.flush().ok()?;
        Some(reader.into())
    }
}

struct Clipboard {
    conn: Connection,
    qh: QueueHandle<Shell>,
    manager: ExtDataControlManagerV1,
    seat: Option<WlSeat>,
    device: Option<ExtDataControlDeviceV1>,
    /// The clipboard, then the primary selection.
    held: [Selection; 2],
    /// Speshell's offers, by the same index.
    sources: [Option<ExtDataControlSourceV1>; 2],
    /// Whether the compositor has told the clipboard's selection since the device was made.
    announced: bool,
    watcher: Option<Rc<dyn Fn(Selection)>>,
}

impl Clipboard {
    fn release(&mut self) {
        for source in self.sources.iter_mut().filter_map(Option::take) {
            source.destroy();
        }
        if let Some(device) = self.device.take() {
            device.destroy();
        }
        self.held = Default::default();
        self.announced = false;
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        self.release();
        self.manager.destroy();
    }
}

thread_local! {
    static CLIPBOARD: RefCell<Option<Clipboard>> = const { RefCell::new(None) };
}

fn with<T>(f: impl FnOnce(&mut Clipboard) -> Option<T>) -> Option<T> {
    CLIPBOARD.with(|c| c.borrow_mut().as_mut().and_then(f))
}

fn slot(kind: Kind) -> Option<usize> {
    match kind {
        Kind::DefaultClipboard => Some(0),
        Kind::SelectionClipboard => Some(1),
        _ => None,
    }
}

pub(super) fn init(conn: &Connection, globals: &GlobalList, qh: &QueueHandle<Shell>, seat: Option<&WlSeat>) {
    let Ok(manager) = globals.bind::<ExtDataControlManagerV1, _, _>(qh, 1..=1, Noop) else { return };
    CLIPBOARD.set(Some(Clipboard {
        conn: conn.clone(),
        qh: qh.clone(),
        manager,
        seat: None,
        device: None,
        held: Default::default(),
        sources: Default::default(),
        announced: false,
        watcher: None,
    }));
    if let Some(seat) = seat {
        bind_seat(seat, qh);
    }
}

pub(super) fn clear() {
    CLIPBOARD.set(None);
}

pub(super) fn bind_seat(seat: &WlSeat, qh: &QueueHandle<Shell>) {
    with(|c| {
        if c.device.is_none() && c.seat.as_ref().is_none_or(|s| s == seat) {
            c.seat = Some(seat.clone());
            c.device = Some(c.manager.get_data_device(seat, qh, Device));
        }
        Some(())
    });
}

pub(super) fn on_seat_removed(removed: &WlSeat, replacement: Option<&WlSeat>, qh: &QueueHandle<Shell>) {
    let rebind = with(|c| {
        (c.seat.as_ref() == Some(removed)).then(|| {
            c.release();
            c.seat = None;
        })
    });
    if rebind.is_some()
        && let Some(seat) = replacement
    {
        bind_seat(seat, qh);
    }
}

/// Whether the compositor lets Speshell see and set the clipboard.
pub fn supported() -> bool {
    with(|_| Some(())).is_some()
}

/// Tells `f` each new clipboard selection of another client's, starting with the current one.
pub fn watch(f: impl Fn(Selection) + 'static) {
    let f: Rc<dyn Fn(Selection)> = Rc::new(f);
    if let Some(current) = with(|c| {
        c.watcher = Some(f.clone());
        c.announced.then(|| c.held[0].clone())
    }) {
        f(current);
    }
}

/// Offers `formats` as the clipboard; false when there is no clipboard to set.
pub fn set(formats: Formats) -> bool {
    offer(0, Arc::new(formats), None)
}

/// Offers `formats` as the clipboard, and as the primary selection too with `primary`. Gives the loan
/// to take back, and tells each time an app reads it.
pub fn lend(formats: Formats, primary: bool) -> Option<(Arc<Formats>, Receiver<()>)> {
    let (read, reads) = async_channel::unbounded();
    let loan = Arc::new(formats);
    let lent = (!primary || offer(1, loan.clone(), Some(read.clone()))) && offer(0, loan.clone(), Some(read));
    lent.then_some((loan, reads))
}

/// Whether the clipboard still holds a loan.
pub fn lends(loan: &Arc<Formats>) -> bool {
    with(|c| matches!(&c.held[0], Selection::Ours(held) if Arc::ptr_eq(held, loan)).then_some(())).is_some()
}

/// Ends a loan: empties what still offers it.
pub fn take_back(loan: &Arc<Formats>) {
    with(|c| {
        let device = c.device.as_ref()?;
        for slot in 0..2 {
            if !matches!(&c.held[slot], Selection::Ours(held) if Arc::ptr_eq(held, loan)) {
                continue;
            }
            if slot == 0 {
                device.set_selection(None);
            } else {
                device.set_primary_selection(None);
            }
            c.held[slot] = Selection::Empty;
            if let Some(source) = c.sources[slot].take() {
                source.destroy();
            }
        }
        c.conn.flush().ok()
    });
}

fn offer(slot: usize, formats: Arc<Formats>, read: Option<Sender<()>>) -> bool {
    with(|c| {
        let device = c.device.as_ref()?;
        let mut served = (*formats).clone();
        if let Some(text) = served.iter().find(|(mime, _)| TEXT.contains(&mime.as_str())).map(|(_, data)| data.clone()) {
            for alias in TEXT.into_iter().filter(|alias| formats.iter().all(|(mime, _)| mime != alias)) {
                served.push((alias.into(), text.clone()));
            }
        }
        let names: Vec<String> = served.iter().map(|(mime, _)| mime.clone()).collect();
        let source = c.manager.create_data_source(&c.qh, Served { formats: served, read });
        for mime in names.into_iter().chain([OWN.into()]) {
            source.offer(mime);
        }
        if slot == 0 {
            device.set_selection(Some(&source));
        } else {
            device.set_primary_selection(Some(&source));
        }
        if let Some(old) = c.sources[slot].replace(source) {
            old.destroy();
        }
        c.held[slot] = Selection::Ours(formats);
        let _ = c.conn.flush();
        Some(())
    })
    .is_some()
}

/// Offers `text` as the clipboard, or as the primary selection.
pub fn copy(text: &str, kind: Kind) {
    let formats = vec![(TEXT[0].to_string(), Arc::from(text.as_bytes()))];
    match slot(kind) {
        Some(0) => {
            set(formats);
        }
        Some(slot) => {
            offer(slot, Arc::new(formats), None);
        }
        None => {}
    }
}

thread_local! {
    static LOCAL: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// Insert through TextInput's native undo stack without changing the system clipboard.
pub fn paste_local(text: &'static str, paste: impl FnOnce()) {
    let previous = LOCAL.replace(Some(text));
    paste();
    LOCAL.set(previous);
}

/// Slint's paste: the selection's text.
pub(super) fn paste(kind: Kind) -> Option<String> {
    if let Some(text) = LOCAL.take() {
        return Some(text.into());
    }
    let held = with(|c| Some(c.held[slot(kind)?].clone()))?;
    let bytes = match held {
        Selection::Ours(formats) => formats.iter().find(|(mime, _)| TEXT.contains(&mime.as_str()))?.1.to_vec(),
        Selection::Theirs(offer) => offer.read_now(TEXT.into_iter().find(|text| offer.mimes.iter().any(|mime| mime == text))?)?,
        Selection::Empty => return None,
    };
    String::from_utf8(bytes).ok()
}

fn announce(slot: usize, offer: Option<ExtDataControlOfferV1>) {
    let mimes = offer.as_ref().and_then(|o| o.data::<Mimes>()).map(Mimes::take).unwrap_or_default();
    if let Some(own) = offer.as_ref().filter(|_| mimes.iter().any(|mime| mime == OWN)) {
        // Speshell's own offer, already held as such.
        own.destroy();
        return;
    }
    let told = with(|c| {
        let selection = match offer {
            Some(offer) => Selection::Theirs(Rc::new(Offer { offer, mimes, conn: c.conn.clone() })),
            None => Selection::Empty,
        };
        c.held[slot] = selection.clone();
        if slot > 0 {
            return None;
        }
        c.announced = true;
        Some((c.watcher.clone()?, selection))
    });
    if let Some((watcher, selection)) = told {
        watcher(selection);
    }
}

// ── Wayland dispatch ──

#[derive(Default)]
struct Mimes(Mutex<Vec<String>>);

impl Mimes {
    fn take(&self) -> Vec<String> {
        self.0.lock().map(|mut mimes| std::mem::take(&mut *mimes)).unwrap_or_default()
    }
}

impl Dispatch2<ExtDataControlOfferV1, Shell> for Mimes {
    fn event(&self, _: &mut Shell, _: &ExtDataControlOfferV1, event: ext_data_control_offer_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event
            && let Ok(mut mimes) = self.0.lock()
        {
            mimes.push(mime_type);
        }
    }
}

struct Device;

impl Dispatch2<ExtDataControlDeviceV1, Shell> for Device {
    fn event(&self, _: &mut Shell, _: &ExtDataControlDeviceV1, event: ext_data_control_device_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        match event {
            ext_data_control_device_v1::Event::Selection { id } => announce(0, id),
            ext_data_control_device_v1::Event::PrimarySelection { id } => announce(1, id),
            ext_data_control_device_v1::Event::Finished => {
                with(|c| {
                    c.release();
                    Some(())
                });
            }
            _ => {}
        }
    }

    fn event_created_child(_: u16, qh: &QueueHandle<Shell>) -> Arc<dyn ObjectData> {
        qh.make_data::<ExtDataControlOfferV1, _>(Mimes::default())
    }
}

/// What one of Speshell's offers serves, and who hears that it was read.
struct Served {
    formats: Formats,
    read: Option<Sender<()>>,
}

impl Dispatch2<ExtDataControlSourceV1, Shell> for Served {
    fn event(&self, _: &mut Shell, source: &ExtDataControlSourceV1, event: ext_data_control_source_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        match event {
            ext_data_control_source_v1::Event::Send { mime_type, fd } => {
                if let Some((_, data)) = self.formats.iter().find(|(mime, _)| *mime == mime_type) {
                    send(fd, data.clone());
                    if let Some(read) = &self.read {
                        let _ = read.try_send(());
                    }
                }
            }
            ext_data_control_source_v1::Event::Cancelled => {
                source.destroy();
                with(|c| {
                    let slot = c.sources.iter().position(|s| s.as_ref() == Some(source))?;
                    c.sources[slot] = None;
                    if matches!(c.held[slot], Selection::Ours(_)) {
                        c.held[slot] = Selection::Empty;
                    }
                    Some(())
                });
            }
            _ => {}
        }
    }
}

// ── Pipes ──

/// Writes `data` to a reader's descriptor: on the loop for a pipe or socket, on a thread for a
/// regular file or character device, which epoll refuses (as with `wl-paste > out.txt`).
fn send(fd: OwnedFd, data: Arc<[u8]>) {
    let mut file = File::from(fd);
    if file.metadata().is_ok_and(|m| m.is_file() || m.file_type().is_char_device()) {
        std::thread::spawn(move || {
            let _ = file.write_all(&data);
        });
        return;
    }
    let Ok(mut pipe) = Async::new(file) else { return };
    let _ = slint::spawn_local(async move {
        crate::core::within(SEND_TIMEOUT, pipe.write_all(&data)).await;
    });
}

async fn read_async(pipe: &mut Async<File>, max: usize) -> Option<Vec<u8>> {
    let (mut out, mut buf) = (Vec::new(), [0u8; 8192]);
    loop {
        match crate::core::within(READ_IDLE, pipe.read(&mut buf)).await? {
            Ok(0) => return Some(out),
            Ok(n) if out.len() + n <= max => out.extend_from_slice(&buf[..n]),
            _ => return None,
        }
    }
}

/// Reads to the end, or None when the writer goes quiet for `idle`, takes over `total` or
/// sends over `max` bytes.
fn read_blocking(fd: OwnedFd, idle: Duration, total: Duration, max: usize) -> Option<Vec<u8>> {
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } != 0 {
        return None;
    }
    let mut reader = File::from(fd);
    let end = Instant::now() + total;
    let (mut out, mut buf) = (Vec::new(), [0u8; 8192]);
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        let mut poll = libc::pollfd { fd: reader.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        match unsafe { libc::poll(&mut poll, 1, left.min(idle).as_millis() as i32) } {
            0 => return None,
            rc if rc < 0 && std::io::Error::last_os_error().kind() == ErrorKind::Interrupted => continue,
            rc if rc < 0 => return None,
            _ => {}
        }
        loop {
            match reader.read(&mut buf) {
                Ok(0) => return Some(out),
                Ok(n) if out.len() + n <= max => out.extend_from_slice(&buf[..n]),
                Ok(_) => return None,
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pipe() -> (OwnedFd, std::io::PipeWriter) {
        let (reader, writer) = std::io::pipe().unwrap();
        (reader.into(), writer)
    }

    #[test]
    fn a_blocking_read_takes_what_comes_and_gives_up_on_stalls_and_floods() {
        let (r, mut w) = pipe();
        w.write_all(b"hello clipboard").unwrap();
        drop(w);
        assert_eq!(read_blocking(r, PASTE_IDLE, PASTE_TOTAL, PASTE_MAX).as_deref(), Some(&b"hello clipboard"[..]));

        let (r, _w) = pipe();
        let start = Instant::now();
        assert_eq!(read_blocking(r, Duration::from_millis(80), Duration::from_millis(200), PASTE_MAX), None);
        assert!(start.elapsed() < Duration::from_millis(160), "{:?}", start.elapsed());

        let (r, mut w) = pipe();
        let trickle = std::thread::spawn(move || {
            while w.write_all(b"a").is_ok() {
                std::thread::sleep(Duration::from_millis(30));
            }
        });
        let start = Instant::now();
        assert_eq!(read_blocking(r, Duration::from_millis(100), Duration::from_millis(180), PASTE_MAX), None);
        assert!(start.elapsed() < Duration::from_millis(260), "{:?}", start.elapsed());
        trickle.join().unwrap();

        let (r, mut w) = pipe();
        let flood = std::thread::spawn(move || while w.write_all(&[b'x'; 4096]).is_ok() {});
        assert_eq!(read_blocking(r, PASTE_IDLE, PASTE_TOTAL, 8192), None);
        flood.join().unwrap();
    }
}
