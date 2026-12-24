//! Offscreen shader compilation check (`fx-shaders`), GL renderer info (`gl`), and, with the
//! paint feature, wallpaper painting. The diagnostics feature adds animated reference scenes.

use glow::HasContext;

use crate::themes::fx::{Theme, gpu};

/// The GL renderer and version the shell drew with.
pub fn renderer() -> String {
    crate::platform::gl::make_current();
    let gl = &gpu().gl;
    unsafe { format!("{} | {}", gl.get_parameter_string(glow::RENDERER), gl.get_parameter_string(glow::VERSION)) }
}

/// Builds every theme's effect shaders on this driver.
pub fn all_shaders() -> String {
    crate::platform::gl::make_current();
    let (gpu, start) = (gpu(), std::time::Instant::now());
    let shaders: std::collections::BTreeMap<&str, _> = Theme::ALL.iter().flat_map(|t| t.shaders()).map(|s| (s.name, gpu.program(s).is_some())).collect();
    let failed: Vec<&str> = shaders.iter().filter(|s| !s.1).map(|s| *s.0).collect();
    gpu.collect();
    format!("{} built in {:?}; failed: {failed:?}", shaders.len() - failed.len(), start.elapsed())
}

#[cfg(feature = "paint")]
pub(super) fn save_png(px: &[u8], w: u32, h: u32, path: &std::path::Path) -> Result<(), String> {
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

/// Draws a painting's shader, with these names defined, as RGBA8 rows.
#[cfg(feature = "paint")]
fn paint(shader: &str, defined: &[&str], (w, h): (u32, u32)) -> Result<Vec<u8>, String> {
    let defines: String = defined.iter().map(|name| format!("#define {name}\n")).collect();
    let text = shader
        .replacen("#version 440\n", &format!("#version 440\n{defines}"), 1)
        .replace("#include \"../../fx/shaders/common.glsl\"", include_str!("shaders/common.glsl"))
        .replace("#include \"../../fx/shaders/landscape.glsl\"", include_str!("shaders/landscape.glsl"))
        .replace("#include \"../../fx/shaders/sky.glsl\"", include_str!("shaders/sky.glsl"));
    let gpu = gpu();
    let program = gpu.link(include_str!("shaders/painting.vert"), &text)?;
    let target = gpu.layer(w, h, false);
    // The paintings' block: a matrix and an opacity from their Qt days, then the size.
    let mut block = [0.0f32; 20];
    (block[16], block[18], block[19]) = (1.0, w as f32, h as f32);
    let saved = gpu.save();
    target.surface().bind(&gpu.gl);
    gpu.send(glow::UNIFORM_BUFFER, 0, &block.map(f32::to_bits));
    unsafe {
        for state in [glow::BLEND, glow::CULL_FACE, glow::SCISSOR_TEST, glow::STENCIL_TEST, glow::DEPTH_TEST] {
            gpu.gl.disable(state);
        }
        gpu.gl.use_program(Some(program));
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

/// `fx-check paint THEME out=DIR [size=WxH]`: renders `theme`'s wallpapers to PNG, each in its
/// version's folder, and in skies/ the pictures its panels show. Names what it wrote, from DIR.
#[cfg(feature = "paint")]
fn paint_scene<'a>(theme: Theme, get: impl Fn(&str) -> Option<&'a str>) -> Result<String, String> {
    use image::{RgbaImage, imageops};
    const WEATHER: (u32, u32) = (880, 492);

    let out = std::path::Path::new(get("out").ok_or("out= is missing")?);
    let size = get("size").map_or(Some((3840, 2160)), |s| s.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))));
    let (w, h): (u32, u32) = size.filter(|&(w, h)| w > 0 && h > 0).ok_or("size= is WIDTHxHEIGHT")?;
    crate::platform::gl::make_current();
    let mut written = Vec::new();
    let mut save = |name: String, px: &[u8], (w, h): (u32, u32)| {
        let path = out.join(&name).with_extension("png");
        std::fs::create_dir_all(path.parent().unwrap_or(out)).map_err(|e| e.to_string())?;
        written.push(name);
        save_png(px, w, h, &path)
    };
    for painting in theme.paintings() {
        let (folder, suffix) =
            if painting.version.is_empty() { (String::new(), String::new()) } else { (format!("{}/", painting.version), format!("-{}", painting.version)) };
        let whole = RgbaImage::from_raw(w, h, paint(painting.shader, &[], (w, h))?).ok_or("the painting came out short")?;
        save(format!("{folder}{}", painting.name), &whole, (w, h))?;
        let across = |px: u32| px * w / 1920;
        let (x, y, wide) = painting.weather;
        let part = imageops::crop_imm(&whole, across(x), across(y), across(wide), across(wide * WEATHER.1 / WEATHER.0)).to_image();
        let part = imageops::resize(&part, WEATHER.0, WEATHER.1, imageops::FilterType::Lanczos3);
        save(format!("skies/weather{suffix}"), &part, WEATHER)?;
        let light: &[&str] = if painting.version == "light" { &["LIGHT"] } else { &[] };
        save(format!("skies/clock{suffix}"), &paint(theme.sky(), light, (924, 573))?, (924, 573))?;
        save(format!("skies/launcher{suffix}"), &paint(theme.sky(), &[light, &["LAUNCHER"]].concat(), (1280, 320))?, (1280, 320))?;
    }
    Ok(written.join(" "))
}

#[cfg(not(feature = "paint"))]
fn paint_scene<'a>(_: Theme, _: impl Fn(&str) -> Option<&'a str>) -> Result<String, String> {
    Err("built without the `paint` feature; rebuild with `--features paint`".into())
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
    let result = match scene {
        "paint" => paint_scene(theme, get),
        #[cfg(feature = "diagnostics")]
        _ => super::scenes::run(scene, theme, get),
        #[cfg(not(feature = "diagnostics"))]
        _ => Err(format!("scene {scene} unavailable. Build with --features diagnostics for animated scenes")),
    };
    match result {
        Ok(log) => log,
        Err(e) => format!("error: {e}"),
    }
}
