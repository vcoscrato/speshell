//! What is behind the shell: the workspace in front on the screen, as the compositor draws it without the surfaces that
//! are not to be shared. That takes it a second drawing, so it is only asked for while there is something to hide.
use std::{
    collections::HashMap,
    error::Error,
    fs,
    os::{
        fd::{AsFd, OwnedFd},
        unix::fs::MetadataExt,
    },
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::Duration,
};

use gbm::{BufferObjectFlags, Format, Modifier};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_output::{self, WlOutput},
        wl_registry::{self, WlRegistry},
    },
};
use wayland_protocols::{
    ext::{
        image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1,
        image_copy_capture::v1::client::{
            ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
            ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
            ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
        },
        workspace::v1::client::{
            ext_workspace_group_handle_v1::{self, ExtWorkspaceGroupHandleV1},
            ext_workspace_handle_v1::{self, ExtWorkspaceHandleV1},
            ext_workspace_manager_v1::{self, ExtWorkspaceManagerV1},
        },
    },
    wp::linux_dmabuf::zv1::client::{
        zwp_linux_buffer_params_v1::{Flags, ZwpLinuxBufferParamsV1},
        zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
    },
};

use crate::scene::Scene;
use workspace_source::hyprland_workspace_image_capture_source_manager_v1::{CaptureMode, HyprlandWorkspaceImageCaptureSourceManagerV1};

mod workspace_source {
    #[allow(clippy::single_component_path_imports, reason = "the generated code asks for it here")]
    use wayland_client;
    use wayland_protocols::ext::{image_capture_source::v1::client::*, workspace::v1::client::*};
    pub mod __interfaces {
        use wayland_protocols::ext::{image_capture_source::v1::client::__interfaces::*, workspace::v1::client::__interfaces::*};
        wayland_scanner::generate_interfaces!("hyprland-workspace-image-capture-source-v1.xml");
    }
    use self::__interfaces::*;
    wayland_scanner::generate_client_code!("hyprland-workspace-image-capture-source-v1.xml");
}

/// One is drawn on while another is read, and the last stays for a frame that comes early.
const PICTURES: usize = 4;

/// A picture of the whole screen, on the graphics card.
pub struct Picture {
    pub fd: OwnedFd,
    pub size: (u32, u32),
    pub stride: u32,
    pub offset: u32,
    pub modifier: u64,
}

#[derive(Default)]
struct Desk {
    scene: Scene,
    /// A picture is wanted.
    asked: bool,
    latest: Option<Arc<Picture>>,
    /// The one the video's last frame reads.
    in_use: Option<Arc<Picture>>,
    /// How many were drawn.
    drawn: u64,
    /// No more come.
    over: bool,
}

#[derive(Default)]
pub struct Behind {
    desk: Mutex<Desk>,
    turned: Condvar,
}

impl Behind {
    fn desk(&self) -> MutexGuard<'_, Desk> {
        self.desk.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Asks for a picture and waits for it, for a while.
    fn next<'a>(&'a self, mut desk: MutexGuard<'a, Desk>, wait: Duration) -> MutexGuard<'a, Desk> {
        desk.asked = true;
        self.turned.notify_all();
        let drawn = desk.drawn;
        let waited = self.turned.wait_timeout_while(desk, wait, |desk| desk.drawn == drawn && !desk.over);
        waited.unwrap_or_else(std::sync::PoisonError::into_inner).0
    }

    /// Goes by another scene from now on, once there is a picture for it.
    pub fn change(&self, scene: Scene, wait: Duration) {
        let mut desk = self.desk();
        // Kept up to date only while there is something to hide.
        let stale = desk.scene.places.is_empty() || desk.scene.screen != scene.screen;
        let needed = stale && !scene.places.is_empty();
        if needed {
            desk.latest = None;
        }
        desk.scene = scene;
        if needed {
            drop(self.next(desk, wait));
        }
    }

    /// What a frame of the video is to have drawn over it, and where.
    pub fn picture(&self, wait: Duration) -> Option<(Scene, Arc<Picture>)> {
        let mut desk = self.desk();
        if desk.scene.places.is_empty() {
            return None;
        }
        if !desk.scene.hold {
            desk = self.next(desk, wait);
        }
        desk.in_use = desk.latest.clone();
        Some((desk.scene.clone(), desk.latest.clone()?))
    }

    pub fn give_up(&self) {
        self.desk().over = true;
        self.turned.notify_all();
    }

