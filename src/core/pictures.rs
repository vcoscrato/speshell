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

/// A picture as a thread leaves it for the loop. A drawing stays a path, as Slint draws it at any size.
pub enum Decoded {
    Svg(PathBuf),
    Pixels(Pixels),
}

impl Decoded {
    pub fn into_image(self) -> Option<Image> {
        match self {
            Self::Svg(path) => Image::load_from_path(&path).ok(),
            Self::Pixels(pixels) => Some(Image::from_rgba8(pixels)),
        }
    }
}

/// A picture made to fit in `max` × `max` when it is larger.
pub fn pixels(image: image::RgbaImage, max: u32) -> Decoded {
    let image = if image.width() > max || image.height() > max { DynamicImage::ImageRgba8(image).thumbnail(max, max).to_rgba8() } else { image };
    Decoded::Pixels(Pixels::clone_from_slice(image.as_raw(), image.width(), image.height()))
}

/// The picture in a file, as `pixels` has it; slow, for a thread.
pub fn decode_file(path: &Path, max: u32) -> Option<Decoded> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz")) {
        return Some(Decoded::Svg(path.to_path_buf()));
    }
    Some(pixels(read(path)?.into_rgba8(), max))
}

/// The same of the bytes of a file.
pub fn decode_bytes(raw: &[u8], max: u32) -> Option<Decoded> {
    Some(pixels(image::load_from_memory(raw).ok()?.into_rgba8(), max))
}

/// A small picture as it is, at once.
pub fn open(path: &Path) -> Option<Image> {
    Image::load_from_path(path).ok()
}
