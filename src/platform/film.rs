//! Films a screen, for the recorder: a process of its own, which waits here for the compositor. Under Hyprland that is the
//! workspace in front, which it draws again without the surfaces that are not to be shared. Others give the screen itself.

use std::{
    collections::{HashMap, VecDeque},
    error::Error,
    fs::{self, File},
    os::{
        fd::{AsFd, AsRawFd},
        unix::fs::FileExt,
    },
    time::{Duration, Instant},
};

use gbm::{BufferObjectFlags, Modifier};
use gstreamer as gst;
use gstreamer_allocators::{DmaBufAllocator, DmaBufAllocatorExtManual};
use gstreamer_video::{self as gst_video, VideoFormat, VideoFrameFlags, VideoMeta};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child,
    globals::{GlobalList, GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_output::{self, Transform, WlOutput},
        wl_registry::{self, WlRegistry},
        wl_shm::{Format, WlShm},
        wl_shm_pool::WlShmPool,
    },
};
use wayland_protocols::{
    ext::{
        image_capture_source::v1::client::{
            ext_image_capture_source_v1::ExtImageCaptureSourceV1, ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
        },
        image_copy_capture::v1::client::{
            ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
            ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
            ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
        },
        workspace::v1::client::{
            ext_workspace_group_handle_v1::{self, ExtWorkspaceGroupHandleV1},
            ext_workspace_handle_v1::{self, ExtWorkspaceHandleV1, State},
            ext_workspace_manager_v1::{self, ExtWorkspaceManagerV1},
        },
    },
    wp::linux_dmabuf::zv1::client::{
        zwp_linux_buffer_params_v1::{Flags, ZwpLinuxBufferParamsV1},
        zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
    },
};

use self::workspace_source::hyprland_workspace_image_capture_source_manager_v1::{CaptureMode, HyprlandWorkspaceImageCaptureSourceManagerV1};
use super::{
    capture::reader,
    dmabuf::{Memory, Sheet},
    gl, memfd,
};

/// Hyprland's own protocol, which no crate has.
mod workspace_source {
    #[allow(clippy::single_component_path_imports, reason = "the generated code asks for it here")]
    use wayland_client;
    use wayland_protocols::ext::{image_capture_source::v1::client::*, workspace::v1::client::*};
    mod interfaces {
        use wayland_protocols::ext::{image_capture_source::v1::client::__interfaces::*, workspace::v1::client::__interfaces::*};
        wayland_scanner::generate_interfaces!("src/platform/hyprland-workspace-image-capture-source-v1.xml");
    }
    use self::interfaces::*;
    wayland_scanner::generate_client_code!("src/platform/hyprland-workspace-image-capture-source-v1.xml");
}

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

/// Part of a screen, in its pixels: left, top, width and height.
pub type Area = (u32, u32, u32, u32);

/// From one picture to the next.
pub const TICK: Duration = Duration::from_nanos(1_000_000_000 / 60);

/// Pictures on their way at a time. A busy graphics card takes longer than a tick for one, and gives them in time still.
const AHEAD: usize = 3;
/// Pictures the encoder may have at a time.
const LENT: usize = 4;
/// Blue first, as the compositors draw.
const FORMAT: u32 = u32::from_le_bytes(*b"AR24");

/// Whether the compositor lets a screen be filmed, and whether without the shell.
pub(super) fn supported(globals: &GlobalList) -> (bool, bool) {
    let has = |interface: &str| globals.contents().with_list(|all| all.iter().any(|g| g.interface == interface));
    let films = has(ExtImageCopyCaptureManagerV1::interface().name);
    let apart = films && has(HyprlandWorkspaceImageCaptureSourceManagerV1::interface().name);
    (apart || films && has(ExtOutputImageCaptureSourceManagerV1::interface().name), apart)
}

/// Where the pictures come from.
enum Sources {
    Workspaces(HyprlandWorkspaceImageCaptureSourceManagerV1),
    Screens(ExtOutputImageCaptureSourceManagerV1),
}

#[derive(Clone, PartialEq)]
enum Subject {
    Workspace(ExtWorkspaceHandleV1),
    Screen(WlOutput),
}

