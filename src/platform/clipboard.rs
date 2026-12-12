//! Regular clipboard (`wl_data_device`) and primary selection
//! (`zwp_primary_selection_device_manager_v1`) backing Slint's `DefaultClipboard` and
//! `SelectionClipboard` hooks.

use std::{
    cell::RefCell,
    io::{ErrorKind, Read, Write},
    os::fd::{AsFd, AsRawFd, OwnedFd, RawFd},
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use async_io::Async;
use slint::platform::Clipboard as SlintClipboard;
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    reexports::{
        protocols::wp::primary_selection::zv1::client::{
            zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
            zwp_primary_selection_device_v1::{self, ZwpPrimarySelectionDeviceV1},
            zwp_primary_selection_offer_v1::{self, ZwpPrimarySelectionOfferV1},
            zwp_primary_selection_source_v1::{self, ZwpPrimarySelectionSourceV1},
        },
        protocols_wlr::data_control::v1::client::{
            zwlr_data_control_device_v1::{self, ZwlrDataControlDeviceV1},
            zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
            zwlr_data_control_offer_v1::{self, ZwlrDataControlOfferV1},
            zwlr_data_control_source_v1::{self, ZwlrDataControlSourceV1},
        },
    },
};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    backend::ObjectData,
    globals::GlobalList,
    protocol::{
        wl_callback::{self, WlCallback},
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::WlDataDeviceManager,
        wl_data_offer::{self, WlDataOffer},
        wl_data_source::{self, WlDataSource},
        wl_seat::WlSeat,
    },
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};

use super::{Noop, Shell};

pub const SELF_MIME: &str = "application/x-speshell-self";
const TEXT: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
/// Max wait with no bytes from another client's clipboard pipe before giving up.
const PASTE_IDLE_TIMEOUT: Duration = Duration::from_millis(100);
/// Max total wall time for a single synchronous paste from another client.
const PASTE_TOTAL_TIMEOUT: Duration = Duration::from_millis(250);
/// Upper bound on text pasted into the shell (protects against runaway sources).
const PASTE_MAX_BYTES: usize = 4 * 1024 * 1024;
/// How long to skip re-polling an offer that just timed out before trying again.
const HUNG_COOLDOWN: Duration = Duration::from_secs(2);
/// Max wait when serving our own clipboard to a slow or stalled peer.
const SEND_TIMEOUT: Duration = Duration::from_secs(2);
/// Async data-control receive timeouts (idle per chunk, total transfer).
const WATCH_IDLE_TIMEOUT: Duration = Duration::from_millis(500);
const WATCH_TOTAL_TIMEOUT: Duration = Duration::from_secs(2);

enum ControlManager {
    Ext(ExtDataControlManagerV1),
    Wlr(ZwlrDataControlManagerV1),
}

enum ControlDevice {
    Ext(ExtDataControlDeviceV1),
    Wlr(ZwlrDataControlDeviceV1),
}

#[derive(PartialEq, Eq)]
enum ControlSource {
    Ext(ExtDataControlSourceV1),
    Wlr(ZwlrDataControlSourceV1),
}

impl ControlSource {
    fn destroy(&self) {
        match self {
            Self::Ext(s) => s.destroy(),
            Self::Wlr(s) => s.destroy(),
        }
    }
}

enum ControlOffer {
    Ext(ExtDataControlOfferV1),
    Wlr(ZwlrDataControlOfferV1),
}

impl ControlOffer {
    fn receive(&self, mime: String, fd: std::os::fd::BorrowedFd<'_>) {
        match self {
            Self::Ext(o) => o.receive(mime, fd),
            Self::Wlr(o) => o.receive(mime, fd),
        }
    }

    fn destroy(&self) {
        match self {
            Self::Ext(o) => o.destroy(),
            Self::Wlr(o) => o.destroy(),
        }
    }
}

/// An incoming clipboard selection announced over `ext-data-control-v1` or
/// `wlr-data-control-v1`. Dropping it destroys the underlying Wayland offer.
pub struct SelectionOffer {
    mimes: Vec<String>,
    offer: Option<ControlOffer>,
    conn: Connection,
}

