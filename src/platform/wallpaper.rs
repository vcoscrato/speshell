//! Background layer surfaces. Each output keeps showing the previous wallpaper
//! until the replacement has been decoded and committed at the right scale.

use std::{fs::File, os::fd::AsFd};

use calloop::{
    LoopHandle,
    channel::{Event, Sender, channel},
};
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    shell::{
        WaylandSurface,
        wlr_layer::{Layer, LayerSurface},
    },
};
use wayland_client::{
    Connection, QueueHandle,
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_output, wl_shm,
        wl_surface::WlSurface,
    },
};

use super::{
    Noop, Shell, listeners, memfd_of,
    scale::{Scaler, physical, scale_surface},
};
use crate::themes::wallpaper::Source;

/// What the outputs' wallpapers show, or are to.
pub(super) struct Wallpaper {
    source: Option<Source>,
    /// Goes up with every source, so that what was still being painted of the last isn't shown.
    generation: u64,
    pub(super) stills: Vec<Still>,
    painted: Sender<Painted>,
}

impl Wallpaper {
    pub(super) fn new(loop_handle: &LoopHandle<'static, Shell>) -> Self {
        let (painted, arriving) = channel();
        loop_handle
            .insert_source(arriving, |event, (), shell: &mut Shell| {
                if let Event::Msg(painted) = event {
                    shell.show_still(painted);
                }
            })
            .expect("wallpaper channel");
        Self { source: None, generation: 0, stills: Vec::new(), painted }
    }

    /// Paints still `i` on a thread, once it has a size.
    fn paint(&self, i: usize) {
        let (Some(source), still) = (self.source.clone(), &self.stills[i]) else { return };
        if still.size.0 == 0 {
            return;
        }
        let (name, size, generation, painted) = (still.name.clone(), physical(still.size, still.scale), self.generation, self.painted.clone());
        std::thread::spawn(move || {
            if let Some(mut pixels) = source.decode(size.0, size.1).filter(|p| p.len() == size.0 as usize * size.1 as usize * 4) {
                for px in pixels.as_chunks_mut::<4>().0 {
                    px.swap(0, 2);
                }
                // Never mapped here: the compositor maps it, and the pages go when its buffer does.
                let file = memfd_of(c"speshell-wallpaper", &pixels);
                drop(pixels);
                match file {
                    Ok(file) => {
                        let _ = painted.send(Painted { name, size, generation, file });
                    }
                    Err(e) => eprintln!("speshell: wallpaper for {name}: {e}"),
                }
            }
            // Decoding leaves this thread's arena holding freed pages; give them back.
            unsafe { libc::malloc_trim(0) };
        });
    }
}

/// A painted wallpaper.
struct Painted {
    /// The output it is for.
    name: String,
    /// In pixels.
    size: (u32, u32),
    generation: u64,
    /// A memfd with its XRGB8888 rows.
    file: File,
}

/// An output's wallpaper.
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

struct StillBuffer;

impl Dispatch2<WlBuffer, Shell> for StillBuffer {
    fn event(&self, shell: &mut Shell, buffer: &WlBuffer, event: wl_buffer::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if let wl_buffer::Event::Release = event {
            shell.release_still(buffer);
        }
    }
}

impl Shell {
    pub(super) fn set_wallpaper(&mut self, source: Option<Source>) {
        self.wallpaper.generation += 1;
        self.wallpaper.source = source;
        if self.wallpaper.source.is_none() {
            self.wallpaper.stills.clear();
        }
        for i in 0..self.wallpaper.stills.len() {
            self.wallpaper.paint(i);
        }
        self.sync_stills();
        self.sync_idle_inhibitor();
    }

    /// Adds a still for each output that doesn't have one yet.
    pub(super) fn sync_stills(&mut self) {
        for output in self.output_state.outputs() {
            self.add_still(output);
        }
    }

    pub(super) fn add_still(&mut self, output: wl_output::WlOutput) {
        let (Some(_), Some(name)) = (&self.wallpaper.source, self.output_state.info(&output).and_then(|i| i.name)) else { return };
        if self.wallpaper.stills.iter().any(|s| s.output == output) {
            return;
        }
        let layer = self.full_screen(Layer::Background, "speshell-wallpaper", Some(&output));
        let scaler = self.scaler(layer.wl_surface());
        layer.commit();
        let scale = self.output_scale(&output);
        self.wallpaper.stills.push(Still { layer, output, name, size: (0, 0), scale, scaler, buffer: None });
    }

    /// Shows a painted wallpaper. Its memfd closes on return: the compositor holds its own
    /// copy of the descriptor and mapping for as long as the buffer exists.
    fn show_still(&mut self, Painted { name, size: (w, h), generation, file }: Painted) {
        if generation != self.wallpaper.generation {
            return;
        }
        let Some(still) = self.wallpaper.stills.iter_mut().find(|s| s.name == name && physical(s.size, s.scale) == (w, h)) else { return };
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
        listeners::emit_wallpaper_shown(&name);
    }

    fn release_still(&mut self, buffer: &WlBuffer) {
        if let Some(still) = self.wallpaper.stills.iter_mut().find(|s| s.buffer.as_ref() == Some(buffer)) {
            buffer.destroy();
            still.buffer = None;
        }
    }

    pub(super) fn rescale_wallpaper(&mut self, surface: &WlSurface, scale: f64) {
        let Some(i) = self.wallpaper.stills.iter().position(|s| s.layer.wl_surface() == surface && s.scale != scale) else { return };
        self.wallpaper.stills[i].scale = scale;
        self.wallpaper.paint(i);
    }

    /// Takes a wallpaper's size and paints it; false for any other surface.
    pub(super) fn configure_wallpaper(&mut self, layer: &LayerSurface, size: (u32, u32)) -> bool {
        let Some(i) = self.wallpaper.stills.iter().position(|s| &s.layer == layer) else { return false };
        let still = &mut self.wallpaper.stills[i];
        if size != still.size && size.0 > 0 && size.1 > 0 {
            still.size = size;
            self.wallpaper.paint(i);
        } else if still.buffer.is_none() {
            still.layer.commit();
        }
        true
    }
}
