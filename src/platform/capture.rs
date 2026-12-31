//! What the screens show, over wlr-screencopy (Hyprland and sway offer it). The compositor draws it into a texture of
//! ours where the driver lets it, so that it can be shown without a trip through memory, and into shared memory else.

use std::{cell::OnceCell, collections::HashSet, sync::Arc, time::Duration};

use glow::HasContext;
use slint::{Image, Rgba8Pixel};
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    reexports::protocols_wlr::screencopy::v1::client::{
        zwlr_screencopy_frame_v1::{self, Flags, ZwlrScreencopyFrameV1},
        zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
    },
    shm::slot::{Buffer, SlotPool},
};
use wayland_client::{
    Connection, Proxy, QueueHandle, WEnum,
    backend::ObjectData,
    globals::GlobalList,
    protocol::{
        wl_buffer::WlBuffer,
        wl_output::{Transform, WlOutput},
        wl_shm::Format,
    },
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_v1::{self, ZwpLinuxDmabufV1},
};

use super::{Noop, Shell, dmabuf, event_loop::ask, gl};
use crate::core::{compositor, pictures::Pixels};
use crate::themes::fx::gpu::{Gpu, Texture, gpu};

/// What an output showed.
pub struct Shot {
    pub output: String,
    pub size: (u32, u32),
    /// On the graphics card, once it was drawn or is to be shown there.
    texture: OnceCell<Texture>,
    pixels: OnceCell<Pixels>,
}

impl Shot {
    /// For a window to show, no longer than this lives.
    pub fn image(&self) -> Image {
        if !gl::enabled() {
            return Image::from_rgba8(self.pixels().clone());
        }
        // Slint takes three times as long with the pixels.
        let upload = || {
            gl::make_current();
            let texture = gpu().texture_rgba(self.pixels().as_bytes(), self.size.0, self.size.1);
            gpu().crisp(&texture);
            texture
        };
        self.texture.get_or_init(upload).image()
    }

    pub fn pixels(&self) -> &Pixels {
        self.pixels.get_or_init(|| {
            let mut pixels = Pixels::new(self.size.0, self.size.1);
            if let Some(texture) = self.texture.get() {
                gl::make_current();
                gpu().read_canvas(texture, pixels.make_mut_bytes());
            }
            pixels
        })
    }
}

/// What the compositor offers to draw into.
#[derive(Default)]
struct Offer {
    memory: Option<(Format, u32, u32, u32)>,
    texture: Option<(u32, u32, u32)>,
}

/// What the compositor draws into.
enum Canvas {
    /// Its pixels, their format, and how many make a row.
    Memory(SlotPool, Buffer, Format, u32),
    Texture(Texture, Lent),
}

/// A texture as the compositor knows it, until the capture is over.
struct Lent {
    params: ZwpLinuxBufferParamsV1,
    /// Once the compositor made it.
    buffer: Option<WlBuffer>,
}

impl Drop for Lent {
    fn drop(&mut self) {
        self.params.destroy();
        self.buffer.iter().for_each(WlBuffer::destroy);
    }
}

struct Capture {
    frame: ZwlrScreencopyFrameV1,
    output: String,
    /// The size it is to have, unless that was asked for.
    expected: Option<(WlOutput, (u32, u32))>,
    offer: Offer,
    canvas: Option<Canvas>,
    upside_down: bool,
    done: async_channel::Sender<Shot>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.frame.destroy();
    }
}

pub(super) struct Captures {
    manager: Option<ZwlrScreencopyManagerV1>,
    dmabuf: Option<ZwpLinuxDmabufV1>,
    /// The formats, with their modifiers, that the compositor takes.
    known: HashSet<(u32, u64)>,
    under_way: Vec<Capture>,
}

