//! Pictures, which the browser fetches and decodes. A theme's are at the same paths on the site as in the package.
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
};

use slint::{Image, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::JsFuture;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, HtmlImageElement};

pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

thread_local! {
    static LOADED: RefCell<HashMap<String, HtmlImageElement>> = RefCell::default();
}

/// The address of the file at `path`: small, for a preview of a wallpaper, or whole.
pub fn address(path: &Path, small: bool) -> String {
    let path = path.to_string_lossy();
    let path = path.trim_start_matches('/');
    if small && !path.contains("/skies/") { path.replace(".jpg", ".small.jpg") } else { path.into() }
}

fn loaded(address: &str) -> Option<HtmlImageElement> {
    LOADED.with_borrow(|l| l.get(address).cloned())
}

pub async fn load(address: String) -> Option<HtmlImageElement> {
    if let Some(there) = loaded(&address) {
        return Some(there);
    }
    let picture = HtmlImageElement::new().ok()?;
    picture.set_decoding("async");
    picture.set_src(&address);
    JsFuture::from(picture.decode()).await.ok()?;
    LOADED.with_borrow_mut(|l| l.insert(address, picture.clone()));
    Some(picture)
}

/// Waits for pictures.
pub async fn bring(paths: impl IntoIterator<Item = PathBuf>) {
    let files: Vec<_> = paths.into_iter().map(|path| load(address(&path, false))).collect();
    crate::core::all(files).await;
}

/// The widest a small one is, as build.py makes them.
const SMALL: u32 = 800;

/// A picture covering `w` × `h`.
pub async fn cover(path: PathBuf, w: u32, h: u32) -> Option<Pixels> {
    if loaded(&address(&path, false)).is_none() {
        load(address(&path, w <= SMALL)).await;
    }
    Some(Pixels::clone_from_slice(&decode_cover(&path, w, h)?, w, h))
}

/// A whole picture among the computer's files, made to fit in `w` × `h`.
pub async fn within(path: PathBuf, w: u32, h: u32) -> Option<Pixels> {
    let small = image::load_from_memory(&std::fs::read(path).ok()?).ok()?.thumbnail(w, h).into_rgba8();
    Some(Pixels::clone_from_slice(small.as_raw(), small.width(), small.height()))
}

/// A picture's rows, covering `w` × `h` about its middle.
fn rows(picture: &HtmlImageElement, w: u32, h: u32) -> Option<Vec<u8>> {
    let canvas: HtmlCanvasElement = web_sys::window()?.document()?.create_element("canvas").ok()?.unchecked_into();
    canvas.set_width(w);
    canvas.set_height(h);
    let context: CanvasRenderingContext2d = canvas.get_context("2d").ok()??.unchecked_into();
    let (iw, ih) = (f64::from(picture.natural_width()), f64::from(picture.natural_height()));
    let (w, h) = (f64::from(w), f64::from(h));
    let scale = (w / iw).max(h / ih);
    let (dw, dh) = (iw * scale, ih * scale);
    js_sys::Reflect::set(&context, &"imageSmoothingQuality".into(), &JsValue::from_str("high")).ok()?;
    context.draw_image_with_html_image_element_and_dw_and_dh(picture, (w - dw) / 2.0, (h - dh) / 2.0, dw, dh).ok()?;
    Some(context.get_image_data(0.0, 0.0, w, h).ok()?.data().0)
}

/// The same of a file, from what was brought, whole or small.
pub fn decode_cover(path: &Path, w: u32, h: u32) -> Option<Vec<u8>> {
    rows(&loaded(&address(path, false)).or_else(|| loaded(&address(path, true)))?, w, h)
}

pub enum Decoded {
    Svg(PathBuf),
    Pixels(Pixels),
}

impl Decoded {
    pub fn into_image(self) -> Option<Image> {
        match self {
            Self::Svg(path) => Image::load_from_svg_data(&std::fs::read(path).ok()?).ok(),
            Self::Pixels(pixels) => Some(Image::from_rgba8(pixels)),
        }
    }
}

pub fn pixels(image: image::RgbaImage, _: u32) -> Decoded {
    Decoded::Pixels(Pixels::clone_from_slice(image.as_raw(), image.width(), image.height()))
}

pub fn decode_file(path: &Path, _: u32) -> Option<Decoded> {
    Some(Decoded::Svg(path.to_path_buf()))
}

pub fn decode_bytes(raw: &[u8], max: u32) -> Option<Decoded> {
    Some(pixels(image::load_from_memory(raw).ok()?.into_rgba8(), max))
}

/// A picture that was brought.
pub fn open(path: &Path) -> Option<Image> {
    let there = loaded(&address(path, false))?;
    let (w, h) = (there.natural_width(), there.natural_height());
    let rows: Vec<u8> = rows(&there, w, h)?.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    Some(Image::from_rgb8(SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(&rows, w, h)))
}
