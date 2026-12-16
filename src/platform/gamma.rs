//! The night light's colour: every output's gamma ramps, set through
//! wlr-gamma-control-unstable-v1 (Hyprland and sway offer it), so no helper process runs. A
//! control holds its output's ramps while it lives, and dropping it gives the output back as
//! it was. The compositor refuses (`failed`) an output another client already holds, or one
//! without gamma.

use std::{io::Write, os::fd::AsFd};

use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    reexports::protocols_wlr::gamma_control::v1::client::{
        zwlr_gamma_control_manager_v1::ZwlrGammaControlManagerV1,
        zwlr_gamma_control_v1::{self, ZwlrGammaControlV1},
    },
};
use wayland_client::{Connection, Proxy, QueueHandle, globals::GlobalList, protocol::wl_output::WlOutput};

use super::{Noop, Shell, event_loop};

struct Control {
    output: WlOutput,
    control: ZwlrGammaControlV1,
    /// Entries per ramp, 0 until the compositor says.
    size: u32,
}

impl Drop for Control {
    fn drop(&mut self) {
        self.control.destroy();
    }
}

pub(super) struct Gamma {
    manager: Option<ZwlrGammaControlManagerV1>,
    /// The colour temperature asked for, in kelvin; None leaves the outputs alone.
    kelvin: Option<u32>,
    controls: Vec<Control>,
}

impl Gamma {
    pub(super) fn new(globals: &GlobalList, qh: &QueueHandle<Shell>) -> Self {
        Self { manager: globals.bind(qh, 1..=1, Noop).ok(), kelvin: None, controls: Vec::new() }
    }

    pub(super) fn supported(&self) -> bool {
        self.manager.is_some()
    }

    /// Warms every output to `kelvin`, or gives them back with None. Outputs that refused
    /// are asked again.
    pub(super) fn set(&mut self, kelvin: Option<u32>, outputs: impl Iterator<Item = WlOutput>, qh: &QueueHandle<Shell>) {
        let was = std::mem::replace(&mut self.kelvin, kelvin);
        if kelvin.is_none() {
            self.controls.clear();
            return;
        }
        for output in outputs {
            self.add_output(&output, qh);
        }
        if was != kelvin {
            for c in &self.controls {
                apply(c, kelvin);
            }
        }
    }

    pub(super) fn add_output(&mut self, output: &WlOutput, qh: &QueueHandle<Shell>) {
        let Some(manager) = self.manager.as_ref().filter(|_| self.kelvin.is_some()) else { return };
        if self.controls.iter().any(|c| c.output == *output) {
            return;
        }
        let control = manager.get_gamma_control(output, qh, GammaData);
        self.controls.push(Control { output: output.clone(), control, size: 0 });
    }

    pub(super) fn remove_output(&mut self, output: &WlOutput) {
        self.controls.retain(|c| c.output != *output);
    }
}

impl Shell {
    pub(super) fn set_night_light(&mut self, kelvin: Option<u32>) {
        let outputs: Vec<_> = self.output_state.outputs().collect();
        self.gamma.set(kelvin, outputs.into_iter(), &self.qh);
        let _ = self.conn.flush();
    }
}

/// A colour temperature as the red, green and blue gains of the white point, after Tanner
/// Helland's fit of the black body (hyprsunset's), scaled so 6500 K changes nothing.
pub fn gains(kelvin: u32) -> [f64; 3] {
    let fit = |kelvin: u32| {
        let t = kelvin as f64 / 100.0;
        let (r, g, b) = if t <= 66.0 {
            let b = if t <= 19.0 { 0.0 } else { 138.5177312231 * (t - 10.0).ln() - 305.0447927307 };
            (255.0, 99.4708025861 * t.ln() - 161.1195681661, b)
        } else {
            (329.698727446 * (t - 60.0).powf(-0.1332047592), 288.1221695283 * (t - 60.0).powf(-0.0755148492), 255.0)
        };
        [r, g, b].map(|c: f64| c.clamp(0.0, 255.0) / 255.0)
    };
    let (want, white) = (fit(kelvin), fit(6500));
    [0, 1, 2].map(|i| (want[i] / white[i]).min(1.0))
}

/// Sends a control its ramps: each channel a straight line to its gain.
fn apply(c: &Control, kelvin: Option<u32>) {
    let (Some(kelvin), n) = (kelvin, c.size as usize) else { return };
    if n < 2 {
        return;
    }
    let mut table = Vec::with_capacity(n * 6);
    for gain in gains(kelvin) {
        for i in 0..n {
            let v = (i as f64 / (n - 1) as f64 * gain * 65535.0).round() as u16;
            table.extend_from_slice(&v.to_ne_bytes());
        }
    }
    let fd = unsafe { libc::memfd_create(c"speshell-gamma".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return eprintln!("speshell: gamma: memfd: {}", std::io::Error::last_os_error());
    }
    let mut file = unsafe { <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd) };
    if file.write_all(&table).and_then(|()| std::io::Seek::rewind(&mut file)).is_ok() {
        c.control.set_gamma(file.as_fd());
    }
}

/// User data of a gamma control.
pub struct GammaData;

impl Dispatch2<ZwlrGammaControlV1, Shell> for GammaData {
    fn event(&self, shell: &mut Shell, control: &ZwlrGammaControlV1, event: zwlr_gamma_control_v1::Event, conn: &Connection, _: &QueueHandle<Shell>) {
        let gamma = &mut shell.gamma;
        let Some(at) = gamma.controls.iter().position(|c| c.control == *control) else { return };
        match event {
            zwlr_gamma_control_v1::Event::GammaSize { size } => {
                gamma.controls[at].size = size;
                apply(&gamma.controls[at], gamma.kelvin);
                let _ = conn.flush();
            }
            zwlr_gamma_control_v1::Event::Failed => {
                let failed = gamma.controls.remove(at);
                let name =
                    shell.output_state.info(&failed.output).and_then(|i| i.name).unwrap_or_else(|| format!("output {}", failed.output.id().protocol_id()));
                event_loop::emit_gamma_failed(&name);
            }
            _ => {}
        }
    }
}
