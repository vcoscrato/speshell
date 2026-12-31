//! The shade over the windows, behind what is open: one pixel, stretched over an output.

use std::time::{Duration, Instant};

use smithay_client_toolkit::{
    compositor::{FrameCallbackData, Region},
    shell::{
        WaylandSurface,
        wlr_layer::{Layer, LayerSurface},
    },
};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

use super::{Noop, Rect, Shade, Shell, region};
use crate::themes::fx::host;

/// How long the shade takes to come and go.
const DIM_FADE: Duration = Duration::from_millis(200);

pub(super) struct Dim {
    pub(super) layer: LayerSurface,
    viewport: WpViewport,
    buffer: Option<WlBuffer>,
    /// The color it goes from and to, and since when.
    from: [f32; 4],
    to: [f32; 4],
    since: Instant,
    /// Whether it goes once it is clear. The pointer passes through it from the start.
    pub(super) leaving: bool,
    size: (u32, u32),
    output: Option<String>,
    holes: Vec<Rect>,
}

impl Dim {
    /// How far it is on its way, from 0 to 1.
    fn progress(&self) -> f32 {
        if self.from == self.to || host::frame_rate().is_none() {
            return 1.0;
        }
        (self.since.elapsed().as_secs_f32() / DIM_FADE.as_secs_f32()).min(1.0)
    }

    fn color(&self) -> [f32; 4] {
        let left = (1.0 - self.progress()).powi(2);
        std::array::from_fn(|i| self.to[i] + (self.from[i] - self.to[i]) * left)
    }

    fn turn(&mut self, to: [f32; 4]) {
        if to != self.to {
            (self.from, self.to, self.since) = (self.color(), to, Instant::now());
        }
    }
}

impl Drop for Dim {
    fn drop(&mut self) {
        self.viewport.destroy();
        if let Some(buffer) = self.buffer.take() {
            buffer.destroy();
        }
    }
}

impl Shell {
    pub(super) fn set_dim(&mut self, dim: Option<Shade>) {
        match (dim, &mut self.dim) {
            (Some((rgba, output, holes)), Some(dim)) if dim.output == output => {
                dim.turn(rgba);
                (dim.holes, dim.leaving) = (holes, false);
                self.paint_dim();
            }
            (Some((rgba, output, holes)), _) => {
                let (Some(_), Some(viewporter)) = (&self.single_pixel, &self.viewporter) else { return };
                let Some(on) = self.output_wanted(output.as_deref()) else {
                    self.dim = None;
                    return;
                };
                let layer = self.full_screen(Layer::Overlay, "speshell-dim", on.as_ref());
                let viewport = viewporter.get_viewport(layer.wl_surface(), &self.qh, Noop);
                layer.commit();
                self.dim =
                    Some(Dim { layer, viewport, buffer: None, from: [0.0; 4], to: rgba, since: Instant::now(), leaving: false, size: (0, 0), output, holes });
            }
            (None, Some(dim)) => {
                dim.turn([0.0; 4]);
                dim.leaving = true;
                self.paint_dim();
            }
            (None, None) => {}
        }
    }

    /// Takes the shade's size and paints it; false for any other surface.
    pub(super) fn configure_dim(&mut self, layer: &LayerSurface, size: (u32, u32)) -> bool {
        let Some(dim) = self.dim.as_mut().filter(|dim| &dim.layer == layer) else { return false };
        dim.size = size;
        self.paint_dim();
        true
    }

    /// Paints the shade as it is by now, and again each frame until it is all there or gone.
    pub(super) fn paint_dim(&mut self) {
        self.dim.take_if(|dim| dim.leaving && (dim.progress() >= 1.0 || dim.buffer.is_none()));
        let (Some(dim), Some(spb)) = (&mut self.dim, &self.single_pixel) else { return };
        if dim.size.0 == 0 || dim.size.1 == 0 {
            return;
        }
        let rgba = dim.color();
        let c = |v: f32| (v.clamp(0.0, 1.0) as f64 * u32::MAX as f64) as u32;
        let buffer = spb.create_u32_rgba_buffer(c(rgba[0]), c(rgba[1]), c(rgba[2]), c(rgba[3]), &self.qh, Noop);
        let surface = dim.layer.wl_surface();
        let whole = (0, 0, dim.size.0 as i32, dim.size.1 as i32);
        let input = region(&self.compositor, &[whole]);
        if let Some(input) = &input {
            for (x, y, w, h) in if dim.leaving { std::slice::from_ref(&whole) } else { &dim.holes } {
                input.subtract(*x, *y, *w, *h);
            }
        }
        surface.set_input_region(input.as_ref().map(Region::wl_region));
        surface.attach(Some(&buffer), 0, 0);
        dim.viewport.set_destination(dim.size.0 as i32, dim.size.1 as i32);
        surface.damage_buffer(0, 0, 1, 1);
        if dim.progress() < 1.0 {
            surface.frame(&self.qh, FrameCallbackData(surface.clone()));
        }
        dim.layer.commit();
        if let Some(old) = dim.buffer.replace(buffer) {
            old.destroy();
        }
    }
}