impl Captures {
    pub(super) fn new(globals: &GlobalList, qh: &QueueHandle<Shell>) -> Self {
        // Later versions tell the formats in another way.
        let dmabuf = gl::enabled().then(|| globals.bind(qh, 3..=3, CaptureData).ok()).flatten();
        Self { manager: globals.bind(qh, 1..=3, Noop).ok(), dmabuf, known: HashSet::new(), under_way: Vec::new() }
    }
}

/// What every output shows, without the pointer: those the compositor gives within `wait`, which
/// is about a frame. One that is off, or turned under another compositor than Hyprland, is left out.
pub async fn capture(wait: Duration) -> Vec<Shot> {
    let (done, taken) = async_channel::unbounded();
    ask(None, move |shell| shell.capture(&done));
    let mut shots = Vec::new();
    let all = async {
        while let Ok(shot) = taken.recv().await {
            shots.push(shot);
        }
    };
    let late = async {
        async_io::Timer::after(wait).await;
    };
    futures_lite::future::or(all, late).await;
    shots
}

/// Frees what shots that are gone held on the graphics card.
pub fn sweep() {
    if gl::enabled() {
        gl::make_current();
        gpu().collect();
    }
}

impl Shell {
    fn capture(&mut self, done: &async_channel::Sender<Shot>) {
        // A screen that sleeps answers only once it wakes, when nobody waits any more.
        self.captures.under_way.retain(|c| !c.done.is_closed());
        let Some(manager) = &self.captures.manager else { return };
        for output in self.output_state.outputs() {
            let Some(info) = self.output_state.info(&output) else { continue };
            // Hyprland gives a turned screen the way up it is seen; others don't, and it is left out.
            if info.transform != Transform::Normal && !compositor::available() {
                continue;
            }
            let Some(name) = info.name else { continue };
            // Hyprland tells of a turn only by the size in points.
            let sideways = |(w, h): (i32, i32)| info.logical_size.is_some_and(|(across, down)| (across < down) != (w < h));
            let seen = |(w, h)| if sideways((w, h)) { (h as u32, w as u32) } else { (w as u32, h as u32) };
            let mode = info.modes.iter().find(|m| m.current).filter(|_| compositor::available());
            let expected = mode.map(|m| (output.clone(), seen(m.dimensions)));
            let frame = manager.capture_output(0, &output, &self.qh, CaptureData);
            self.captures.under_way.push(Capture {
                frame,
                output: name,
                expected,
                offer: Offer::default(),
                canvas: None,
                upside_down: false,
                done: done.clone(),
            });
        }
    }

    /// Has the compositor draw capture `i` into a texture, or into memory where that can't be.
    fn copy_capture(&mut self, i: usize) {
        let capture = &mut self.captures.under_way[i];
        // Hyprland goes on offering the size a screen had before it was turned, but not for an area of it, which it takes in pixels.
        if let (Some((output, (w, h))), Some((_, width, height, _)), Some(manager)) = (capture.expected.take(), capture.offer.memory, &self.captures.manager)
            && (w, h) != (width, height)
        {
            let again = manager.capture_output_region(0, &output, 0, 0, w as i32, h as i32, &self.qh, CaptureData);
            std::mem::replace(&mut capture.frame, again).destroy();
            capture.offer = Offer::default();
            return;
        }
        if self.offer_texture(i).is_none() && self.offer_memory(i).is_none() {
            self.captures.under_way.swap_remove(i);
        }
    }

    fn offer_texture(&mut self, i: usize) -> Option<()> {
        let capture = &self.captures.under_way[i];
        let (format, width, height) = capture.offer.texture?;
        // The ones with blue first, as the texture has it.
        if ![*b"XR24", *b"AR24"].map(u32::from_le_bytes).contains(&format) {
            return None;
        }
        gl::make_current();
        let texture = gpu().canvas(width, height);
        let memory = dmabuf::export(texture.id).filter(|memory| self.captures.known.contains(&(format, memory.modifier)))?;
        let params = self.captures.dmabuf.as_ref()?.create_params(&self.qh, CaptureData);
        memory.describe(&params);
        params.create(width as i32, height as i32, format, zwp_linux_buffer_params_v1::Flags::empty());
        self.captures.under_way[i].canvas = Some(Canvas::Texture(texture, Lent { params, buffer: None }));
        Some(())
    }

