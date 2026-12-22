//! Background layer surfaces. Each output keeps showing the previous wallpaper
//! until the replacement has been decoded and committed at the right scale.

use std::{fs::File, os::fd::AsFd};

use super::{Noop, Scaler, Shell, event_loop, memfd, output_scale, physical, scale_surface, scaler};
use smithay_client_toolkit::shell::{
    WaylandSurface,
    wlr_layer::{Layer, LayerSurface},
};
use wayland_client::{
    Connection, QueueHandle,
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_output, wl_shm,
        wl_surface::WlSurface,
    },
};

pub type Paint = std::sync::Arc<dyn Fn(u32, u32) -> Option<Vec<u8>> + Send + Sync>;
/// A painted wallpaper: output name, physical size, generation, and the memfd holding its
/// XRGB8888 rows.
pub(super) type Painted = (String, u32, u32, u64, File);

pub(super) struct Still {
    pub(super) layer: LayerSurface,
    pub(super) output: wl_output::WlOutput,
    name: String,
    size: (u32, u32),
    scale: f64,
    scaler: Option<Scaler>,
    buffer: Option<WlBuffer>,
}

impl Drop for Still {
    fn drop(&mut self) {
        if let Some(buffer) = self.buffer.take() {
            buffer.destroy();
        }
    }
}

pub struct StillBuffer;
impl smithay_client_toolkit::dispatch2::Dispatch2<WlBuffer, Shell> for StillBuffer {
    fn event(&self, shell: &mut Shell, buffer: &WlBuffer, event: wl_buffer::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if let wl_buffer::Event::Release = event {
            shell.release_still(buffer);
        }
    }
}

fn paint_on_thread(still: &mut Still, paint: &Paint, generation: u64, sender: &calloop::channel::Sender<Painted>) {
    let (name, paint, (w, h), sender) = (still.name.clone(), paint.clone(), physical(still.size, still.scale), sender.clone());
    std::thread::spawn(move || {
        if let Some(mut pixels) = paint(w, h).filter(|p| p.len() == w as usize * h as usize * 4) {
            for px in pixels.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            // Never mapped here: the compositor maps it, and the pages go when its buffer does.
            let file = memfd(c"speshell-wallpaper", &pixels);
            drop(pixels);
            match file {
                Ok(file) => {
                    let _ = sender.send((name, w, h, generation, file));
                }
                Err(e) => eprintln!("speshell: wallpaper for {name}: {e}"),
            }
        }
        // Decoding leaves this thread's arena holding freed pages; give them back.
        unsafe { libc::malloc_trim(0) };
    });
}

impl Shell {
    pub fn set_wallpaper(&mut self, paint: Option<Paint>) {
        self.wallpaper_generation += 1;
        self.wallpaper = paint.clone();
        let Some(paint) = paint else {
            self.stills.clear();
            self.sync_idle_inhibitor();
            return;
        };
        for still in self.stills.iter_mut().filter(|s| s.size.0 > 0) {
            paint_on_thread(still, &paint, self.wallpaper_generation, &self.still_sender);
        }
        self.sync_stills();
        self.sync_idle_inhibitor();
    }

    /// Creates missing wallpaper stills for any output that does not yet have one.
    pub(super) fn sync_stills(&mut self) {
        if self.wallpaper.is_none() {
            return;
        }
        for output in self.output_state.outputs().collect::<Vec<_>>() {
            if !self.stills.iter().any(|s| s.output == output) {
                self.add_still(output);
            }
        }
    }

    pub(super) fn add_still(&mut self, output: wl_output::WlOutput) {
        let (Some(_), Some(name)) = (&self.wallpaper, self.output_state.info(&output).and_then(|i| i.name)) else { return };
        if self.stills.iter().any(|s| s.output == output) {
            return;
        }
        let layer = self.full_screen(Layer::Background, "speshell-wallpaper", Some(&output));
        let scaler = scaler(self.viewporter.as_ref(), self.fractional.as_ref(), layer.wl_surface(), &self.qh);
        layer.commit();
        let scale = output_scale(&self.output_state, &output, self.viewporter.is_some());
        self.stills.push(Still { layer, output, name, size: (0, 0), scale, scaler, buffer: None });
    }

    /// Shows a painted wallpaper. Its memfd closes on return: the compositor holds its own
    /// copy of the descriptor and mapping for as long as the buffer exists.
    pub(super) fn paint_still(&mut self, name: &str, w: u32, h: u32, generation: u64, file: File) {
        if generation != self.wallpaper_generation {
            return;
        }
        let Some(still) = self.stills.iter_mut().find(|s| s.name == name && physical(s.size, s.scale) == (w, h)) else { return };
        // wl_shm sizes are i32; within that, so are the width, height and stride.
        let len = w as u64 * h as u64 * 4;
        if len == 0 || len > i32::MAX as u64 {
            return;
        }
        let pool = self.shm.wl_shm().create_pool(file.as_fd(), len as i32, &self.qh, Noop);
        let buffer = pool.create_buffer(0, w as i32, h as i32, w as i32 * 4, wl_shm::Format::Xrgb8888, &self.qh, StillBuffer);
        // A buffer outlives its pool's object: the memory stays until the buffer is destroyed.
        pool.destroy();
        drop(file);
        let surface = still.layer.wl_surface();
        surface.attach(Some(&buffer), 0, 0);
        scale_surface(still.scaler.as_ref(), surface, still.size, still.scale);
        surface.damage_buffer(0, 0, w as i32, h as i32);
        still.layer.commit();
        if let Some(old) = still.buffer.replace(buffer) {
            old.destroy();
        }
        event_loop::emit_wallpaper_shown(name);
    }

    fn release_still(&mut self, buffer: &WlBuffer) {
        if let Some(still) = self.stills.iter_mut().find(|s| s.buffer.as_ref() == Some(buffer)) {
            buffer.destroy();
            still.buffer = None;
        }
    }

    pub(super) fn rescale_wallpaper(&mut self, surface: &WlSurface, scale: f64) {
        if let Some(still) = self.stills.iter_mut().find(|s| s.layer.wl_surface() == surface)
            && still.scale != scale
        {
            still.scale = scale;
            if still.size.0 > 0
                && let Some(paint) = &self.wallpaper
            {
                paint_on_thread(still, paint, self.wallpaper_generation, &self.still_sender);
            }
        }
    }

    pub(super) fn configure_wallpaper(&mut self, layer: &LayerSurface, size: (u32, u32)) -> bool {
        let Some(still) = self.stills.iter_mut().find(|s| &s.layer == layer) else { return false };
        if size != still.size && size.0 > 0 && size.1 > 0 {
            still.size = size;
            if let Some(paint) = &self.wallpaper {
                paint_on_thread(still, paint, self.wallpaper_generation, &self.still_sender);
            }
        } else if still.buffer.is_none() {
            still.layer.commit();
        }
        true
    }
}
