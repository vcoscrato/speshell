//! What the screens show, read back over wlr-screencopy (Hyprland and sway offer it).

use std::time::Duration;

use slint::Rgba8Pixel;
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    reexports::protocols_wlr::screencopy::v1::client::{
        zwlr_screencopy_frame_v1::{self, Flags, ZwlrScreencopyFrameV1},
        zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
    },
    shm::slot::{Buffer, SlotPool},
};
use wayland_client::{Connection, QueueHandle, WEnum, globals::GlobalList, protocol::wl_output::Transform, protocol::wl_shm::Format};

use super::{Noop, Shell, event_loop::ask};
use crate::core::pictures::Pixels;

/// An output's name and what it shows.
type Picture = (String, Pixels);

struct Capture {
    frame: ZwlrScreencopyFrameV1,
    output: String,
    /// What the compositor copies into, once it said how large that is.
    into: Option<(SlotPool, Buffer, Format, i32)>,
    upside_down: bool,
    done: async_channel::Sender<Picture>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.frame.destroy();
    }
}

pub(super) struct Captures {
    manager: Option<ZwlrScreencopyManagerV1>,
    under_way: Vec<Capture>,
}

impl Captures {
    pub(super) fn new(globals: &GlobalList, qh: &QueueHandle<Shell>) -> Self {
        Self { manager: globals.bind(qh, 1..=1, Noop).ok(), under_way: Vec::new() }
    }
}

/// What every output shows, without the pointer: those the compositor gives within `wait`, which
/// is about a frame. One that is off or turned, or in more than 8 bits a color, is left out.
pub async fn capture(wait: Duration) -> Vec<Picture> {
    let (done, taken) = async_channel::unbounded();
    ask(None, move |shell| shell.capture(&done));
    let mut pictures = Vec::new();
    let all = async {
        while let Ok(picture) = taken.recv().await {
            pictures.push(picture);
        }
    };
    let late = async {
        async_io::Timer::after(wait).await;
    };
    futures_lite::future::or(all, late).await;
    pictures
}

impl Shell {
    fn capture(&mut self, done: &async_channel::Sender<Picture>) {
        let Some(manager) = &self.captures.manager else { return };
        for output in self.output_state.outputs() {
            let Some(info) = self.output_state.info(&output).filter(|i| i.transform == Transform::Normal) else { continue };
            let Some(name) = info.name else { continue };
            let frame = manager.capture_output(0, &output, &self.qh, CaptureData);
            self.captures.under_way.push(Capture { frame, output: name, into: None, upside_down: false, done: done.clone() });
        }
    }
}

struct CaptureData;

impl Dispatch2<ZwlrScreencopyFrameV1, Shell> for CaptureData {
    fn event(&self, shell: &mut Shell, frame: &ZwlrScreencopyFrameV1, event: zwlr_screencopy_frame_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        use zwlr_screencopy_frame_v1::Event;
        let Some(i) = shell.captures.under_way.iter().position(|c| c.frame == *frame) else { return };
        let capture = &mut shell.captures.under_way[i];
        match event {
            Event::Buffer { format: WEnum::Value(format), width, height, stride } if order(format).is_some() => {
                let size = stride as usize * height as usize;
                let into = SlotPool::new(size.max(1), &shell.shm).ok().and_then(|mut pool| {
                    let (buffer, _) = pool.create_buffer(width as i32, height as i32, stride as i32, format).ok()?;
                    Some((pool, buffer, format, width as i32))
                });
                match &into {
                    Some((_, buffer, ..)) => frame.copy(buffer.wl_buffer()),
                    None => return drop(shell.captures.under_way.swap_remove(i)),
                }
                capture.into = into;
            }
            Event::Flags { flags } => capture.upside_down = matches!(flags, WEnum::Value(flags) if flags.contains(Flags::YInvert)),
            Event::Ready { .. } => {
                let mut capture = shell.captures.under_way.swap_remove(i);
                if let Some(pixels) = capture.read() {
                    let _ = capture.done.try_send((capture.output.clone(), pixels));
                }
            }
            Event::Buffer { .. } | Event::Failed => drop(shell.captures.under_way.swap_remove(i)),
            _ => {}
        }
    }
}

/// Where a format has a pixel's red, green and blue.
fn order(format: Format) -> Option<[usize; 3]> {
    match format {
        Format::Xrgb8888 | Format::Argb8888 => Some([2, 1, 0]),
        Format::Xbgr8888 | Format::Abgr8888 => Some([0, 1, 2]),
        _ => None,
    }
}

impl Capture {
    fn read(&mut self) -> Option<Pixels> {
        let (pool, buffer, format, width) = self.into.as_mut()?;
        let ([r, g, b], stride, height) = (order(*format)?, buffer.stride() as usize, buffer.height() as usize);
        let bytes = buffer.canvas(pool)?;
        let mut pixels = Pixels::new(*width as u32, height as u32);
        for (y, row) in pixels.make_mut_slice().chunks_exact_mut(*width as usize).enumerate() {
            let from = if self.upside_down { height - 1 - y } else { y } * stride;
            for (to, from) in row.iter_mut().zip(bytes[from..].as_chunks::<4>().0) {
                *to = Rgba8Pixel::new(from[r], from[g], from[b], 255);
            }
        }
        Some(pixels)
    }
}