impl Drop for SelectionOffer {
    fn drop(&mut self) {
        if let Some(offer) = self.offer.take() {
            offer.destroy();
        }
    }
}

impl SelectionOffer {
    pub fn mimes(&self) -> &[String] {
        &self.mimes
    }

    /// Reads `mime` asynchronously on the event loop (bounded by timeout and `max_bytes`).
    pub fn receive(mut self, mime: &str, max_bytes: usize, done: impl FnOnce(Option<Vec<u8>>) + 'static) {
        let Some(offer) = self.offer.take() else { return done(None) };
        let Ok((reader, writer)) = std::io::pipe() else {
            offer.destroy();
            return done(None);
        };
        offer.receive(mime.to_string(), writer.as_fd());
        drop(writer);
        if self.conn.flush().is_err() {
            offer.destroy();
            return done(None);
        }
        let reader: OwnedFd = reader.into();
        let Ok(async_fd) = Async::new(reader) else {
            offer.destroy();
            return done(None);
        };
        let _ = slint::spawn_local(async move {
            let data = read_pipe_async(&async_fd, max_bytes).await;
            offer.destroy();
            done(data);
        });
    }
}

type WatchCallback = Rc<dyn Fn(Option<SelectionOffer>)>;

struct OfferSlot<T> {
    offer: T,
    timed_out_at: Option<Instant>,
}

impl<T> OfferSlot<T> {
    fn new(offer: T) -> Self {
        Self { offer, timed_out_at: None }
    }

    fn in_cooldown(&self) -> bool {
        self.timed_out_at.is_some_and(|t| t.elapsed() < HUNG_COOLDOWN)
    }
}

struct Clipboard {
    conn: Connection,
    qh: QueueHandle<Shell>,
    /// The last input event's serial, required when taking a selection.
    serial: u32,
    data_manager: Option<WlDataDeviceManager>,
    data_device: Option<WlDataDevice>,
    data_offer: Option<OfferSlot<WlDataOffer>>,
    data_copied: Option<(WlDataSource, String)>,
    primary_manager: Option<ZwpPrimarySelectionDeviceManagerV1>,
    primary_device: Option<ZwpPrimarySelectionDeviceV1>,
    primary_offer: Option<OfferSlot<ZwpPrimarySelectionOfferV1>>,
    primary_copied: Option<(ZwpPrimarySelectionSourceV1, String)>,
    control_manager: Option<ControlManager>,
    control_device: Option<ControlDevice>,
    /// False until the initial sync after binding the data-control device completes, so
    /// pre-existing clipboard contents at shell startup are never pulled.
    control_ready: bool,
    /// Our own data-control selection, plus its UTF-8 text (if any) so in-shell pastes
    /// answer immediately without round-tripping through our own loop.
    control_copied: Option<(ControlSource, Option<String>)>,
    control_watcher: Option<WatchCallback>,
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        if let Some(slot) = self.data_offer.take() {
            slot.offer.destroy();
        }
        if let Some((source, _)) = self.data_copied.take() {
            source.destroy();
        }
        if let Some(device) = self.data_device.take()
            && device.version() >= 2
        {
            device.release();
        }
        if let Some(slot) = self.primary_offer.take() {
            slot.offer.destroy();
        }
        if let Some((source, _)) = self.primary_copied.take() {
            source.destroy();
        }
        if let Some(device) = self.primary_device.take() {
            device.destroy();
        }
        if let Some(manager) = self.primary_manager.take() {
            manager.destroy();
        }
        if let Some((source, _)) = self.control_copied.take() {
            source.destroy();
        }
        if let Some(device) = self.control_device.take() {
            match device {
                ControlDevice::Ext(d) => d.destroy(),
                ControlDevice::Wlr(d) => d.destroy(),
            }
        }
        if let Some(manager) = self.control_manager.take() {
            match manager {
                ControlManager::Ext(m) => m.destroy(),
                ControlManager::Wlr(m) => m.destroy(),
            }
        }
    }
}

thread_local! {
    static CLIPBOARD: RefCell<Option<Clipboard>> = const { RefCell::new(None) };
}

