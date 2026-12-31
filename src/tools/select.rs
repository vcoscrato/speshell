//! Picking from a still of the screens: an area, a window or a pixel. Nothing moves on while someone looks for it.

use std::{cell::RefCell, io, time::Duration};

use futures_lite::future::zip;
use image::RgbaImage;
use slint::{ComponentHandle, Image};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use super::{Tool, recorder};
use crate::core::{compositor, pictures::Pixels, windows};
use crate::platform::{self, LayerSpec, Shot, capture, with_spec};
use crate::{SelectArea, SelectWindow};

const WAIT: Duration = Duration::from_millis(300);

/// Part of a screen as it was.
pub struct Picked {
    pub output: String,
    still: Pixels,
    /// In pixels of the still: left, top, width, height.
    area: (u32, u32, u32, u32),
    /// Pixels to a point.
    density: f32,
}

impl Picked {
    fn of(output: String, still: Pixels, density: f32) -> Self {
        let area = (0, 0, still.width(), still.height());
        Self { output, still, area, density }
    }

    /// Its pixels; slow, for a thread.
    pub fn crop(&self) -> RgbaImage {
        let (x, y, w, h) = self.area;
        let rows = self.still.as_bytes().chunks_exact(self.still.width() as usize * 4).skip(y as usize).take(h as usize);
        let bytes = rows.flat_map(|row| &row[x as usize * 4..(x + w) as usize * 4]).copied().collect();
        RgbaImage::from_raw(w, h, bytes).expect("a whole area")
    }

    pub fn color(&self) -> [u8; 3] {
        let p = self.still.as_slice()[(self.area.1 * self.still.width() + self.area.0) as usize];
        [p.r, p.g, p.b]
    }

    /// What the recorder takes it by: its screen's name when it is all of it, else where it is among the screens, in points.
    pub fn source(&self) -> String {
        if self.area == (0, 0, self.still.width(), self.still.height()) {
            return self.output.clone();
        }
        let (left, top) = platform::screen_origin(Some(&self.output));
        let [x, y, w, h] = [self.area.0, self.area.1, self.area.2, self.area.3].map(|v| (v as f32 / self.density).round() as i32);
        format!("{w}x{h}+{}+{}", left + x, top + y)
    }
}

struct Open {
    shots: Vec<Shot>,
    areas: Vec<(String, [f32; 4])>,
    done: async_channel::Sender<Option<Picked>>,
}

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
    /// A window for each screen, kept hidden between uses so that it opens at once.
    static WINDOWS: RefCell<Vec<(String, SelectWindow)>> = const { RefCell::new(Vec::new()) };
}

pub fn start() {
    platform::on_outputs_changed(fit_screens);
    platform::on_closed(|closed| {
        if WINDOWS.with_borrow(|w| w.iter().any(|(_, w)| std::ptr::eq(w.window(), closed))) {
            close(None);
        }
    });
    fit_screens();
}

/// For when the screens lock.
pub fn cancel() {
    close(None);
}

/// The screen in use.
pub fn focused() -> Option<String> {
    let (focused, outputs) = (compositor::focused_output(), platform::outputs());
    if outputs.contains(&focused) { Some(focused) } else { outputs.into_iter().next() }
}

async fn shots() -> io::Result<Vec<Shot>> {
    let shots = recorder::seen(capture(WAIT)).await;
    if shots.is_empty() { Err(io::Error::other("Could not capture the screen.")) } else { Ok(shots) }
}

/// Has a window ready for each screen there is.
fn fit_screens() {
    let outputs = platform::outputs();
    let (kept, gone) = WINDOWS.take().into_iter().partition(|(output, _)| outputs.contains(output));
    WINDOWS.set(kept);
    if !Vec::is_empty(&gone) {
        close(None);
    }
    for (_, window) in gone {
        windows::remove(window.window());
        platform::release(window.window());
    }
    for output in outputs {
        if WINDOWS.with_borrow(|w| w.iter().all(|(of, _)| *of != output)) {
            let window = make(&output);
            WINDOWS.with_borrow_mut(|w| w.push((output, window)));
        }
    }
}

/// The screen in use, whole.
pub async fn screen() -> io::Result<Picked> {
    let focused = focused();
    let screens = screens().await?;
    screens.into_iter().find(|s| Some(&s.output) == focused.as_ref()).ok_or_else(|| io::Error::other("Could not capture the screen."))
}

/// Every screen, whole.
pub async fn screens() -> io::Result<Vec<Picked>> {
    let shots = shots().await?;
    let screens = shots.iter().map(|s| Picked::of(s.output.clone(), s.pixels().clone(), 1.0)).collect();
    drop(shots);
    platform::sweep();
    Ok(screens)
}