    /// Draws each picture that is asked for, on the thread that calls it.
    pub fn keep_drawing(&self) -> Result<(), Box<dyn Error>> {
        let mut artist = Artist::new()?;
        loop {
            let desk = self.turned.wait_while(self.desk(), |desk| !desk.asked);
            let mut desk = desk.unwrap_or_else(std::sync::PoisonError::into_inner);
            desk.asked = false;
            let screen = desk.scene.screen.clone();
            let taken = [desk.latest.clone(), desk.in_use.clone()];
            drop(desk);
            if let Some(picture) = artist.draw(&screen, &taken)? {
                let mut desk = self.desk();
                desk.latest = Some(picture);
                desk.drawn += 1;
                self.turned.notify_all();
            }
        }
    }
}

#[derive(Default)]
struct Seen {
    /// The screens' names, by their object.
    screens: HashMap<WlOutput, String>,
    groups: Vec<Group>,
    active: Vec<ExtWorkspaceHandleV1>,
    size: (u32, u32),
    device: u64,
    modifiers: Vec<u64>,
    /// The compositor said what its pictures are to be like, anew.
    told: bool,
    /// How the picture that is being drawn turned out.
    done: Option<bool>,
}

struct Group {
    handle: ExtWorkspaceGroupHandleV1,
    screens: Vec<WlOutput>,
    workspaces: Vec<ExtWorkspaceHandleV1>,
}

impl Seen {
    /// The workspace in front on a screen.
    fn front(&self, screen: &str) -> Option<ExtWorkspaceHandleV1> {
        let group = self.groups.iter().find(|g| g.screens.iter().any(|s| self.screens.get(s).is_some_and(|name| name == screen)))?;
        group.workspaces.iter().find(|w| self.active.contains(w)).cloned()
    }
}

struct Session {
    of: ExtWorkspaceHandleV1,
    source: ExtImageCaptureSourceV1,
    session: ExtImageCopyCaptureSessionV1,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.session.destroy();
        self.source.destroy();
    }
}

struct Artist {
    queue: EventQueue<Seen>,
    seen: Seen,
    copies: ExtImageCopyCaptureManagerV1,
    sources: HyprlandWorkspaceImageCaptureSourceManagerV1,
    dmabuf: ZwpLinuxDmabufV1,
    session: Option<Session>,
    pictures: Vec<(Arc<Picture>, WlBuffer)>,
}

impl Artist {
    fn new() -> Result<Self, Box<dyn Error>> {
        let (globals, mut queue) = registry_queue_init::<Seen>(&Connection::connect_to_env()?)?;
        let qh = queue.handle();
        let sources = globals.bind(&qh, 1..=1, ())?;
        let copies = globals.bind(&qh, 1..=1, ())?;
        let dmabuf = globals.bind(&qh, 3..=3, ())?;
        globals.contents().with_list(|all| {
            for output in all.iter().filter(|g| g.interface == WlOutput::interface().name) {
                globals.registry().bind::<WlOutput, _, _>(output.name, 4, &qh, ());
            }
        });
        globals.bind::<ExtWorkspaceManagerV1, _, _>(&qh, 1..=1, ())?;
        let mut seen = Seen::default();
        // The workspaces, then the state of each.
        queue.roundtrip(&mut seen)?;
        queue.roundtrip(&mut seen)?;
        Ok(Self { queue, seen, copies, sources, dmabuf, session: None, pictures: Vec::new() })
    }

    /// None where the compositor couldn't this time.
    fn draw(&mut self, screen: &str, taken: &[Option<Arc<Picture>>]) -> Result<Option<Arc<Picture>>, Box<dyn Error>> {
        let qh = self.queue.handle();
        self.queue.roundtrip(&mut self.seen)?;
        let Some(front) = self.seen.front(screen) else { return Ok(None) };
        if self.session.as_ref().is_none_or(|s| s.of != front) {
            self.session = None;
            let source = self.sources.create_source(&front, CaptureMode::Everything, &qh, ());
            let session = self.copies.create_session(&source, Options::PaintCursors, &qh, ());
            self.session = Some(Session { of: front, source, session });
            (self.seen.told, self.seen.done) = (false, None);
            while !self.seen.told && self.seen.done.is_none() {
                self.queue.blocking_dispatch(&mut self.seen)?;
            }
        }
        if self.pictures.first().is_none_or(|(p, _)| p.size != self.seen.size) {
            self.make_pictures()?;
        }
        let Some(session) = &self.session else { return Ok(None) };
        let free = |p: &Arc<Picture>| !taken.iter().flatten().any(|t| Arc::ptr_eq(t, p));
        let Some((picture, buffer)) = self.pictures.iter().find(|(p, _)| free(p)) else { return Ok(None) };
        let frame = session.session.create_frame(&qh, ());
        frame.attach_buffer(buffer);
        frame.damage_buffer(0, 0, picture.size.0 as i32, picture.size.1 as i32);
        frame.capture();
        self.seen.done = None;
        while self.seen.done.is_none() {
            self.queue.blocking_dispatch(&mut self.seen)?;
        }
        frame.destroy();
        if self.seen.done == Some(true) {
            return Ok(Some(picture.clone()));
        }
        // The screen may have another size now, or the workspace be on another.
        self.session = None;
        Ok(None)
    }