fn with<T>(f: impl FnOnce(&mut Clipboard) -> Option<T>) -> Option<T> {
    CLIPBOARD.with(|c| c.borrow_mut().as_mut().and_then(f))
}

pub(super) fn init(conn: &Connection, globals: &GlobalList, qh: &QueueHandle<Shell>, seat: Option<&WlSeat>) {
    let data_manager: Option<WlDataDeviceManager> = globals.bind(qh, 1..=3, Noop).ok();
    let primary_manager: Option<ZwpPrimarySelectionDeviceManagerV1> = globals.bind(qh, 1..=1, Noop).ok();
    let control_manager = globals
        .bind::<ExtDataControlManagerV1, _, _>(qh, 1..=1, Noop)
        .ok()
        .map(ControlManager::Ext)
        .or_else(|| globals.bind::<ZwlrDataControlManagerV1, _, _>(qh, 1..=2, Noop).ok().map(ControlManager::Wlr));
    if data_manager.is_none() && primary_manager.is_none() && control_manager.is_none() {
        return;
    }
    CLIPBOARD.set(Some(Clipboard {
        conn: conn.clone(),
        qh: qh.clone(),
        serial: 0,
        data_manager,
        data_device: None,
        data_offer: None,
        data_copied: None,
        primary_manager,
        primary_device: None,
        primary_offer: None,
        primary_copied: None,
        control_manager,
        control_device: None,
        control_ready: false,
        control_copied: None,
        control_watcher: None,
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
        if let Some(manager) = &c.data_manager {
            c.data_device.get_or_insert_with(|| manager.get_data_device(seat, qh, Selection));
        }
        if let Some(manager) = &c.primary_manager {
            c.primary_device.get_or_insert_with(|| manager.get_device(seat, qh, PrimarySelection));
        }
        if c.control_device.is_none()
            && let Some(manager) = &c.control_manager
        {
            c.control_ready = false;
            c.control_device = Some(match manager {
                ControlManager::Ext(m) => ControlDevice::Ext(m.get_data_device(seat, qh, ExtControlDevice)),
                ControlManager::Wlr(m) => ControlDevice::Wlr(m.get_data_device(seat, qh, WlrControlDevice)),
            });
            let _ = c.conn.display().sync(qh, ControlSync);
            let _ = c.conn.flush();
        }
        Some(())
    });
}

/// Whether the compositor advertises `ext-data-control-v1` or `wlr-data-control-v1`.
pub fn data_control_supported() -> bool {
    with(|c| Some(c.control_manager.is_some())).unwrap_or(false)
}

/// Registers the listener called on every new clipboard selection (`Some(offer)`) or when
/// the data-control device stops (`None`).
pub fn watch_clipboard(f: impl Fn(Option<SelectionOffer>) + 'static) {
    with(|c| {
        c.control_watcher = Some(Rc::new(f));
        Some(())
    });
}

/// Sets the regular clipboard selection without requiring an input serial via data-control,
/// falling back to `wl_data_device` for UTF-8 text when data-control is unavailable.
pub fn set_clipboard(mimes: &[&str], data: Vec<u8>) -> bool {
    let mut text_fallback = mimes.iter().any(|m| TEXT.contains(m)).then(|| String::from_utf8(data.clone()).ok()).flatten();
    with(|c| {
        if let (Some(manager), Some(device)) = (&c.control_manager, &c.control_device) {
            let shared: Arc<[u8]> = Arc::from(data);
            let source = match (manager, device) {
                (ControlManager::Ext(m), ControlDevice::Ext(d)) => {
                    let s = m.create_data_source(&c.qh, ControlSourceData(shared));
                    for mime in mimes {
                        s.offer((*mime).into());
                    }
                    s.offer(SELF_MIME.into());
                    d.set_selection(Some(&s));
                    ControlSource::Ext(s)
                }
                (ControlManager::Wlr(m), ControlDevice::Wlr(d)) => {
                    let s = m.create_data_source(&c.qh, ControlSourceData(shared));
                    for mime in mimes {
                        s.offer((*mime).into());
                    }
                    s.offer(SELF_MIME.into());
                    d.set_selection(Some(&s));
                    ControlSource::Wlr(s)
                }
                _ => return Some(false),
            };
            if let Some((old, _)) = c.control_copied.replace((source, text_fallback.take())) {
                old.destroy();
            }
            if let Some((old, _)) = c.data_copied.take() {
                old.destroy();
            }
            let _ = c.conn.flush();
            return Some(true);
        }
        None
    })
    .unwrap_or_else(|| {
        if let Some(text) = text_fallback {
            copy(&text, SlintClipboard::DefaultClipboard);
            true
        } else {
            false
        }
    })
}

/// Keeps the serial of an input event, for taking a selection.
pub(super) fn input_serial(serial: u32) {
    with(|c| {
        c.serial = serial;
        Some(())
    });
}

/// The last input event's serial, once there was one.
pub(super) fn last_serial() -> Option<u32> {
    with(|c| (c.serial != 0).then_some(c.serial))
}

pub(super) fn copy(text: &str, kind: SlintClipboard) {
    with(|c| {
        match kind {
            SlintClipboard::DefaultClipboard => {
                let (Some(manager), Some(device)) = (&c.data_manager, &c.data_device) else { return None };
                let source = manager.create_data_source(&c.qh, Source(text.to_string()));
                for mime in TEXT {
                    source.offer(mime.into());
                }
                device.set_selection(Some(&source), c.serial);
                if let Some((old, _)) = c.data_copied.replace((source, text.to_string())) {
                    old.destroy();
                }
            }
            SlintClipboard::SelectionClipboard => {
                let (Some(manager), Some(device)) = (&c.primary_manager, &c.primary_device) else { return None };
                let source = manager.create_source(&c.qh, PrimarySource(text.to_string()));
                for mime in TEXT {
                    source.offer(mime.into());
                }
                device.set_selection(Some(&source), c.serial);
                if let Some((old, _)) = c.primary_copied.replace((source, text.to_string())) {
                    old.destroy();
                }
            }
            _ => return None,
        }
        let _ = c.conn.flush();
        Some(())
    });
}

pub(super) fn paste(kind: SlintClipboard) -> Option<String> {
    with(|c| match kind {
        SlintClipboard::DefaultClipboard => {
            // Asking ourselves through the compositor would wait on our own loop.
            if let Some((_, text)) = &c.data_copied {
                return Some(text.clone());
            }
            if let Some((_, text)) = &c.control_copied {
                return text.clone();
            }
            let slot = c.data_offer.as_mut()?;
            if slot.in_cooldown() {
                return None;
            }
            let mimes = slot.offer.data::<Mimes>()?.0.lock().ok()?.clone();
            let mime = TEXT.into_iter().find(|t| mimes.iter().any(|m| m == t))?;
            let (reader, writer) = std::io::pipe().ok()?;
            slot.offer.receive(mime.into(), writer.as_fd());
            drop(writer);
            c.conn.flush().ok()?;
            match read_pipe(reader, PASTE_IDLE_TIMEOUT, PASTE_TOTAL_TIMEOUT, PASTE_MAX_BYTES) {
                ReadOutcome::Ok(text) => {
                    slot.timed_out_at = None;
                    Some(text)
                }
                ReadOutcome::TimedOut => {
                    slot.timed_out_at = Some(Instant::now());
                    None
                }
                ReadOutcome::Failed => None,
            }
        }
        SlintClipboard::SelectionClipboard => {
            if let Some((_, text)) = &c.primary_copied {
                return Some(text.clone());
            }
            let slot = c.primary_offer.as_mut()?;
            if slot.in_cooldown() {
                return None;
            }
            let mimes = slot.offer.data::<PrimaryMimes>()?.0.lock().ok()?.clone();
            let mime = TEXT.into_iter().find(|t| mimes.iter().any(|m| m == t))?;
            let (reader, writer) = std::io::pipe().ok()?;
            slot.offer.receive(mime.into(), writer.as_fd());
            drop(writer);
            c.conn.flush().ok()?;
            match read_pipe(reader, PASTE_IDLE_TIMEOUT, PASTE_TOTAL_TIMEOUT, PASTE_MAX_BYTES) {
                ReadOutcome::Ok(text) => {
                    slot.timed_out_at = None;
                    Some(text)
                }
                ReadOutcome::TimedOut => {
                    slot.timed_out_at = Some(Instant::now());
                    None
                }
                ReadOutcome::Failed => None,
            }
        }
        _ => None,
    })
}

enum ReadOutcome {
    Ok(String),
    TimedOut,
    Failed,
}

fn set_nonblocking(fd: RawFd) -> bool {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    flags >= 0 && unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == 0
}

/// Non-blocking pipe read bounded by an idle timeout, a total wall-clock timeout, and a
/// byte cap so a hung or trickling source cannot stall the UI thread.
fn read_pipe(mut reader: std::io::PipeReader, idle_timeout: Duration, total_timeout: Duration, max_bytes: usize) -> ReadOutcome {
    let raw_fd = reader.as_raw_fd();
    if !set_nonblocking(raw_fd) {
        return ReadOutcome::Failed;
    }
    let start = Instant::now();
    let total_deadline = start + total_timeout;
    let mut idle_deadline = start + idle_timeout;
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let now = Instant::now();
        let deadline = total_deadline.min(idle_deadline);
        let Some(left) = deadline.checked_duration_since(now) else {
            return ReadOutcome::TimedOut;
        };
        let timeout_ms = left.as_millis().clamp(1, i32::MAX as u128) as i32;
        let mut pfd = libc::pollfd { fd: raw_fd, events: libc::POLLIN, revents: 0 };
        let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if rc == 0 {
            return ReadOutcome::TimedOut;
        }
        if rc < 0 {
            if std::io::Error::last_os_error().kind() == ErrorKind::Interrupted {
                continue;
            }
            return ReadOutcome::Failed;
        }
        if (pfd.revents & (libc::POLLERR | libc::POLLNVAL)) != 0 && (pfd.revents & libc::POLLIN) == 0 {
            return ReadOutcome::Failed;
        }
        loop {
            match reader.read(&mut buf) {
                Ok(0) => return String::from_utf8(out).map_or(ReadOutcome::Failed, ReadOutcome::Ok),
                Ok(n) => {
                    if out.len().saturating_add(n) > max_bytes {
                        return ReadOutcome::Failed;
                    }
                    out.extend_from_slice(&buf[..n]);
                    idle_deadline = Instant::now() + idle_timeout;
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return ReadOutcome::Failed,
            }
        }
    }
}

/// Non-blocking bounded write on a background thread so a stalled receiver cannot leak
/// a thread indefinitely.
fn send_pipe(fd: OwnedFd, text: String) {
    std::thread::spawn(move || {
        let _ = write_pipe(fd, text.as_bytes(), SEND_TIMEOUT);
    });
}

/// Async non-blocking pipe read on the event loop (zero threads) with idle, total, and
/// byte-cap bounds.
async fn read_pipe_async(fd: &Async<OwnedFd>, max_bytes: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    crate::core::within(WATCH_TOTAL_TIMEOUT, async {
        loop {
            let n = crate::core::within(
                WATCH_IDLE_TIMEOUT,
                fd.read_with(|fd| {
                    let rc = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
                    if rc < 0 { Err(std::io::Error::last_os_error()) } else { Ok(rc as usize) }
                }),
            )
            .await?
            .ok()?;
            if n == 0 {
                return Some(out);
            }
            if out.len().saturating_add(n) > max_bytes {
                return None;
            }
            out.extend_from_slice(&buf[..n]);
        }
    })
    .await
    .flatten()
}

/// Async non-blocking pipe write on the event loop (zero threads), bounded to `SEND_TIMEOUT`.
fn send_pipe_async(fd: OwnedFd, data: Arc<[u8]>) {
    let Ok(async_fd) = Async::new(fd) else { return };
    let _ = slint::spawn_local(async move {
        let _ = crate::core::within(SEND_TIMEOUT, async {
            let mut written = 0;
            while written < data.len() {
                let slice = &data[written..];
                match async_fd
                    .write_with(|fd| {
                        let rc = unsafe { libc::write(fd.as_raw_fd(), slice.as_ptr().cast(), slice.len()) };
                        if rc < 0 { Err(std::io::Error::last_os_error()) } else { Ok(rc as usize) }
                    })
                    .await
                {
                    Ok(0) | Err(_) => break,
                    Ok(n) => written += n,
                }
            }
        })
        .await;
    });
}

fn write_pipe(fd: OwnedFd, data: &[u8], timeout: Duration) -> bool {
    let raw_fd = fd.as_raw_fd();
    if !set_nonblocking(raw_fd) {
        return false;
    }
    let mut file = std::fs::File::from(fd);
    let deadline = Instant::now() + timeout;
    let mut written = 0;
    while written < data.len() {
        match file.write(&data[written..]) {
            Ok(0) => return false,
            Ok(n) => written += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                let Some(left) = deadline.checked_duration_since(Instant::now()) else { return false };
                let timeout_ms = left.as_millis().clamp(1, i32::MAX as u128) as i32;
                let mut pfd = libc::pollfd { fd: raw_fd, events: libc::POLLOUT, revents: 0 };
                let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
                if rc == 0 || (rc < 0 && std::io::Error::last_os_error().kind() != ErrorKind::Interrupted) {
                    return false;
                }
                if rc > 0 && (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
    true
}

/// User data of `wl_data_device`: keeps the regular selection's offer.
pub struct Selection;
impl Dispatch2<WlDataDevice, Shell> for Selection {
    fn event(&self, _: &mut Shell, _: &WlDataDevice, event: wl_data_device::Event, _: &Connection, _: &QueueHandle<Shell>) {
        match event {
            wl_data_device::Event::Selection { id } => {
                with(|c| std::mem::replace(&mut c.data_offer, id.map(OfferSlot::new))).inspect(|s| s.offer.destroy());
            }
            // Drags aren't taken.
            wl_data_device::Event::Enter { id: Some(offer), .. } => offer.destroy(),
            _ => {}
        }
    }
    fn event_created_child(_: u16, qh: &QueueHandle<Shell>) -> Arc<dyn ObjectData> {
        qh.make_data::<WlDataOffer, _>(Mimes::default())
    }
}

/// User data of a `wl_data_offer`: the mime types it offers.
#[derive(Default)]
pub struct Mimes(Mutex<Vec<String>>);
impl Dispatch2<WlDataOffer, Shell> for Mimes {
    fn event(&self, _: &mut Shell, _: &WlDataOffer, event: wl_data_offer::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if let wl_data_offer::Event::Offer { mime_type } = event
            && let Ok(mut mimes) = self.0.lock()
        {
            mimes.push(mime_type);
        }
    }
}

/// User data of a `wl_data_source`: the text copied by the shell.
pub struct Source(String);
impl Dispatch2<WlDataSource, Shell> for Source {
    fn event(&self, _: &mut Shell, source: &WlDataSource, event: wl_data_source::Event, _: &Connection, _: &QueueHandle<Shell>) {
        match event {
            wl_data_source::Event::Send { fd, .. } => send_pipe(fd, self.0.clone()),
            wl_data_source::Event::Cancelled => {
                source.destroy();
                with(|c| c.data_copied.take_if(|(s, _)| s == source));
            }
            _ => {}
        }
    }
}

/// User data of `zwp_primary_selection_device_v1`: keeps the primary selection's offer.
pub struct PrimarySelection;
impl Dispatch2<ZwpPrimarySelectionDeviceV1, Shell> for PrimarySelection {
    fn event(&self, _: &mut Shell, _: &ZwpPrimarySelectionDeviceV1, event: zwp_primary_selection_device_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if let zwp_primary_selection_device_v1::Event::Selection { id } = event {
            with(|c| std::mem::replace(&mut c.primary_offer, id.map(OfferSlot::new))).inspect(|s| s.offer.destroy());
        }
    }
    fn event_created_child(_: u16, qh: &QueueHandle<Shell>) -> Arc<dyn ObjectData> {
        qh.make_data::<ZwpPrimarySelectionOfferV1, _>(PrimaryMimes::default())
    }
}

/// User data of a `zwp_primary_selection_offer_v1`: the mime types it offers.
#[derive(Default)]
pub struct PrimaryMimes(Mutex<Vec<String>>);
impl Dispatch2<ZwpPrimarySelectionOfferV1, Shell> for PrimaryMimes {
    fn event(&self, _: &mut Shell, _: &ZwpPrimarySelectionOfferV1, event: zwp_primary_selection_offer_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if let zwp_primary_selection_offer_v1::Event::Offer { mime_type } = event
            && let Ok(mut mimes) = self.0.lock()
        {
            mimes.push(mime_type);
        }
    }
}

/// User data of a `zwp_primary_selection_source_v1`: the text selected in the shell.
pub struct PrimarySource(String);
impl Dispatch2<ZwpPrimarySelectionSourceV1, Shell> for PrimarySource {
    fn event(
        &self,
        _: &mut Shell,
        source: &ZwpPrimarySelectionSourceV1,
        event: zwp_primary_selection_source_v1::Event,
        _: &Connection,
        _: &QueueHandle<Shell>,
    ) {
        match event {
            zwp_primary_selection_source_v1::Event::Send { fd, .. } => send_pipe(fd, self.0.clone()),
            zwp_primary_selection_source_v1::Event::Cancelled => {
                source.destroy();
                with(|c| c.primary_copied.take_if(|(s, _)| s == source));
            }
            _ => {}
        }
    }
}

/// Marks the initial data-control selection sync done so only subsequent copies are watched.
struct ControlSync;
impl Dispatch2<WlCallback, Shell> for ControlSync {
    fn event(&self, _: &mut Shell, _: &WlCallback, event: wl_callback::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if matches!(event, wl_callback::Event::Done { .. }) {
            with(|c| {
                c.control_ready = true;
                Some(())
            });
        }
    }
}

fn deliver_control_selection(offer: Option<ControlOffer>, mimes: Vec<String>) {
    let Some((ready, conn, watcher)) = with(|c| Some((c.control_ready, c.conn.clone(), c.control_watcher.clone()))) else {
        if let Some(o) = offer {
            o.destroy();
        }
        return;
    };
    if !ready {
        if let Some(o) = offer {
            o.destroy();
        }
        return;
    }
    let Some(offer) = offer else { return };
    let Some(watcher) = watcher else {
        offer.destroy();
        return;
    };
    watcher(Some(SelectionOffer { mimes, offer: Some(offer), conn }));
}

fn control_device_finished() {
    let watcher = with(|c| {
        c.control_ready = false;
        if let Some(d) = c.control_device.take() {
            match d {
                ControlDevice::Ext(d) => d.destroy(),
                ControlDevice::Wlr(d) => d.destroy(),
            }
        }
        c.control_watcher.clone()
    });
    if let Some(watcher) = watcher {
        watcher(None);
    }
}

#[derive(Default)]
struct ControlMimes(Mutex<Vec<String>>);
struct ControlSourceData(Arc<[u8]>);

macro_rules! impl_control_dispatch {
    ($tag:ident, $variant:ident, $dev:ty, $dev_mod:ident, $offer:ty, $offer_mod:ident, $src:ty, $src_mod:ident) => {
        struct $tag;
        impl Dispatch2<$dev, Shell> for $tag {
            fn event(&self, _: &mut Shell, _: &$dev, event: $dev_mod::Event, _: &Connection, _: &QueueHandle<Shell>) {
                match event {
                    $dev_mod::Event::Selection { id } => {
                        let mimes = id.as_ref().and_then(|o| o.data::<ControlMimes>()).and_then(|m| m.0.lock().ok().map(|v| v.clone())).unwrap_or_default();
                        deliver_control_selection(id.map(ControlOffer::$variant), mimes);
                    }
                    $dev_mod::Event::PrimarySelection { id: Some(offer) } => offer.destroy(),
                    $dev_mod::Event::Finished => control_device_finished(),
                    _ => {}
                }
            }
            fn event_created_child(_: u16, qh: &QueueHandle<Shell>) -> Arc<dyn ObjectData> {
                qh.make_data::<$offer, _>(ControlMimes::default())
            }
        }
        impl Dispatch2<$offer, Shell> for ControlMimes {
            fn event(&self, _: &mut Shell, _: &$offer, event: $offer_mod::Event, _: &Connection, _: &QueueHandle<Shell>) {
                if let $offer_mod::Event::Offer { mime_type } = event && let Ok(mut mimes) = self.0.lock() {
                    mimes.push(mime_type);
                }
            }
        }
        impl Dispatch2<$src, Shell> for ControlSourceData {
            fn event(&self, _: &mut Shell, source: &$src, event: $src_mod::Event, _: &Connection, _: &QueueHandle<Shell>) {
                match event {
                    $src_mod::Event::Send { fd, .. } => send_pipe_async(fd, self.0.clone()),
                    $src_mod::Event::Cancelled => {
                        source.destroy();
                        with(|c| c.control_copied.take_if(|(s, _)| matches!(s, ControlSource::$variant(x) if x == source)));
                    }
                    _ => {}
                }
            }
        }
    };
}

impl_control_dispatch!(
    ExtControlDevice,
    Ext,
    ExtDataControlDeviceV1,
    ext_data_control_device_v1,
    ExtDataControlOfferV1,
    ext_data_control_offer_v1,
    ExtDataControlSourceV1,
    ext_data_control_source_v1
);
impl_control_dispatch!(
    WlrControlDevice,
    Wlr,
    ZwlrDataControlDeviceV1,
    zwlr_data_control_device_v1,
    ZwlrDataControlOfferV1,
    zwlr_data_control_offer_v1,
    ZwlrDataControlSourceV1,
    zwlr_data_control_source_v1
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_pipe_normal_and_empty() {
        let (r, mut w) = std::io::pipe().unwrap();
        w.write_all(b"hello clipboard").unwrap();
        drop(w);
        assert!(matches!(read_pipe(r, PASTE_IDLE_TIMEOUT, PASTE_TOTAL_TIMEOUT, PASTE_MAX_BYTES), ReadOutcome::Ok(s) if s == "hello clipboard"));

        let (r, w) = std::io::pipe().unwrap();
        drop(w);
        assert!(matches!(read_pipe(r, PASTE_IDLE_TIMEOUT, PASTE_TOTAL_TIMEOUT, PASTE_MAX_BYTES), ReadOutcome::Ok(s) if s.is_empty()));
    }

    #[test]
    fn read_pipe_hung_source_bounds_tightly() {
        let (r, _w) = std::io::pipe().unwrap();
        let t0 = Instant::now();
        let res = read_pipe(r, Duration::from_millis(80), Duration::from_millis(200), PASTE_MAX_BYTES);
        let elapsed = t0.elapsed();
        assert!(matches!(res, ReadOutcome::TimedOut));
        assert!(elapsed >= Duration::from_millis(70) && elapsed < Duration::from_millis(160), "elapsed={elapsed:?}");
    }

    #[test]
    fn read_pipe_trickling_source_hits_total_bound() {
        let (r, mut w) = std::io::pipe().unwrap();
        let handle = std::thread::spawn(move || {
            for _ in 0..20 {
                if w.write_all(b"a").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
        });
        let t0 = Instant::now();
        let res = read_pipe(r, Duration::from_millis(100), Duration::from_millis(180), PASTE_MAX_BYTES);
        let elapsed = t0.elapsed();
        assert!(matches!(res, ReadOutcome::TimedOut));
        assert!(elapsed < Duration::from_millis(260), "elapsed={elapsed:?}");
        let _ = handle.join();
    }

    #[test]
    fn read_pipe_enforces_byte_cap() {
        let (r, mut w) = std::io::pipe().unwrap();
        let handle = std::thread::spawn(move || {
            let chunk = [b'x'; 4096];
            for _ in 0..10 {
                if w.write_all(&chunk).is_err() {
                    break;
                }
            }
        });
        let res = read_pipe(r, PASTE_IDLE_TIMEOUT, PASTE_TOTAL_TIMEOUT, 8192);
        assert!(matches!(res, ReadOutcome::Failed));
        let _ = handle.join();
    }
}
