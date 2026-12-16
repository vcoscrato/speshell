//! Background layer surfaces. Each output keeps showing the previous wallpaper
//! until the replacement has been decoded and committed at the right scale.

use super::{Scaler, Shell, event_loop, output_scale, physical, scale_surface, scaler};
use smithay_client_toolkit::{
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface},
    },
    shm::raw::RawPool,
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
pub(super) type Painted = (String, u32, u32, u64, Vec<u8>);

pub(super) struct Still {
    pub(super) layer: LayerSurface,
    pub(super) output: wl_output::WlOutput,
    name: String,
    size: (u32, u32),
    scale: f64,
    scaler: Option<Scaler>,
    pool: Option<RawPool>,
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
        if let Some(mut pixels) = paint(w, h).filter(|p| p.len() == (w * h * 4) as usize) {
            for px in pixels.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            let _ = sender.send((name, w, h, generation, pixels));
        }
        unsafe { libc::malloc_trim(0) };
    });
}

impl Shell {
    pub fn set_wallpaper(&mut self, paint: Option<Paint>) {
        self.wallpaper_generation += 1;
        self.wallpaper = paint.clone();
        let Some(paint) = paint else {
            for still in &self.stills {
                self.idle.on_surface_unmapping(still.layer.wl_surface());
            }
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
        let surface = self.compositor.create_surface(&self.qh);
        let scaler = scaler(self.viewporter.as_ref(), self.fractional.as_ref(), &surface, &self.qh);
        let layer = self.layer_shell.create_layer_surface(&self.qh, surface, Layer::Background, Some(String::from("speshell-wallpaper")), Some(&output));
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.commit();
        let scale = output_scale(&self.output_state, &output, self.viewporter.is_some());
        self.stills.push(Still { layer, output, name, size: (0, 0), scale, scaler, pool: None, buffer: None });
    }

    pub(super) fn paint_still(&mut self, name: &str, w: u32, h: u32, generation: u64, pixels: Vec<u8>) {
        if generation != self.wallpaper_generation {
            return;
        }
        let Some(still) = self.stills.iter_mut().find(|s| s.name == name && physical(s.size, s.scale) == (w, h)) else { return };
        let Ok(mut pool) = RawPool::new(pixels.len(), &self.shm) else { return };
        pool.mmap()[..pixels.len()].copy_from_slice(&pixels);
        drop(pixels);
        let buffer = pool.create_buffer(0, w as i32, h as i32, w as i32 * 4, wl_shm::Format::Xrgb8888, StillBuffer, &self.qh);
        let surface = still.layer.wl_surface();
        surface.attach(Some(&buffer), 0, 0);
        scale_surface(still.scaler.as_ref(), Some(surface), still.size, still.scale);
        surface.damage_buffer(0, 0, w as i32, h as i32);
        still.layer.commit();
        if let Some(old) = still.buffer.replace(buffer) {
            old.destroy();
        }
        still.pool = Some(pool);
        unsafe { libc::malloc_trim(0) };
        event_loop::emit_wallpaper_shown(name);
    }

    fn release_still(&mut self, buffer: &WlBuffer) {
        if let Some(still) = self.stills.iter_mut().find(|s| s.buffer.as_ref() == Some(buffer)) {
            buffer.destroy();
            still.buffer = None;
            still.pool = None;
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
        } else if still.buffer.is_none() && still.pool.is_none() {
            still.layer.commit();
        }
        true
    }
}