struct Session {
    of: Subject,
    source: ExtImageCaptureSourceV1,
    /// Each has one picture on its way at most.
    takes: Vec<Take>,
    /// Those nothing is drawn on. The encoder may have them yet.
    canvases: Vec<Canvas>,
}

struct Take {
    session: ExtImageCopyCaptureSessionV1,
    shot: Option<Shot>,
}

/// A picture on its way.
struct Shot {
    frame: ExtImageCopyCaptureFrameV1,
    canvas: Canvas,
    asked: Instant,
}

impl Session {
    fn is_free(&self) -> bool {
        self.takes.iter().any(|take| take.shot.is_none())
    }

    fn is_idle(&self) -> bool {
        self.takes.iter().all(|take| take.shot.is_none())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        for take in &self.takes {
            take.shot.iter().for_each(|shot| shot.frame.destroy());
            take.session.destroy();
        }
        self.source.destroy();
    }
}

/// What the compositor draws on: the graphics card's memory where the driver lets it, plain memory else.
struct Canvas {
    size: (u32, u32),
    buffer: WlBuffer,
    paper: Paper,
}

enum Paper {
    Card(Print),
    Memory(File, Format),
}

impl Canvas {
    fn is_back(&self) -> bool {
        match &self.paper {
            Paper::Card(print) => print.is_back(),
            Paper::Memory(..) => true,
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

/// A picture on the graphics card, and the buffer that lends it to the encoder.
struct Print {
    sheet: Sheet,
    loan: gst::Buffer,
}

impl Print {
    fn is_back(&self) -> bool {
        self.loan.is_all_memory_writable()
    }

    /// The memory stays the same, and is back once the encoder has no such buffer any more.
    fn lend(&self) -> gst::Buffer {
        self.loan.copy()
    }
}

/// The pictures as the encoder gets them, of one size whatever becomes of the screen.
struct Film {
    size: (u32, u32),
    caps: gst::Caps,
    /// Whether they are on the graphics card, and laid out how.
    modifier: Option<u64>,
    /// For those that aren't a whole canvas.
    prints: Vec<Print>,
}

/// The graphics card the compositor draws with.
pub struct Card {
    /// Its render node in `/dev/dri`.
    pub node: String,
    pub nvidia: bool,
    memory: gbm::Device<File>,
}

impl Card {
    fn open(device: u64) -> Result<Self> {
        let mut nodes = fs::read_dir(gl::device_dir(device).join("drm"))?.flatten().map(|node| node.file_name().to_string_lossy().into_owned());
        let node = nodes.find(|name| name.starts_with("renderD")).ok_or("the graphics card has no render node")?;
        let memory = gbm::Device::new(File::options().read(true).write(true).open(format!("/dev/dri/{node}"))?)?;
        Ok(Self { node, nvidia: gl::is_nvidia(device), memory })
    }

    fn print(&self, size: (u32, u32), modifiers: &[u64]) -> Result<Print> {
        // Those that need no other memory beside, which not every encoder reads.
        let plain = |m: &Modifier| self.memory.format_modifier_plane_count(gbm::Format::Argb8888, *m).is_none_or(|planes| planes == 1);
        let modifiers = modifiers.iter().copied().map(Modifier::from).filter(plain);
        let made = self.memory.create_buffer_object_with_modifiers2::<()>(size.0, size.1, gbm::Format::Argb8888, modifiers, BufferObjectFlags::RENDERING)?;
        let (fd, modifier, stride, offset) = (made.fd()?, made.modifier().into(), made.stride(), made.offset(0));
        // SAFETY: the descriptor is a dmabuf of this size, which the buffer's memory owns from here.
        let memory = unsafe { DmaBufAllocator::new().alloc_dmabuf(fd.try_clone()?, (offset + stride * size.1) as usize) }?;
        let mut loan = gst::Buffer::new();
        let new = loan.make_mut();
        new.append_memory(memory);
        VideoMeta::add_full(new, VideoFrameFlags::empty(), VideoFormat::DmaDrm, size.0, size.1, &[offset as usize], &[stride as i32])?;
        let sheet = Sheet::new(Memory { fd, modifier, stride, offset }, FORMAT, size).ok_or("the graphics driver takes no pictures of others")?;
        Ok(Print { sheet, loan })
    }
}

pub struct Camera {
    queue: EventQueue<Seen>,
    seen: Seen,
    copies: ExtImageCopyCaptureManagerV1,
    sources: Sources,
    dmabuf: Option<ZwpLinuxDmabufV1>,
    shm: WlShm,
    card: Option<Card>,
    screen: String,
    area: Option<Area>,
    session: Option<Session>,
    film: Option<Film>,
    /// When to ask for the next picture.
    next: Instant,
}

impl Camera {
    /// For a screen by name, or an area of it.
    pub fn new(screen: String, area: Option<Area>) -> Result<Self> {
        let conn = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<Seen>(&conn)?;
        if let Err(e) = gl::start(&conn, &globals) {
            eprintln!("speshell: EGL: {e}; filming through memory");
        }
        let qh = queue.handle();
        let sources = match globals.bind(&qh, 1..=1, ()) {
            Ok(workspaces) => Sources::Workspaces(workspaces),
            Err(_) => Sources::Screens(globals.bind(&qh, 1..=1, ())?),
        };
        let copies = globals.bind(&qh, 1..=1, ())?;
        // Later versions tell the formats in another way.
        let dmabuf = gl::enabled().then(|| globals.bind(&qh, 3..=3, ()).ok()).flatten();
        let shm = globals.bind(&qh, 1..=1, ())?;
        globals.contents().with_list(|all| {
            for output in all.iter().filter(|g| g.interface == WlOutput::interface().name) {
                globals.registry().bind::<WlOutput, _, _>(output.name, 4, &qh, ());
            }
        });
        if matches!(sources, Sources::Workspaces(_)) {
            globals.bind::<ExtWorkspaceManagerV1, _, _>(&qh, 1..=1, ())?;
        }
        let mut seen = Seen::default();
        // The screens and the workspaces, then the state of each.
        queue.roundtrip(&mut seen)?;
        queue.roundtrip(&mut seen)?;
        Ok(Self { queue, seen, copies, sources, dmabuf, shm, card: None, screen, area, session: None, film: None, next: Instant::now() })
    }

    /// What its pictures are like, once there is one.
    pub fn caps(&self) -> Option<&gst::Caps> {
        self.film.as_ref().map(|film| &film.caps)
    }

    /// None where the pictures come through memory.
    pub fn card(&self) -> Option<&Card> {
        self.card.as_ref().filter(|_| self.film.as_ref().is_some_and(|film| film.modifier.is_some()))
    }

    /// The next picture and the moment it is of, if there is one until then. It asks for one at each tick.
    pub fn shoot(&mut self, until: Instant) -> Result<Option<(gst::Buffer, Instant)>> {
        self.listen(Instant::now())?;
        loop {
            while let Some((frame, good)) = self.seen.outcomes.pop_front() {
                // The screen may have another size now, or the workspace be gone.
                self.seen.stopped |= !good;
                if good && let Some(print) = self.develop(&frame)? {
                    return Ok(Some(print));
                }
            }
            if self.seen.stopped {
                self.leave();
                self.next = Instant::now() + TICK;
            }
            self.follow();
            let now = Instant::now();
            if now >= self.next && self.expose()? {
                // After a delay it goes on from there, not faster.
                self.next = (self.next + TICK).max(now);
            }
            if now >= until {
                return Ok(None);
            }
            let asks = self.next > now && self.session.as_ref().is_some_and(Session::is_free);
            self.listen(if asks { until.min(self.next) } else { until })?;
        }
    }

    /// Waits for the pictures that are on their way, which are of no use any more.
    pub fn rest(&mut self) -> Result<()> {
        let late = Instant::now() + Duration::from_millis(100);
        while let Some(session) = &mut self.session
            && !session.is_idle()
            && Instant::now() < late
        {
            while let Some((frame, _)) = self.seen.outcomes.pop_front() {
                session.takes.iter_mut().for_each(|take| _ = take.shot.take_if(|shot| shot.frame == frame));
                frame.destroy();
            }
            self.listen(late)?;
        }
        self.leave();
        Ok(())
    }

    /// Turns away from what it films.
    fn leave(&mut self) {
        (self.session, self.seen.offer, self.seen.stopped) = (None, None, false);
        self.seen.outcomes.clear();
    }

    /// Takes in what the compositor says, which it has until then to begin with.
    fn listen(&mut self, until: Instant) -> Result<()> {
        if self.queue.dispatch_pending(&mut self.seen)? > 0 {
            return Ok(());
        }
        self.queue.flush()?;
        let Some(reading) = self.queue.prepare_read() else { return Ok(()) };
        let wait = until.saturating_duration_since(Instant::now());
        let mut socket = libc::pollfd { fd: reading.connection_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one descriptor, open as long as the connection is.
        if unsafe { libc::poll(&mut socket, 1, wait.as_micros().div_ceil(1000) as i32) } > 0 {
            reading.read()?;
        }
        self.queue.dispatch_pending(&mut self.seen)?;
        Ok(())
    }

    /// Turns to what is in front on the screen.
    fn follow(&mut self) {
        let front = match self.sources {
            Sources::Workspaces(_) => self.seen.front(&self.screen).map(Subject::Workspace),
            Sources::Screens(_) => self.seen.screen(&self.screen).map(Subject::Screen),
        };
        if self.session.as_ref().map(|s| &s.of) == front.as_ref() {
            return;
        }
        self.leave();
        let qh = self.queue.handle();
        self.session = front.map(|of| {
            let source = match (&self.sources, &of) {
                (Sources::Workspaces(from), Subject::Workspace(workspace)) => from.create_source(workspace, CaptureMode::Everything, &qh, ()),
                (Sources::Screens(from), Subject::Screen(output)) => from.create_source(output, &qh, ()),
                _ => unreachable!("a subject is of its source"),
            };
            let take = |_| Take { session: self.copies.create_session(&source, Options::PaintCursors, &qh, ()), shot: None };
            let takes = (0..AHEAD).map(take).collect();
            Session { of, source, takes, canvases: Vec::new() }
        });
    }

    /// Asks for a picture. False when it can't yet: it isn't known what it is to be like, or all there can be are on
    /// their way or with the encoder.
    fn expose(&mut self) -> Result<bool> {
        let (Some(session), Some(offer)) = (&mut self.session, &self.seen.offer) else { return Ok(false) };
        let Some(take) = session.takes.iter_mut().find(|take| take.shot.is_none()) else { return Ok(false) };
        let qh = self.queue.handle();
        if self.card.is_none() && self.dmabuf.is_some() {
            self.card = Card::open(offer.card).inspect_err(|e| eprintln!("speshell: {e}; filming through memory")).ok();
        }
        session.canvases.retain(|canvas| canvas.size == offer.size);
        let canvas = match session.canvases.iter().position(Canvas::is_back) {
            Some(i) => session.canvases.remove(i),
            None if session.canvases.len() >= LENT => return Ok(false),
            None => {
                let on_card = self.card.as_ref().and_then(|card| offer.on_card(card, self.dmabuf.as_ref()?, &qh));
                on_card.map_or_else(|| offer.in_memory(&self.shm, &qh), Ok)?
            }
        };
        let frame = take.session.create_frame(&qh, ());
        frame.attach_buffer(&canvas.buffer);
        frame.damage_buffer(0, 0, canvas.size.0 as i32, canvas.size.1 as i32);
        frame.capture();
        take.shot = Some(Shot { frame, canvas, asked: self.next });
        Ok(true)
    }

    /// What was drawn as the encoder gets it, None while that has all there can be.
    fn develop(&mut self, frame: &ExtImageCopyCaptureFrameV1) -> Result<Option<(gst::Buffer, Instant)>> {
        frame.destroy();
        let Some(session) = &mut self.session else { return Ok(None) };
        let Some(Shot { canvas, asked, .. }) = session.takes.iter_mut().find_map(|take| take.shot.take_if(|shot| shot.frame == *frame)) else {
            return Ok(None);
        };
        if self.seen.turned {
            return Err("This compositor doesn't let a turned screen be recorded.".into());
        }
        // Encoders halve the colors.
        let whole = |(width, height): (u32, u32)| (width.max(2) & !1, height.max(2) & !1);
        let film = self.film.get_or_insert_with(|| Film::new(whole(self.area.map_or(canvas.size, |(.., width, height)| (width, height))), &canvas.paper));
        let print = match &canvas.paper {
            Paper::Card(print) => {
                let modifiers = self.seen.offer.as_ref().map_or(&[][..], |offer| &offer.modifiers);
                film.print(print, self.area, self.card.as_ref().ok_or("no graphics card")?, modifiers)?
            }
            Paper::Memory(file, format) => Some(film.read(file, *format, canvas.size, self.area.unwrap_or((0, 0, canvas.size.0, canvas.size.1)))?),
        };
        session.canvases.push(canvas);
        // Some compositors wait for something to change.
        let of = if asked.elapsed() > TICK * AHEAD as u32 { Instant::now() } else { asked };
        Ok(print.map(|print| (print, of)))
    }
}

impl Film {
    fn new(size: (u32, u32), paper: &Paper) -> Self {
        let modifier = if let Paper::Card(print) = paper { Some(print.sheet.memory.modifier) } else { None };
        let caps = gst::Caps::builder("video/x-raw").field("width", size.0 as i32).field("height", size.1 as i32);
        // The colors of a video with a full range, for nothing to be changed but that.
        let caps = caps.field("framerate", gst::Fraction::new(60, 1)).field("colorimetry", "1:1:5:1");
        let caps = match modifier {
            Some(modifier) => {
                let layout = gst_video::dma_drm_fourcc_to_string(FORMAT, modifier);
                caps.features(["memory:DMABuf"]).field("format", VideoFormat::DmaDrm.to_str()).field("drm-format", layout).build()
            }
            None => caps.field("format", VideoFormat::Rgbx.to_str()).build(),
        };
        Self { size, caps, modifier, prints: Vec::new() }
    }

    fn print(&mut self, canvas: &Print, area: Option<Area>, card: &Card, modifiers: &[u64]) -> Result<Option<gst::Buffer>> {
        let from = &canvas.sheet;
        if area.is_none() && from.size == self.size && Some(from.memory.modifier) == self.modifier {
            return Ok(Some(canvas.lend()));
        }
        let print = match self.prints.iter().position(Print::is_back) {
            Some(i) => &self.prints[i],
            None if self.prints.len() >= LENT => return Ok(None),
            None => {
                self.prints.push(card.print(self.size, modifiers)?);
                &self.prints[self.prints.len() - 1]
            }
        };
        // An area keeps its size, all of a screen fills the film.
        let area = area.map_or((0, 0, from.size.0, from.size.1), |(x, y, ..)| (x, y, self.size.0, self.size.1));
        from.copy(area, &print.sheet);
        Ok(Some(print.lend()))
    }

    /// Copies out what of the area is on the canvas.
    fn read(&self, file: &File, format: Format, (across, down): (u32, u32), (left, top, ..): Area) -> Result<gst::Buffer> {
        let read = reader(format).ok_or("a format that isn't known")?;
        let mut pixels = vec![0; self.size.0 as usize * self.size.1 as usize * 4];
        let mut from = vec![0; self.size.0.min(across.saturating_sub(left)) as usize * 4];
        let rows = pixels.chunks_exact_mut(self.size.0 as usize * 4).take(down.saturating_sub(top) as usize);
        for (y, row) in rows.enumerate() {
            file.read_exact_at(&mut from, ((u64::from(top) + y as u64) * u64::from(across) + u64::from(left)) * 4)?;
            for (to, from) in row.as_chunks_mut::<4>().0.iter_mut().zip(from.as_chunks::<4>().0) {
                *to = read(u32::from_le_bytes(*from)).into();
            }
        }
        Ok(gst::Buffer::from_mut_slice(pixels))
    }
}

/// What the compositor can draw on.
#[derive(Default)]
struct Offer {
    size: (u32, u32),
    /// The device it draws with.
    card: u64,
    /// Of [`FORMAT`].
    modifiers: Vec<u64>,
    formats: Vec<Format>,
}

impl Offer {
    fn on_card(&self, card: &Card, dmabuf: &ZwpLinuxDmabufV1, qh: &QueueHandle<Seen>) -> Option<Canvas> {
        let print = card.print(self.size, &self.modifiers).inspect_err(|e| eprintln!("speshell: {e}; filming through memory")).ok()?;
        let params = dmabuf.create_params(qh, ());
        print.sheet.memory.describe(&params);
        let buffer = params.create_immed(self.size.0 as i32, self.size.1 as i32, FORMAT, Flags::empty(), qh, ());
        params.destroy();
        Some(Canvas { size: self.size, buffer, paper: Paper::Card(print) })
    }

    fn in_memory(&self, shm: &WlShm, qh: &QueueHandle<Seen>) -> Result<Canvas> {
        let (width, height) = (self.size.0 as i32, self.size.1 as i32);
        let format = self.formats.iter().copied().find(|f| reader(*f).is_some()).ok_or("The screen's pictures are of a kind that isn't known.")?;
        let file = memfd(c"speshell-film", width as u64 * height as u64 * 4)?;
        let pool = shm.create_pool(file.as_fd(), width * height * 4, qh, ());
        let buffer = pool.create_buffer(0, width, height, width * 4, format, qh, ());
        pool.destroy();
        Ok(Canvas { size: self.size, buffer, paper: Paper::Memory(file, format) })
    }
}

/// What the compositor told.
#[derive(Default)]
struct Seen {
    /// The screens' names.
    screens: HashMap<WlOutput, String>,
    groups: Vec<Group>,
    /// The workspaces that show, and whether each is one that comes over the others.
    active: Vec<(ExtWorkspaceHandleV1, bool)>,
    /// For this session, once all of it is told.
    offer: Option<Offer>,
    coming: Offer,
    /// The pictures there are news of, and whether they turned out.
    outcomes: VecDeque<(ExtImageCopyCaptureFrameV1, bool)>,
    /// Whether there are no more pictures of what it films.
    stopped: bool,
    turned: bool,
}

struct Group {
    handle: ExtWorkspaceGroupHandleV1,
    screens: Vec<WlOutput>,
    workspaces: Vec<ExtWorkspaceHandleV1>,
}

impl Seen {
    fn screen(&self, name: &str) -> Option<WlOutput> {
        self.screens.iter().find(|(_, of)| *of == name).map(|(screen, _)| screen.clone())
    }

    /// The workspace in front on a screen.
    fn front(&self, screen: &str) -> Option<ExtWorkspaceHandleV1> {
        let screen = self.screen(screen)?;
        let group = self.groups.iter().find(|g| g.screens.contains(&screen))?;
        let active = self.active.iter().filter(|(w, _)| group.workspaces.contains(w));
        active.max_by_key(|(_, over)| *over).map(|(workspace, _)| workspace.clone())
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Seen {
    fn event(_: &mut Self, registry: &WlRegistry, event: wl_registry::Event, _: &GlobalListContents, _: &Connection, qh: &QueueHandle<Self>) {
        // A screen that is plugged in, or back.
        if let wl_registry::Event::Global { name, interface, .. } = event
            && interface == WlOutput::interface().name
        {
            registry.bind::<WlOutput, _, _>(name, 4, qh, ());
        }
    }
}

impl Dispatch<WlOutput, ()> for Seen {
    fn event(seen: &mut Self, output: &WlOutput, event: wl_output::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_output::Event::Name { name } = event {
            // One that is back is another than the one that went.
            seen.screens.retain(|_, of| *of != name);
            seen.screens.insert(output.clone(), name);
        }
    }
}

impl Dispatch<ExtWorkspaceManagerV1, ()> for Seen {
    fn event(seen: &mut Self, _: &ExtWorkspaceManagerV1, event: ext_workspace_manager_v1::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        if let ext_workspace_manager_v1::Event::WorkspaceGroup { workspace_group } = event {
            seen.groups.push(Group { handle: workspace_group, screens: Vec::new(), workspaces: Vec::new() });
        }
    }

    event_created_child!(Seen, ExtWorkspaceManagerV1, [
        ext_workspace_manager_v1::EVT_WORKSPACE_GROUP_OPCODE => (ExtWorkspaceGroupHandleV1, ()),
        ext_workspace_manager_v1::EVT_WORKSPACE_OPCODE => (ExtWorkspaceHandleV1, ()),
    ]);
}

impl Dispatch<ExtWorkspaceGroupHandleV1, ()> for Seen {
    fn event(seen: &mut Self, handle: &ExtWorkspaceGroupHandleV1, event: ext_workspace_group_handle_v1::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        use ext_workspace_group_handle_v1::Event;
        if let Event::Removed = event {
            seen.groups.retain(|g| g.handle != *handle);
            return handle.destroy();
        }
        let Some(group) = seen.groups.iter_mut().find(|g| g.handle == *handle) else { return };
        match event {
            Event::OutputEnter { output } => group.screens.push(output),
            Event::OutputLeave { output } => group.screens.retain(|s| *s != output),
            Event::WorkspaceEnter { workspace } => group.workspaces.push(workspace),
            Event::WorkspaceLeave { workspace } => group.workspaces.retain(|w| *w != workspace),
            _ => {}
        }
    }
}

impl Dispatch<ExtWorkspaceHandleV1, ()> for Seen {
    fn event(seen: &mut Self, workspace: &ExtWorkspaceHandleV1, event: ext_workspace_handle_v1::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            ext_workspace_handle_v1::Event::State { state: WEnum::Value(state) } => {
                seen.active.retain(|(w, _)| w != workspace);
                if state.contains(State::Active) {
                    // Hyprland hides a scratchpad from lists of workspaces.
                    seen.active.push((workspace.clone(), state.contains(State::Hidden)));
                }
            }
            ext_workspace_handle_v1::Event::Removed => {
                seen.active.retain(|(w, _)| w != workspace);
                seen.groups.iter_mut().for_each(|group| group.workspaces.retain(|w| w != workspace));
                workspace.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for Seen {
    fn event(
        seen: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event;
        match event {
            Event::BufferSize { width, height } => seen.coming.size = (width, height),
            Event::ShmFormat { format: WEnum::Value(format) } => seen.coming.formats.push(format),
            Event::DmabufFormat { format: FORMAT, modifiers } => {
                seen.coming.modifiers = modifiers.as_chunks().0.iter().map(|m| u64::from_ne_bytes(*m)).collect();
            }
            Event::DmabufDevice { device } => seen.coming.card = device.first_chunk().map(|id| u64::from_ne_bytes(*id)).unwrap_or_default(),
            Event::Done => seen.offer = Some(std::mem::take(&mut seen.coming)),
            Event::Stopped => seen.stopped = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for Seen {
    fn event(
        seen: &mut Self,
        frame: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Event;
        match event {
            Event::Transform { transform } => seen.turned = transform != WEnum::Value(Transform::Normal),
            Event::Ready => seen.outcomes.push_back((frame.clone(), true)),
            Event::Failed { .. } => seen.outcomes.push_back((frame.clone(), false)),
            _ => {}
        }
    }
}

delegate_noop!(Seen: ignore ZwpLinuxDmabufV1);
delegate_noop!(Seen: ignore ZwpLinuxBufferParamsV1);
delegate_noop!(Seen: ignore WlBuffer);
delegate_noop!(Seen: ignore WlShm);
delegate_noop!(Seen: WlShmPool);
delegate_noop!(Seen: ExtImageCopyCaptureManagerV1);
delegate_noop!(Seen: ExtImageCaptureSourceV1);
delegate_noop!(Seen: ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(Seen: HyprlandWorkspaceImageCaptureSourceManagerV1);
