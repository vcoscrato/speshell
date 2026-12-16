//! Offscreen shader compilation check (`fx-shaders`), GL renderer info (`gl`), and
//! wallpaper painting. The diagnostics feature adds animated reference scenes.

use std::path::Path;

use glow::HasContext;

use crate::themes::fx::{Frame, Theme, gpu, is_painting, item::ShaderItem};

/// The GL renderer and version the shell drew with.
pub fn renderer() -> String {
    crate::platform::gl::make_current();
    let gl = &gpu().gl;
    unsafe { format!("{} | {}", gl.get_parameter_string(glow::RENDERER), gl.get_parameter_string(glow::VERSION)) }
}

/// Builds every theme's effect shaders on this driver and reflects their uniforms.
pub fn all_shaders() -> String {
    crate::platform::gl::make_current();
    let gpu = gpu();
    let t = std::time::Instant::now();
    let mut failed = Vec::new();
    let mut built = 0;
    for (name, _) in crate::themes::fx::SHADERS.iter().filter(|s| s.0.ends_with(".frag") && !is_painting(s.0)) {
        match gpu.program(name) {
            Some(p) if !p.members.is_empty() => built += 1,
            Some(_) => failed.push(format!("{name}: no uniform block")),
            None => failed.push(name.to_string()),
        }
    }
    gpu.collect();
    format!("{built} built in {:?}; failed: {failed:?}", t.elapsed())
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
    let file = std::io::BufWriter::new(std::fs::File::create(path).map_err(|e| e.to_string())?);
    let png = image::codecs::png::PngEncoder::new_with_quality(file, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::NoFilter);
    image::ImageEncoder::write_image(png, &straight, w, h, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())
}

/// `fx-check SCENE THEME out=DIR [key=value ...]`: renders each of `theme`'s paintings to PNG.
fn paint_scene(theme: Theme, out: &Path, (w, h): (u32, u32)) -> Result<String, String> {
    crate::platform::gl::make_current();
    let prefix = format!("{}/", theme.id());
    let paintings: Vec<&str> = crate::themes::fx::SHADERS.iter().map(|s| s.0).filter(|n| n.starts_with(&prefix) && is_painting(n)).collect();
    if paintings.is_empty() {
        return Err(format!("{} has no paintings", theme.id()));
    }
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let gpu = gpu();
    let target = gpu.layer(w, h, false);
    let mut px = vec![0u8; (w as usize) * (h as usize) * 4];
    let mut written = Vec::new();
    for name in paintings {
        let mut item = ShaderItem::new(name);
        item.set_rect(0.0, 0.0, w as f32, h as f32).set("resolution", (w as f32, h as f32));
        let saved = gpu.save();
        let mut frame = Frame::new(&gpu, &target, (w as f32, h as f32), 1.0);
        frame.draw(&mut [&mut item]);
        gpu.restore(saved);
        gpu.read_rgba(&target, &mut px);
        let file = name.trim_start_matches(&prefix).trim_end_matches(".frag");
        let path = out.join(format!("{file}.png"));
        save_png(&px, w, h, &path)?;
        written.push(path.display().to_string());
    }
    drop(target);
    gpu.collect();
    Ok(written.join("\n"))
}

/// Runs `fx-check SCENE THEME out=DIR [key=value ...]`.
pub fn run(args: &str) -> String {
    if !crate::themes::effects_can_draw() {
        return "error: effects need desktop GL".into();
    }
    let mut words = args.split_whitespace();
    let (Some(scene), Some(theme_name)) = (words.next(), words.next()) else {
        return "usage: fx-check SCENE THEME out=DIR [key=value ...]".into();
    };
    let Some(theme) = Theme::named(theme_name) else {
        return format!("error: unknown theme {theme_name}");
    };
    let opts: Vec<(&str, &str)> = words.filter_map(|w| w.split_once('=')).collect();
    let get = |k: &str| opts.iter().find(|o| o.0 == k).map(|o| o.1);
    let result = (|| match scene {
        "paint" => {
            let out = Path::new(get("out").ok_or("out= is missing")?);
            let size = get("size").map_or(Some((3840, 2160)), |s| s.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))));
            let (w, h) = size.filter(|&(w, h)| w > 0 && h > 0).ok_or("size= is WIDTHxHEIGHT")?;
            paint_scene(theme, out, (w, h))
        }
        #[cfg(feature = "diagnostics")]
        _ => super::scenes::run(scene, theme, get),
        #[cfg(not(feature = "diagnostics"))]
        _ => Err(format!("scene {scene} unavailable. Build with --features diagnostics for animated scenes")),
    })();
    match result {
        Ok(log) => log,
        Err(e) => format!("error: {e}"),
    }
}
