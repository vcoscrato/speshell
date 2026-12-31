//! Drawing on a screenshot: a pen, arrows, boxes, ellipses and bars that hide.

use std::{cell::RefCell, fmt::Write, io, path::PathBuf, rc::Rc};

use image::RgbaImage;
use slint::{Color, ComponentHandle, Image, Model, ModelRc, SharedPixelBuffer, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use super::capture::png;
use crate::core::{compositor, files, windows};
use crate::platform::{self, LayerSpec, with_spec};
use crate::{AnnotateWindow, Mark, MarkKind, clipboard, notifications};

thread_local! {
    static OPEN: RefCell<Option<AnnotateWindow>> = const { RefCell::new(None) };
}

/// The outline of a mark, in the picture's pixels.
fn outline(kind: MarkKind, thickness: f32, [x, y, to_x, to_y]: [f32; 4]) -> String {
    match kind {
        MarkKind::Pen => format!("M{x:.1} {y:.1}L{to_x:.1} {to_y:.1}"),
        MarkKind::Box | MarkKind::Hide => format!("M{x:.1} {y:.1}H{to_x:.1}V{to_y:.1}H{x:.1}Z"),
        MarkKind::Ellipse => {
            let (rx, ry, middle) = ((to_x - x).abs() / 2.0, (to_y - y).abs() / 2.0, (y + to_y) / 2.0);
            format!("M{x:.1} {middle:.1}A{rx:.1} {ry:.1} 0 0 1 {to_x:.1} {middle:.1}A{rx:.1} {ry:.1} 0 0 1 {x:.1} {middle:.1}Z")
        }
        MarkKind::Arrow => {
            let (angle, length) = ((to_y - y).atan2(to_x - x), (to_x - x).hypot(to_y - y));
            let head = (thickness * 4.5).min(length * 0.6);
            let [(ax, ay), (bx, by)] = [2.55, -2.55].map(|turn: f32| (to_x + head * (angle + turn).cos(), to_y + head * (angle + turn).sin()));
            format!("M{x:.1} {y:.1}L{to_x:.1} {to_y:.1}M{ax:.1} {ay:.1}L{to_x:.1} {to_y:.1}L{bx:.1} {by:.1}")
        }
    }
}

/// The picture with its marks.
fn flatten(picture: &RgbaImage, marks: &[Mark], thickness: f32) -> io::Result<RgbaImage> {
    let (w, h) = picture.dimensions();
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" fill="none" stroke-width="{thickness}" stroke-linecap="round" stroke-linejoin="round">"#
    );
    for Mark { commands, ink, filled } in marks {
        let part = if *filled { "fill" } else { "stroke" };
        let _ = write!(svg, r##"<path {part}="#{:02x}{:02x}{:02x}" d="{commands}"/>"##, ink.red(), ink.green(), ink.blue());
    }
    svg.push_str("</svg>");
    let drawn = Image::load_from_svg_data(svg.as_bytes()).ok().and_then(|i| i.to_rgba8()).ok_or_else(|| io::Error::other("Could not draw the marks."))?;
    let drawn = RgbaImage::from_raw(drawn.width(), drawn.height(), drawn.as_bytes().to_vec()).expect("a whole picture");
    let mut flat = picture.clone();
    image::imageops::overlay(&mut flat, &drawn, 0, 0);
    Ok(flat)
}

pub fn start() {
    platform::on_closed(|closed| {
        if OPEN.with_borrow(|w| w.as_ref().is_some_and(|w| std::ptr::eq(w.window(), closed))) {
            close();
        }
    });
}

pub async fn open(path: PathBuf) -> io::Result<()> {
    if OPEN.with_borrow(Option::is_some) {
        return Ok(());
    }
    let from = path.clone();
    let picture = blocking::unblock(move || image::open(from).map(image::DynamicImage::into_rgba8)).await.map_err(io::Error::other)?;
    if OPEN.with_borrow(Option::is_some) {
        return Ok(());
    }
    let output = compositor::focused_output();
    let density = platform::scale_of(&output) as f32;
    let spec = LayerSpec {
        namespace: "speshell-annotate".into(),
        layer: Layer::Overlay,
        anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
        exclusive_zone: -1,
        keyboard: KeyboardInteractivity::Exclusive,
        output: (!output.is_empty()).then_some(output),
        ..Default::default()
    };
    let window = with_spec(spec, || AnnotateWindow::new().expect("annotate window"));
    let marks = Rc::new(VecModel::<Mark>::default());
    let (w, h) = picture.dimensions();
    let still = Image::from_rgba8(SharedPixelBuffer::clone_from_slice(picture.as_raw(), w, h));
    let thickness = 4.0 * density;
    let (weak, undone, lifted, done) = (window.as_weak(), marks.clone(), marks.clone(), marks.clone());
    let on = window.as_weak();
    crate::slint_set!(window,
        set_picture => still, set_density => density, set_thickness => thickness, set_marks => ModelRc::from(marks),
        on_cancelled => close,
        on_undo => move || { undone.row_count().checked_sub(1).map(|last| undone.remove(last)); },
        on_drawn => move |kind, ink, x, y, to_x, to_y, even| {
            let Some(w) = weak.upgrade() else { return };
            let live = w.get_live();
            let (wide, high) = (to_x - x, to_y - y);
            let side = wide.abs().max(high.abs());
            let even = even && matches!(kind, MarkKind::Box | MarkKind::Ellipse | MarkKind::Hide);
            let (to_x, to_y) = if even { (x + side.copysign(wide), y + side.copysign(high)) } else { (to_x, to_y) };
            // A pen goes on from where it was.
            let commands = if kind == MarkKind::Pen && !live.commands.is_empty() {
                format!("{}L{to_x:.1} {to_y:.1}", live.commands)
            } else {
                outline(kind, thickness, [x, y, to_x, to_y])
            };
            let filled = kind == MarkKind::Hide;
            w.set_live(Mark { commands: commands.into(), ink: if filled { Color::from_rgb_u8(20, 20, 20) } else { ink }, filled });
        },
        on_lifted => move || {
            let Some(w) = on.upgrade() else { return };
            let live = w.get_live();
            if !live.commands.is_empty() {
                lifted.push(live);
                w.set_live(Mark::default());
            }
        },
        on_done => move || {
            close();
            let marks: Vec<Mark> = done.iter().collect();
            if marks.is_empty() {
                return;
            }
            let saved = flatten(&picture, &marks, thickness).and_then(|flat| png(&flat)).and_then(|png| files::write_atomic(&path, &png).map(|()| png));
            match saved {
                Ok(png) => {
                    clipboard::copy_image(&png);
                    notifications::toast("Screenshot copied", "With what you drew on it.", &[], None);
                }
                Err(e) => { notifications::toast("Screenshot not saved", &e.to_string(), &[], None); }
            }
        },
    );
    windows::add("annotate".to_string(), windows::Win::Annotate(window.clone_strong()));
    let _ = window.show();
    window.invoke_focus_keys();
    OPEN.set(Some(window));
    Ok(())
}

fn close() {
    if let Some(window) = OPEN.take() {
        let _ = window.hide();
        windows::remove(window.window());
        platform::release(window.window());
    }
}
