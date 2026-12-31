//! How a surface's picture gets the scale of its output, fractional where the compositor can.

use smithay_client_toolkit::dispatch2::Dispatch2;
use wayland_client::{
    Connection, QueueHandle,
    protocol::{wl_output::WlOutput, wl_surface::WlSurface},
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    viewporter::client::wp_viewport::WpViewport,
};

use super::{Noop, Shell};

/// Fits a surface's picture to its size, and hears of its scale.
pub(super) struct Scaler {
    viewport: WpViewport,
    fractional: Option<WpFractionalScaleV1>,
}

impl Drop for Scaler {
    fn drop(&mut self) {
        self.viewport.destroy();
        if let Some(f) = &self.fractional {
            f.destroy();
        }
    }
}

/// Has a surface show its picture in a logical size.
pub(super) fn scale_surface(scaler: Option<&Scaler>, surface: &WlSurface, (w, h): (u32, u32), scale: f64) {
    match scaler {
        Some(scaler) => scaler.viewport.set_destination(w as i32, h as i32),
        None => surface.set_buffer_scale((scale.round() as i32).max(1)),
    }
}

pub(super) fn physical((w, h): (u32, u32), scale: f64) -> (u32, u32) {
    let p = slint::LogicalSize::new(w as f32, h as f32).to_physical(scale as f32);
    (p.width, p.height)
}

impl Shell {
    /// What scales a surface's picture, where the compositor offers it.
    pub(super) fn scaler(&self, surface: &WlSurface) -> Option<Scaler> {
        Some(Scaler {
            viewport: self.viewporter.as_ref()?.get_viewport(surface, &self.qh, Noop),
            fractional: self.fractional.as_ref().map(|f| f.get_fractional_scale(surface, &self.qh, ScaleOf(surface.clone()))),
        })
    }

    /// An output's scale, in the 120ths that fractional scaling has; in whole numbers without a viewport.
    pub(super) fn output_scale(&self, output: &WlOutput) -> f64 {
        let Some(info) = self.output_state.info(output) else { return 1.0 };
        match (info.modes.iter().find(|m| m.current), info.logical_size) {
            (Some(m), Some((lw, lh))) if self.viewporter.is_some() && lw > 0 && lh > 0 => {
                (m.dimensions.0.max(m.dimensions.1) as f64 / lw.max(lh) as f64 * 120.0).round() / 120.0
            }
            _ => info.scale_factor.max(1) as f64,
        }
    }
}

struct ScaleOf(WlSurface);

impl Dispatch2<WpFractionalScaleV1, Shell> for ScaleOf {
    fn event(&self, shell: &mut Shell, _: &WpFractionalScaleV1, event: wp_fractional_scale_v1::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            shell.rescale(&self.0, scale as f64 / 120.0);
        }
    }
}