    fn make_pictures(&mut self) -> Result<(), Box<dyn Error>> {
        for (_, buffer) in self.pictures.drain(..) {
            buffer.destroy();
        }
        let qh = self.queue.handle();
        let node = render_node(self.seen.device).ok_or("the compositor's graphics card wasn't found")?;
        let card = gbm::Device::new(fs::OpenOptions::new().read(true).write(true).open(node)?)?;
        let size @ (width, height) = self.seen.size;
        for _ in 0..PICTURES {
            let modifiers = self.seen.modifiers.iter().copied().map(Modifier::from);
            let made = card.create_buffer_object_with_modifiers2::<()>(width, height, Format::Argb8888, modifiers, BufferObjectFlags::RENDERING)?;
            let picture = Picture { fd: made.fd()?, size, stride: made.stride(), offset: made.offset(0), modifier: made.modifier().into() };
            let params = self.dmabuf.create_params(&qh, ());
            params.add(picture.fd.as_fd(), 0, picture.offset, picture.stride, (picture.modifier >> 32) as u32, picture.modifier as u32);
            let buffer = params.create_immed(width as i32, height as i32, Format::Argb8888 as u32, Flags::empty(), &qh, ());
            params.destroy();
            self.pictures.push((Arc::new(picture), buffer));
        }
        Ok(())
    }
}

/// The node to draw with of a card, which the compositor may name by another of its nodes.
fn render_node(device: u64) -> Option<PathBuf> {
    let card = |device: u64| fs::canonicalize(format!("/sys/dev/char/{}:{}/device", libc::major(device), libc::minor(device))).ok();
    let wanted = card(device)?;
    fs::read_dir("/dev/dri").ok()?.flatten().map(|node| node.path()).find(|node| {
        let renders = node.file_name().is_some_and(|name| name.to_string_lossy().starts_with("renderD"));
        renders && fs::metadata(node).ok().and_then(|m| card(m.rdev())).is_some_and(|c| c == wanted)
    })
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
    fn event(seen: &mut Self, output: &WlOutput, event: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_output::Event::Name { name } = event {
            seen.screens.insert(output.clone(), name);
        }
    }
}

impl Dispatch<ExtWorkspaceManagerV1, ()> for Seen {
    fn event(seen: &mut Self, _: &ExtWorkspaceManagerV1, event: ext_workspace_manager_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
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
    fn event(seen: &mut Self, handle: &ExtWorkspaceGroupHandleV1, event: ext_workspace_group_handle_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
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
    fn event(seen: &mut Self, workspace: &ExtWorkspaceHandleV1, event: ext_workspace_handle_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            ext_workspace_handle_v1::Event::State { state } => {
                seen.active.retain(|w| w != workspace);
                if matches!(state, WEnum::Value(state) if state.contains(ext_workspace_handle_v1::State::Active)) {
                    seen.active.push(workspace.clone());
                }
            }
            ext_workspace_handle_v1::Event::Removed => {
                seen.active.retain(|w| w != workspace);
                for group in &mut seen.groups {
                    group.workspaces.retain(|w| w != workspace);
                }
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
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event;
        let numbers = |bytes: &[u8]| bytes.as_chunks().0.iter().map(|n| u64::from_ne_bytes(*n)).collect::<Vec<_>>();
        match event {
            Event::BufferSize { width, height } => seen.size = (width, height),
            Event::DmabufDevice { device } => seen.device = numbers(&device).first().copied().unwrap_or_default(),
            Event::DmabufFormat { modifiers, .. } => seen.modifiers = numbers(&modifiers),
            Event::Done => seen.told = true,
            Event::Stopped => seen.done = Some(false),
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for Seen {
    fn event(seen: &mut Self, _: &ExtImageCopyCaptureFrameV1, event: ext_image_copy_capture_frame_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            ext_image_copy_capture_frame_v1::Event::Ready => seen.done = Some(true),
            ext_image_copy_capture_frame_v1::Event::Failed { .. } => seen.done = Some(false),
            _ => {}
        }
    }
}

delegate_noop!(Seen: ignore ZwpLinuxDmabufV1);
delegate_noop!(Seen: ignore ZwpLinuxBufferParamsV1);
delegate_noop!(Seen: ignore WlBuffer);
delegate_noop!(Seen: ExtImageCopyCaptureManagerV1);
delegate_noop!(Seen: ExtImageCaptureSourceV1);
delegate_noop!(Seen: HyprlandWorkspaceImageCaptureSourceManagerV1);
