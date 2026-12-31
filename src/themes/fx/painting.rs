//! Renders the themes' wallpapers, and the skies their panels show, from the shaders in the source tree.

use std::{
    fs,
    path::{Path, PathBuf},
};

use glow::HasContext;
use image::{RgbaImage, imageops};

use crate::themes::fx::{Theme, gpu};

/// The sizes of the pictures over the weather, the clock and the launcher's search.
const WEATHER: (u32, u32) = (880, 492);
const CLOCK: (u32, u32) = (924, 573);
const LAUNCHER: (u32, u32) = (1280, 320);

/// `fx-check paint THEME out=DIR [size=WxH]`: renders `theme`'s wallpapers to PNG, each in its
/// version's folder, and in skies/ the pictures its panels show. Names what it wrote, from DIR.
pub(super) fn run<'a>(theme: Theme, get: impl Fn(&str) -> Option<&'a str>) -> Result<String, String> {
    let out = Path::new(get("out").ok_or("out= is missing")?);
    let size = get("size").map_or(Some((3840, 2160)), |s| s.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))));
    let (w, h): (u32, u32) = size.filter(|&(w, h)| w > 0 && h > 0).ok_or("size= is WIDTHxHEIGHT")?;
    crate::platform::gl::make_current();
    let mut written = Vec::new();
    let mut save = |name: String, px: &[u8], (w, h): (u32, u32)| {
        let path = out.join(&name).with_extension("png");
        fs::create_dir_all(path.parent().unwrap_or(out)).map_err(|e| e.to_string())?;
        written.push(name);
        save_png(px, w, h, &path)
    };
    for painting in theme.paintings() {
        let version = if painting.version == "light" { vec!["LIGHT"] } else { Vec::new() };
        let (folder, suffix) =
            if painting.version.is_empty() { (String::new(), String::new()) } else { (format!("{}/", painting.version), format!("-{}", painting.version)) };
        let whole = RgbaImage::from_raw(w, h, paint(theme, painting.name, &version, (w, h))?).ok_or("the painting came out short")?;
        save(format!("{folder}{}", painting.name), &whole, (w, h))?;
        let across = |px: u32| px * w / 1920;
        let (x, y, wide) = painting.weather;
        let part = imageops::crop_imm(&whole, across(x), across(y), across(wide), across(wide * WEATHER.1 / WEATHER.0)).to_image();
        let part = imageops::resize(&part, WEATHER.0, WEATHER.1, imageops::FilterType::Lanczos3);
        save(format!("skies/weather{suffix}"), &part, WEATHER)?;
        save(format!("skies/clock{suffix}"), &paint(theme, "sky", &version, CLOCK)?, CLOCK)?;
        save(format!("skies/launcher{suffix}"), &paint(theme, "sky", &[&version[..], &["LAUNCHER"]].concat(), LAUNCHER)?, LAUNCHER)?;
    }
    Ok(written.join(" "))
}

/// Draws a theme's painting, or its `sky`, with these names defined, as RGBA8 rows.
fn paint(theme: Theme, name: &str, defined: &[&str], (w, h): (u32, u32)) -> Result<Vec<u8>, String> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/themes");
    let (shared, own) = (source.join("fx/shaders"), source.join(theme.id()).join("shaders"));
    let between = if name == "sky" { shared.join("sky.glsl") } else { own.join("scenery.glsl") };
    let last = shared.join("painting.glsl");
    let mut files = vec![shared.join("common.glsl"), shared.join("landscape.glsl"), between, own.join(name).with_extension("frag"), last.clone()];
    // A theme with one painting has nothing to share.
    files.retain(|file| file.exists());
    let text = |stage: &str, files: &[PathBuf]| {
        let defines: String = defined.iter().chain([&stage]).map(|name| format!("#define {name}\n")).collect();
        files.iter().enumerate().try_fold(format!("#version 440\n{defines}"), |text, (i, file)| {
            let part = fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
            Ok::<_, String>(format!("{text}#line 1 {i}\n{part}\n"))
        })
    };
    let gpu = gpu();
    let program = gpu.link(&text("VERTEX", &[last])?, &text("FRAGMENT", &files)?).map_err(|e| format!("{files:?}: {e}"))?;
    let target = gpu.layer(w, h, false);
    let saved = gpu.save();
    target.surface().bind(&gpu.gl);
    unsafe {
        for state in [glow::BLEND, glow::CULL_FACE, glow::SCISSOR_TEST, glow::STENCIL_TEST, glow::DEPTH_TEST] {
            gpu.gl.disable(state);
        }
        gpu.gl.use_program(Some(program));
        gpu.gl.uniform_2_f32(Some(&glow::NativeUniformLocation(0)), w as f32, h as f32);
        gpu.gl.bind_vertex_array(Some(gpu.vertices));
        gpu.gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        gpu.gl.delete_program(program);
    }
    gpu.restore(saved);
    let mut px = vec![0u8; (w as usize) * (h as usize) * 4];
    gpu.read_rgba(&target, &mut px);
    drop(target);
    gpu.collect();
    Ok(px)
}

pub(super) fn save_png(px: &[u8], w: u32, h: u32, path: &Path) -> Result<(), String> {
    let mut straight = px.to_vec();
    for p in straight.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for v in &mut p[..3] {
                *v = ((*v as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    let file = std::io::BufWriter::new(fs::File::create(path).map_err(|e| e.to_string())?);
    let png = image::codecs::png::PngEncoder::new_with_quality(file, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::NoFilter);
    image::ImageEncoder::write_image(png, &straight, w, h, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())
}
