//! The apps' icons: drawings of the site's own, among its files.
use std::path::{Path, PathBuf};

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

pub enum Decoded {
    Svg(PathBuf),
    Pixels(SharedPixelBuffer<Rgba8Pixel>),
}

impl Decoded {
    pub fn into_image(self) -> Option<Image> {
        match self {
            Self::Svg(path) => Image::load_from_svg_data(&std::fs::read(path).ok()?).ok(),
            Self::Pixels(pixels) => Some(Image::from_rgba8(pixels)),
        }
    }
}

pub fn start() {}

pub fn find(name: &str, _: u32, _: Option<&Path>) -> Option<PathBuf> {
    let path = if name.starts_with('/') { name.into() } else { Path::new("/usr/share/icons").join(format!("{name}.svg")) };
    std::fs::metadata(&path).is_ok().then_some(path)
}

pub fn pixels(image: image::RgbaImage, _: u32) -> Decoded {
    Decoded::Pixels(SharedPixelBuffer::clone_from_slice(image.as_raw(), image.width(), image.height()))
}

pub fn decode_file(path: &Path, _: u32) -> Option<Decoded> {
    Some(Decoded::Svg(path.to_path_buf()))
}

pub fn load(name: &str, size: u32, extra: Option<&Path>, max: u32) -> Option<Decoded> {
    decode_file(&find(name, size, extra)?, max)
}

pub fn decode_bytes(raw: &[u8], max: u32) -> Option<Decoded> {
    Some(pixels(image::load_from_memory(raw).ok()?.into_rgba8(), max))
}
