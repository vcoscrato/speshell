//! Pictures from files, decoded off the shell's loop.
use std::path::{Path, PathBuf};

use image::{DynamicImage, imageops::FilterType};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

/// The picture in a file, whatever the file is called; slow, for a thread.
fn read(path: &Path) -> Option<DynamicImage> {
    image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()
}

/// A picture scaled to cover `w` × `h` and cropped to it about its middle, as RGBA rows; slow, for a thread.
pub fn decode_cover(path: &Path, w: u32, h: u32) -> Option<Vec<u8>> {
    if w == 0 || h == 0 {
        return None;
    }
    let Some(image) = read(path) else {
        eprintln!("speshell: can't read the picture {}", path.display());
        return None;
    };
    let (iw, ih) = (image.width(), image.height());
    if iw == 0 || ih == 0 {
        return None;
    }
    if (iw, ih) == (w, h) {
        return Some(image.into_rgba8().into_raw());
    }
    let scale = (w as f32 / iw as f32).max(h as f32 / ih as f32);
    let (cw, ch) = (((w as f32 / scale).round() as u32).clamp(1, iw), ((h as f32 / scale).round() as u32).clamp(1, ih));
    let cropped = if (cw, ch) == (iw, ih) { image } else { image.crop_imm((iw - cw) / 2, (ih - ch) / 2, cw, ch) };
    Some(cropped.resize_exact(w, h, FilterType::Triangle).into_rgba8().into_raw())
}

/// A picture covering `w` × `h`.
pub async fn cover(path: PathBuf, w: u32, h: u32) -> Option<Pixels> {
    blocking::unblock(move || Some(Pixels::clone_from_slice(&decode_cover(&path, w, h)?, w, h))).await
}

/// A whole picture, made to fit in `w` × `h`.
pub async fn within(path: PathBuf, w: u32, h: u32) -> Option<Pixels> {
    blocking::unblock(move || {
        let small = read(&path)?.thumbnail(w, h).into_rgba8();
        Some(Pixels::clone_from_slice(small.as_raw(), small.width(), small.height()))
    })
    .await
}

/// A small picture as it is, at once.
pub fn open(path: &Path) -> Option<Image> {
    Image::load_from_path(path).ok()
}
