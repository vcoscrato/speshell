//! Regular clipboard (`wl_data_device`), primary selection (`zwp_primary_selection`), and
//! background clipboard monitoring/writing (`ext-data-control-v1` / `wlr-data-control-v1`).

use std::{
    cell::RefCell,
    io::{ErrorKind, Read, Write},
    os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd},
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
const PASTE_IDLE_TIMEOUT: Duration = Duration::from_millis(100);
const PASTE_TOTAL_TIMEOUT: Duration = Duration::from_millis(250);
const PASTE_MAX_BYTES: usize = 4 * 1024 * 1024;
const HUNG_COOLDOWN: Duration = Duration::from_secs(2);
const SEND_TIMEOUT: Duration = Duration::from_secs(2);
const WATCH_IDLE_TIMEOUT: Duration = Duration::from_millis(500);
const WATCH_TOTAL_TIMEOUT: Duration = Duration::from_secs(2);

macro_rules! control_pair {
    ($name:ident, $ext:ty, $wlr:ty) => {
        enum $name {
            Ext($ext),
            Wlr($wlr),
        }
        impl $name {
            fn destroy(&self) {
                match self {
                    Self::Ext(x) if x.is_alive() => x.destroy(),
                    Self::Wlr(x) if x.is_alive() => x.destroy(),
                    _ => {}
                }
            }
        }
    };
}

control_pair!(ControlManager, ExtDataControlManagerV1, ZwlrDataControlManagerV1);
control_pair!(ControlDevice, ExtDataControlDeviceV1, ZwlrDataControlDeviceV1);
control_pair!(ControlSource, ExtDataControlSourceV1, ZwlrDataControlSourceV1);
control_pair!(ControlOffer, ExtDataControlOfferV1, ZwlrDataControlOfferV1);

impl ControlOffer {
    fn receive(&self, mime: String, fd: BorrowedFd<'_>) {
        match self {
            Self::Ext(o) => o.receive(mime, fd),
            Self::Wlr(o) => o.receive(mime, fd),
        }
    }
}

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

#[derive(Default)]
struct Slots {
    seat: Option<WlSeat>,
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
    control_ready: bool,
    control_copied: Option<(ControlSource, Option<String>)>,
    control_watcher: Option<WatchCallback>,
}

struct Clipboard {
    conn: Connection,
    qh: QueueHandle<Shell>,
    s: Slots,
}

impl std::ops::Deref for Clipboard {
    type Target = Slots;
    fn deref(&self) -> &Slots {
        &self.s
    }
}
impl std::ops::DerefMut for Clipboard {
    fn deref_mut(&mut self) -> &mut Slots {
        &mut self.s
    }
}