/// What someone picks for a tool, or None if they think better of it.
pub async fn pick(tool: Tool) -> io::Result<Option<Picked>> {
    if OPEN.with_borrow(Option::is_some) {
        return Ok(None);
    }
    let (shots, areas) = zip(shots(), compositor::window_areas()).await;
    let shots = shots?;
    if OPEN.with_borrow(Option::is_some) || crate::lock::engaged() {
        return Ok(None);
    }
    let (done, picked) = async_channel::bounded(1);
    let mut shown = false;
    WINDOWS.with_borrow(|windows| {
        for shot in &shots {
            let Some((_, window)) = windows.iter().find(|(of, _)| *of == shot.output) else { continue };
            crate::slint_set!(window,
                set_still => shot.image(), set_pixel => tool == Tool::Color, set_active => false,
                set_whole => tool.spec().screen_mode, set_tool => tool.spec().label.into(), set_glyph => tool.spec().icon.into(),
                set_window_under => SelectArea::default(),
            );
            let _ = window.show();
            window.invoke_focus_keys();
            shown = true;
        }
    });
    if !shown {
        return Ok(None);
    }
    OPEN.set(Some(Open { shots, areas, done }));
    Ok(picked.recv().await.ok().flatten())
}

fn make(output: &str) -> SelectWindow {
    let spec = LayerSpec {
        namespace: "speshell-select".into(),
        layer: Layer::Overlay,
        anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
        exclusive_zone: -1,
        keyboard: KeyboardInteractivity::Exclusive,
        output: Some(output.into()),
        ..Default::default()
    };
    let window = with_spec(spec, || SelectWindow::new().expect("select window"));
    let (pointed_on, picked_on) = (output.to_string(), output.to_string());
    crate::slint_set!(window,
        on_cancelled => || close(None),
        on_picked => move |area| picked(&picked_on, &area),
        on_pointed => move |x, y| pointed(&pointed_on, x, y),
    );
    windows::add(format!("select:{output}"), windows::Win::Select(window.clone_strong()));
    window
}

/// Pixels of `still` to a point of the window that shows it.
fn density(window: &SelectWindow, still: &Pixels) -> f32 {
    still.width() as f32 / window.window().size().to_logical(window.window().scale_factor()).width.max(1.0)
}

/// Shows what is under the pointer, on the one screen it is on.
fn pointed(output: &str, x: f32, y: f32) {
    WINDOWS.with_borrow(|windows| {
        windows.iter().for_each(|(of, window)| window.set_active(of == output));
        OPEN.with_borrow(|open| {
            let Some(open) = open else { return };
            let Some((_, window)) = windows.iter().find(|(of, _)| of == output) else { return };
            let Some(shot) = open.shots.iter().find(|s| s.output == output) else { return };
            if window.get_pixel() {
                let still = shot.pixels();
                let density = density(window, still);
                let at = |v: f32, most: u32| ((v * density) as u32).min(most - 1);
                let p = still.as_slice()[(at(y, still.height()) * still.width() + at(x, still.width())) as usize];
                crate::slint_set!(window, set_under => slint::Color::from_rgb_u8(p.r, p.g, p.b), set_hex => format!("#{:02x}{:02x}{:02x}", p.r, p.g, p.b).into());
            } else {
                let holds = |[l, t, wide, high]: &[f32; 4]| (*l..l + wide).contains(&x) && (*t..t + high).contains(&y);
                let area = open.areas.iter().find(|(on, area)| on == output && holds(area)).map(|(_, area)| *area);
                let [x, y, width, height] = area.unwrap_or_default();
                window.set_window_under(SelectArea { x, y, width, height });
            }
        });
    });
}

fn picked(output: &str, area: &SelectArea) {
    let found = WINDOWS.with_borrow(|windows| {
        let (_, window) = windows.iter().find(|(of, _)| of == output)?;
        let still = OPEN.with_borrow(|open| open.as_ref()?.shots.iter().find(|s| s.output == output).map(|s| s.pixels().clone()))?;
        let density = density(window, &still);
        let whole = Picked::of(output.into(), still, density);
        let (wide, high) = (whole.area.2, whole.area.3);
        let px = |v: f32, most: u32| ((v * density).round().max(0.0) as u32).min(most);
        let (x, y) = (px(area.x, wide - 1), px(area.y, high - 1));
        let (x1, y1) = (px(area.x + area.width, wide), px(area.y + area.height, high));
        // A click outside of any window is for all of the screen.
        let area = if window.get_pixel() {
            // The one the pointer is in, as `pointed` has it.
            (((area.x * density) as u32).min(wide - 1), ((area.y * density) as u32).min(high - 1), 1, 1)
        } else if x1 <= x || y1 <= y {
            whole.area
        } else {
            (x, y, x1 - x, y1 - y)
        };
        Some(Picked { area, ..whole })
    });
    close(found);
}

fn close(picked: Option<Picked>) {
    let Some(open) = OPEN.take() else { return };
    let _ = open.done.try_send(picked);
    drop(open);
    WINDOWS.with_borrow(|windows| {
        for (_, window) in windows {
            let _ = window.hide();
            window.set_still(Image::default());
        }
    });
    platform::sweep();
}