    fn offer_memory(&mut self, i: usize) -> Option<()> {
        let capture = &mut self.captures.under_way[i];
        let (format, width, height, stride) = capture.offer.memory?;
        reader(format)?;
        let mut pool = SlotPool::new((stride as usize * height as usize).max(1), &self.shm).ok()?;
        let (buffer, _) = pool.create_buffer(width as i32, height as i32, stride as i32, format).ok()?;
        capture.frame.copy(buffer.wl_buffer());
        capture.canvas = Some(Canvas::Memory(pool, buffer, format, width));
        Some(())
    }
}

struct CaptureData;

impl Dispatch2<ZwlrScreencopyFrameV1, Shell> for CaptureData {
    fn event(&self, shell: &mut Shell, frame: &ZwlrScreencopyFrameV1, event: zwlr_screencopy_frame_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        use zwlr_screencopy_frame_v1::Event;
        let Some(i) = shell.captures.under_way.iter().position(|c| c.frame == *frame) else { return };
        let capture = &mut shell.captures.under_way[i];
        match event {
            Event::Buffer { format: WEnum::Value(format), width, height, stride } => {
                capture.offer.memory = Some((format, width, height, stride));
                // Before version 3 there is nothing else on offer.
                if frame.version() < 3 {
                    shell.copy_capture(i);
                }
            }
            Event::LinuxDmabuf { format, width, height } => capture.offer.texture = Some((format, width, height)),
            Event::BufferDone => shell.copy_capture(i),
            Event::Flags { flags } => capture.upside_down = matches!(flags, WEnum::Value(flags) if flags.contains(Flags::YInvert)),
            Event::Ready { .. } => {
                let mut capture = shell.captures.under_way.swap_remove(i);
                if let Some(shot) = capture.shot() {
                    let _ = capture.done.try_send(shot);
                }
            }
            Event::Failed => drop(shell.captures.under_way.swap_remove(i)),
            _ => {}
        }
    }
}

impl Dispatch2<ZwpLinuxBufferParamsV1, Shell> for CaptureData {
    fn event(&self, shell: &mut Shell, on: &ZwpLinuxBufferParamsV1, event: zwp_linux_buffer_params_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        let mine = |c: &Capture| matches!(&c.canvas, Some(Canvas::Texture(_, lent)) if lent.params == *on);
        let Some(i) = shell.captures.under_way.iter().position(mine) else { return };
        match event {
            zwp_linux_buffer_params_v1::Event::Created { buffer } => {
                let capture = &mut shell.captures.under_way[i];
                capture.frame.copy(&buffer);
                if let Some(Canvas::Texture(_, lent)) = &mut capture.canvas {
                    lent.buffer = Some(buffer);
                }
            }
            _ => {
                shell.captures.under_way[i].canvas = None;
                if shell.offer_memory(i).is_none() {
                    shell.captures.under_way.swap_remove(i);
                }
            }
        }
    }

    fn event_created_child(_: u16, qh: &QueueHandle<Shell>) -> Arc<dyn ObjectData> {
        qh.make_data::<WlBuffer, _>(Noop)
    }
}

impl Dispatch2<ZwpLinuxDmabufV1, Shell> for CaptureData {
    fn event(&self, shell: &mut Shell, _: &ZwpLinuxDmabufV1, event: zwp_linux_dmabuf_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if let zwp_linux_dmabuf_v1::Event::Modifier { format, modifier_hi, modifier_lo } = event {
            shell.captures.known.insert((format, u64::from(modifier_hi) << 32 | u64::from(modifier_lo)));
        }
    }
}