impl Clipboard {
    fn drop_devices(&mut self) {
        if let Some(slot) = self.data_offer.take() {
            slot.offer.destroy();
        }
        if let Some((s, _)) = self.data_copied.take()
            && s.is_alive()
        {
            s.destroy();
        }
        if let Some(d) = self.data_device.take()
            && d.version() >= 2
        {
            d.release();
        }
        if let Some(slot) = self.primary_offer.take() {
            slot.offer.destroy();
        }
        if let Some((s, _)) = self.primary_copied.take()
            && s.is_alive()
        {
            s.destroy();
        }
        if let Some(d) = self.primary_device.take() {
            d.destroy();
        }
        if let Some((s, _)) = self.control_copied.take() {
            s.destroy();
        }
        if let Some(d) = self.control_device.take() {
            d.destroy();
        }
        self.control_ready = false;
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        self.drop_devices();
        if let Some(m) = self.primary_manager.take() {
            m.destroy();
        }
        if let Some(m) = self.control_manager.take() {
            m.destroy();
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
    CLIPBOARD.set(Some(Clipboard { conn: conn.clone(), qh: qh.clone(), s: Slots { data_manager, primary_manager, control_manager, ..Slots::default() } }));
    if let Some(seat) = seat {
        bind_seat(seat, qh);
    }
}

pub(super) fn clear() {
    CLIPBOARD.set(None);
}

pub(super) fn bind_seat(seat: &WlSeat, qh: &QueueHandle<Shell>) {
    with(|c| {
        if c.seat.is_none() {
            c.seat = Some(seat.clone());
        } else if c.seat.as_ref() != Some(seat) {
            return Some(());
        }
        let s = &mut c.s;
        if let Some(manager) = &s.data_manager {
            s.data_device.get_or_insert_with(|| manager.get_data_device(seat, qh, Selection));
        }
        if let Some(manager) = &s.primary_manager {
            s.primary_device.get_or_insert_with(|| manager.get_device(seat, qh, PrimarySelection));
        }
        if s.control_device.is_none()
            && let Some(manager) = &s.control_manager
        {
            s.control_ready = false;
            s.control_device = Some(match manager {
                ControlManager::Ext(m) => ControlDevice::Ext(m.get_data_device(seat, qh, ExtControlDevice)),
                ControlManager::Wlr(m) => ControlDevice::Wlr(m.get_data_device(seat, qh, WlrControlDevice)),
            });
            let _ = c.conn.display().sync(qh, ControlSync);
            let _ = c.conn.flush();
        }
        Some(())
    });
}

pub(super) fn on_seat_removed(removed: &WlSeat, replacement: Option<&WlSeat>, qh: &QueueHandle<Shell>) {
    let rebind = with(|c| {
        if c.seat.as_ref() != Some(removed) {
            return None;
        }
        c.drop_devices();
        c.seat = None;
        Some(())
    })
    .is_some();
    if rebind && let Some(seat) = replacement {
        bind_seat(seat, qh);
    }
}

pub fn data_control_supported() -> bool {
    with(|c| Some(c.control_manager.is_some())).unwrap_or(false)
}

pub fn watch_clipboard(f: impl Fn(Option<SelectionOffer>) + 'static) {
    with(|c| {
        c.control_watcher = Some(Rc::new(f));
        Some(())
    });
}

pub fn set_clipboard(mimes: &[&str], data: Vec<u8>) -> bool {
    let mut text_fallback = mimes.iter().any(|m| TEXT.contains(m)).then(|| String::from_utf8(data.clone()).ok()).flatten();
    with(|c| {
        let (Some(manager), Some(device)) = (&c.control_manager, &c.control_device) else { return None };
        let shared: Arc<[u8]> = Arc::from(data);
        macro_rules! bind_ctrl {
            ($m:expr, $d:expr, $var:ident) => {{
                let s = $m.create_data_source(&c.qh, SourceData(shared));
                for mime in mimes.iter().copied().chain([SELF_MIME]) {
                    s.offer(mime.into());
                }
                $d.set_selection(Some(&s));
                ControlSource::$var(s)
            }};
        }
        let source = match (manager, device) {
            (ControlManager::Ext(m), ControlDevice::Ext(d)) => bind_ctrl!(m, d, Ext),
            (ControlManager::Wlr(m), ControlDevice::Wlr(d)) => bind_ctrl!(m, d, Wlr),
            _ => return Some(false),
        };
        if let Some((old, _)) = c.control_copied.replace((source, text_fallback.take())) {
            old.destroy();
        }
        if let Some((old, _)) = c.data_copied.take()
            && old.is_alive()
        {
            old.destroy();
        }
        let _ = c.conn.flush();
        Some(true)
    })
    .unwrap_or_else(|| {
        text_fallback.is_some_and(|text| {
            copy(&text, SlintClipboard::DefaultClipboard);
            true
        })
    })
}

pub(super) fn input_serial(serial: u32) {
    with(|c| {
        c.serial = serial;
        Some(())
    });
}

pub(super) fn last_serial() -> Option<u32> {
    with(|c| (c.serial != 0).then_some(c.serial))
}

pub(super) fn copy(text: &str, kind: SlintClipboard) {
    with(|c| {
        let shared: Arc<[u8]> = Arc::from(text.as_bytes());
        macro_rules! set_sel {
            ($mgr:expr, $dev:expr, $create:ident, $mimes:expr, $slot:expr) => {{
                let (Some(m), Some(d)) = ($mgr, $dev) else { return None };
                let source = m.$create(&c.qh, SourceData(shared));
                for mime in $mimes {
                    source.offer(mime.into());
                }
                d.set_selection(Some(&source), c.serial);
                let old = if c.serial != 0 { $slot.replace((source, text.to_string())) } else { $slot.take() };
                if let Some((old, _)) = old
                    && old.is_alive()
                {
                    old.destroy();
                }
            }};
        }
        match kind {
            SlintClipboard::DefaultClipboard => {
                set_sel!(&c.data_manager, &c.data_device, create_data_source, TEXT.into_iter().chain([SELF_MIME]), c.data_copied)
            }
            SlintClipboard::SelectionClipboard => set_sel!(&c.primary_manager, &c.primary_device, create_source, TEXT, c.primary_copied),
            _ => return None,
        }
        let _ = c.conn.flush();
        Some(())
    });
}

fn read_offer<T: Proxy>(conn: &Connection, slot: &mut OfferSlot<T>, receive: impl FnOnce(&T, String, BorrowedFd<'_>)) -> Option<String> {
    if slot.in_cooldown() {
        return None;
    }
    let mimes = slot.offer.data::<Mimes>()?.0.lock().ok()?.clone();
    let mime = TEXT.into_iter().find(|t| mimes.iter().any(|m| m == t))?;
    let (reader, writer) = std::io::pipe().ok()?;
    receive(&slot.offer, mime.into(), writer.as_fd());
    drop(writer);
    conn.flush().ok()?;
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

pub(super) fn paste(kind: SlintClipboard) -> Option<String> {
    with(|c| match kind {
        SlintClipboard::DefaultClipboard => {
            if let Some((_, text)) = &c.data_copied {
                return Some(text.clone());
            }
            if let Some((_, text)) = &c.control_copied {
                return text.clone();
            }
            read_offer(&c.conn, c.s.data_offer.as_mut()?, |o, m, fd| o.receive(m, fd))
        }
        SlintClipboard::SelectionClipboard => {
            if let Some((_, text)) = &c.primary_copied {
                return Some(text.clone());
            }
            read_offer(&c.conn, c.s.primary_offer.as_mut()?, |o, m, fd| o.receive(m, fd))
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
        let Some(left) = total_deadline.min(idle_deadline).checked_duration_since(Instant::now()) else {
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

async fn read_pipe_async(fd: &Async<OwnedFd>, max_bytes: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    crate::core::within(WATCH_TOTAL_TIMEOUT, async {
        loop {
            let res = crate::core::within(
                WATCH_IDLE_TIMEOUT,
                fd.read_with(|fd| {
                    let rc = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
                    if rc < 0 { Err(std::io::Error::last_os_error()) } else { Ok(rc as usize) }
                }),
            )
            .await?;
            let n = match res {
                Ok(n) => n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return None,
            };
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

/// Sends clipboard bytes to `fd`: async on the loop for pipes/sockets, falling back to a
/// background blocking write for regular files/memfds/char devices where Linux `epoll_ctl`
/// returns `EPERM` (e.g. `wl-paste > out.txt`).
fn send_owned_fd(fd: OwnedFd, data: Arc<[u8]>) {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    let is_non_epoll = unsafe { libc::fstat(fd.as_raw_fd(), &mut st) == 0 } && matches!(st.st_mode & libc::S_IFMT, libc::S_IFREG | libc::S_IFCHR);
    if is_non_epoll {
        std::thread::spawn(move || {
            let mut file = std::fs::File::from(fd);
            let _ = file.write_all(&data);
        });
        return;
    }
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
                    Ok(0) => break,
                    Ok(n) => written += n,
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        })
        .await;
    });
}

// ── Wayland dispatch ──

#[derive(Default)]
struct Mimes(Mutex<Vec<String>>);
struct SourceData(Arc<[u8]>);

macro_rules! impl_offer_mimes {
    ($($offer:ty => $offer_mod:ident),+ $(,)?) => {$(
        impl Dispatch2<$offer, Shell> for Mimes {
            fn event(&self, _: &mut Shell, _: &$offer, event: $offer_mod::Event, _: &Connection, _: &QueueHandle<Shell>) {
                if let $offer_mod::Event::Offer { mime_type } = event && let Ok(mut mimes) = self.0.lock() {
                    mimes.push(mime_type);
                }
            }
        }
    )+};
}

impl_offer_mimes!(
    WlDataOffer => wl_data_offer,
    ZwpPrimarySelectionOfferV1 => zwp_primary_selection_offer_v1,
    ExtDataControlOfferV1 => ext_data_control_offer_v1,
    ZwlrDataControlOfferV1 => zwlr_data_control_offer_v1,
);

struct Selection;
impl Dispatch2<WlDataDevice, Shell> for Selection {
    fn event(&self, _: &mut Shell, _: &WlDataDevice, event: wl_data_device::Event, _: &Connection, _: &QueueHandle<Shell>) {
        match event {
            wl_data_device::Event::Selection { id } => {
                let external = id.as_ref().and_then(|o| o.data::<Mimes>()).and_then(|m| m.0.lock().ok()).is_none_or(|m| !m.iter().any(|t| t == SELF_MIME));
                with(|c| {
                    if external
                        && let Some((old, _)) = c.data_copied.take()
                        && old.is_alive()
                    {
                        old.destroy();
                    }
                    std::mem::replace(&mut c.data_offer, id.map(OfferSlot::new))
                })
                .inspect(|s| s.offer.destroy());
            }
            wl_data_device::Event::Enter { id: Some(offer), .. } => offer.destroy(),
            _ => {}
        }
    }
    fn event_created_child(_: u16, qh: &QueueHandle<Shell>) -> Arc<dyn ObjectData> {
        qh.make_data::<WlDataOffer, _>(Mimes::default())
    }
}

macro_rules! impl_source_dispatch {
    ($($src:ty => ($src_mod:ident, $slot:ident)),+ $(,)?) => {$(
        impl Dispatch2<$src, Shell> for SourceData {
            fn event(&self, _: &mut Shell, source: &$src, event: $src_mod::Event, _: &Connection, _: &QueueHandle<Shell>) {
                match event {
                    $src_mod::Event::Send { fd, .. } => send_owned_fd(fd, self.0.clone()),
                    $src_mod::Event::Cancelled => {
                        if source.is_alive() { source.destroy(); }
                        with(|c| c.$slot.take_if(|(s, _)| s == source));
                    }
                    _ => {}
                }
            }
        }
    )+};
}

impl_source_dispatch!(WlDataSource => (wl_data_source, data_copied), ZwpPrimarySelectionSourceV1 => (zwp_primary_selection_source_v1, primary_copied));

struct PrimarySelection;
impl Dispatch2<ZwpPrimarySelectionDeviceV1, Shell> for PrimarySelection {
    fn event(&self, _: &mut Shell, _: &ZwpPrimarySelectionDeviceV1, event: zwp_primary_selection_device_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if let zwp_primary_selection_device_v1::Event::Selection { id } = event {
            with(|c| std::mem::replace(&mut c.primary_offer, id.map(OfferSlot::new))).inspect(|s| s.offer.destroy());
        }
    }
    fn event_created_child(_: u16, qh: &QueueHandle<Shell>) -> Arc<dyn ObjectData> {
        qh.make_data::<ZwpPrimarySelectionOfferV1, _>(Mimes::default())
    }
}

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
    let Some(offer) = offer else { return };
    if let Some((true, conn, Some(watcher))) = with(|c| Some((c.control_ready, c.conn.clone(), c.control_watcher.clone()))) {
        watcher(Some(SelectionOffer { mimes, offer: Some(offer), conn }));
    } else {
        offer.destroy();
    }
}

fn control_device_finished() {
    let watcher = with(|c| {
        c.control_ready = false;
        if let Some(d) = c.control_device.take() {
            d.destroy();
        }
        c.control_watcher.clone()
    });
    if let Some(watcher) = watcher {
        watcher(None);
    }
}

macro_rules! impl_control_dispatch {
    ($tag:ident, $variant:ident, $dev:ty, $dev_mod:ident, $offer:ty, $src:ty, $src_mod:ident) => {
        struct $tag;
        impl Dispatch2<$dev, Shell> for $tag {
            fn event(&self, _: &mut Shell, _: &$dev, event: $dev_mod::Event, _: &Connection, _: &QueueHandle<Shell>) {
                match event {
                    $dev_mod::Event::Selection { id } => {
                        let mimes = id.as_ref().and_then(|o| o.data::<Mimes>()).and_then(|m| m.0.lock().ok().map(|v| v.clone())).unwrap_or_default();
                        deliver_control_selection(id.map(ControlOffer::$variant), mimes);
                    }
                    $dev_mod::Event::PrimarySelection { id: Some(offer) } => offer.destroy(),
                    $dev_mod::Event::Finished => control_device_finished(),
                    _ => {}
                }
            }
            fn event_created_child(_: u16, qh: &QueueHandle<Shell>) -> Arc<dyn ObjectData> {
                qh.make_data::<$offer, _>(Mimes::default())
            }
        }
        impl Dispatch2<$src, Shell> for SourceData {
            fn event(&self, _: &mut Shell, source: &$src, event: $src_mod::Event, _: &Connection, _: &QueueHandle<Shell>) {
                match event {
                    $src_mod::Event::Send { fd, .. } => send_owned_fd(fd, self.0.clone()),
                    $src_mod::Event::Cancelled => {
                        if source.is_alive() {
                            source.destroy();
                        }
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
    ExtDataControlSourceV1,
    ext_data_control_source_v1
);
impl_control_dispatch!(
    WlrControlDevice,
    Wlr,
    ZwlrDataControlDeviceV1,
    zwlr_data_control_device_v1,
    ZwlrDataControlOfferV1,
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