impl Gpu {
    /// A texture for a program that writes blue first and no alpha to draw into, shown pixel for pixel.
    fn canvas(&self, width: u32, height: u32) -> Texture {
        let texture = self.texture(width, height, glow::RGBA8, glow::UNSIGNED_BYTE, None);
        self.crisp(&texture);
        unsafe {
            self.gl.bind_texture(glow::TEXTURE_2D, Some(texture.id));
            for (p, v) in [(glow::TEXTURE_SWIZZLE_R, glow::BLUE), (glow::TEXTURE_SWIZZLE_B, glow::RED), (glow::TEXTURE_SWIZZLE_A, glow::ONE)] {
                self.gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
            }
            self.gl.bind_texture(glow::TEXTURE_2D, None);
        }
        texture
    }

    /// Has Slint show a texture's pixels as they are, however large.
    fn crisp(&self, texture: &Texture) {
        unsafe {
            self.gl.bind_texture(glow::TEXTURE_2D, Some(texture.id));
            for p in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
                self.gl.tex_parameter_i32(glow::TEXTURE_2D, p, glow::NEAREST as i32);
            }
            self.gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }

    /// What was drawn into a `canvas`, as opaque RGBA rows.
    fn read_canvas(&self, texture: &Texture, into: &mut [u8]) {
        let gl = &self.gl;
        unsafe {
            // Through a framebuffer: NVIDIA's driver reads a texture another program drew into as empty.
            let previous = gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING);
            let from = gl.create_framebuffer().expect("framebuffer");
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(from));
            gl.framebuffer_texture_2d(glow::READ_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture.id), 0);
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            gl.read_pixels(0, 0, texture.width as i32, texture.height as i32, glow::BGRA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(into)));
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, previous);
            gl.delete_framebuffer(from);
        }
        into.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
    }
}

/// How to read a pixel of a format.
pub(super) fn reader(format: Format) -> Option<fn(u32) -> Rgba8Pixel> {
    match format {
        Format::Xrgb8888 | Format::Argb8888 => Some(|p| Rgba8Pixel::new((p >> 16) as u8, (p >> 8) as u8, p as u8, 255)),
        Format::Xbgr8888 | Format::Abgr8888 => Some(|p| Rgba8Pixel::new(p as u8, (p >> 8) as u8, (p >> 16) as u8, 255)),
        Format::Xrgb2101010 | Format::Argb2101010 => Some(|p| Rgba8Pixel::new((p >> 22) as u8, (p >> 12) as u8, (p >> 2) as u8, 255)),
        Format::Xbgr2101010 | Format::Abgr2101010 => Some(|p| Rgba8Pixel::new((p >> 2) as u8, (p >> 12) as u8, (p >> 22) as u8, 255)),
        _ => None,
    }
}

impl Capture {
    fn shot(&mut self) -> Option<Shot> {
        let output = self.output.clone();
        match self.canvas.take()? {
            Canvas::Memory(pool, buffer, format, width) => {
                let pixels = self.read(pool, &buffer, format, width)?;
                Some(Shot { output, size: (pixels.width(), pixels.height()), texture: OnceCell::new(), pixels: pixels.into() })
            }
            Canvas::Texture(texture, _) => Some(Shot { output, size: (texture.width, texture.height), texture: texture.into(), pixels: OnceCell::new() }),
        }
    }

    fn read(&self, mut pool: SlotPool, buffer: &Buffer, format: Format, width: u32) -> Option<Pixels> {
        let (read, height, stride) = (reader(format)?, buffer.height() as u32, buffer.stride() as usize);
        let bytes = buffer.canvas(&mut pool)?;
        let mut pixels = Pixels::new(width, height);
        for (y, row) in pixels.make_mut_slice().chunks_exact_mut(width as usize).enumerate() {
            let from = if self.upside_down { height as usize - 1 - y } else { y } * stride;
            row.iter_mut().zip(bytes[from..].as_chunks::<4>().0).for_each(|(to, from)| *to = read(u32::from_le_bytes(*from)));
        }
        Some(pixels)
    }
}
