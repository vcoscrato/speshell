//! Fidelity checks: the scenes Speshell's Quickshell previews rendered (preview/scenes, in
//! the history), rebuilt on GL frame for frame, so the effects keep drawing what they drew
//! there. Each steps its effects by the harness's virtual 1/60 s and writes the frames the
//! harness captured (frame k at k/30 s) as PNGs named as its BMPs. And the paintings, which
//! `just paint` turns into the themes' wallpapers. Drawn offscreen.
use std::path::Path;

use glow::HasContext;

use crate::themes::air;
use crate::themes::christmas::{self, Picks};
use crate::themes::cosmos;
use crate::themes::earth;
use crate::themes::fire;
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::item::ShaderItem;
use crate::themes::fx::knob::KnobEffect;
use crate::themes::fx::palette::{Color, Palette};
use crate::themes::fx::{Effect, Frame, InteractionEffect, LauncherEffect, Rect, Texture, Theme, gpu};
use crate::themes::relampago;
use crate::themes::sugar;
use crate::themes::water;

/// Draws `effect` over `base` (premultiplied RGBA8 rows the size of `target`), blending
/// on the GPU as Qt blends into the scene it grabs, and reads the result back.
fn draw_over(target: &Texture, base: &[u8], effect: &mut dyn Effect) -> Vec<u8> {
    let gpu = gpu();
    gpu.write_texture(target, base);
    let saved = gpu.save();
    // The GPU's time for the effect's draws alone, for the log (desktop GL's timer query).
    let query = crate::platform::gl::desktop().then(|| unsafe { gpu.gl.create_query() }.ok()).flatten();
    if let Some(q) = query {
        unsafe { gpu.gl.begin_query(glow::TIME_ELAPSED, q) };
    }
    let mut frame = Frame::new(&gpu, target, (target.width as f32, target.height as f32), 1.0);
    frame.cleared = true;
    effect.render(&mut frame);
    frame.draw(&mut []);
    if query.is_some() {
        unsafe { gpu.gl.end_query(glow::TIME_ELAPSED) };
    }
    let mut px = vec![0u8; (target.width * target.height * 4) as usize];
    unsafe {
        gpu.gl.bind_framebuffer(glow::FRAMEBUFFER, target.fbo);
        gpu.gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
        gpu.gl.read_pixels(0, 0, target.width as i32, target.height as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px)));
    }
    GPU_TIME.set(query.map(|q| unsafe {
        let ns = gpu.gl.get_query_parameter_u32(q, glow::QUERY_RESULT);
        gpu.gl.delete_query(q);
        std::time::Duration::from_nanos(ns as u64)
    }));
    gpu.restore(saved);
    px
}

thread_local! {
    /// The GPU's time for the last `draw_over`'s effect.
    static GPU_TIME: std::cell::Cell<Option<std::time::Duration>> = const { std::cell::Cell::new(None) };
}

/// Nothing drawn: the base as it is.
struct Nothing;

impl Effect for Nothing {
    fn advance(&mut self, _dt: f64) {}
    fn render(&mut self, _frame: &mut Frame) {}
    fn animating(&self) -> bool {
        false
    }
}

/// Effects drawn in order, as siblings in a scene.
struct Siblings<'a>(Vec<&'a mut dyn Effect>);

impl Effect for Siblings<'_> {
    fn advance(&mut self, dt: f64) {
        self.0.iter_mut().for_each(|e| e.advance(dt));
    }
    fn render(&mut self, frame: &mut Frame) {
        self.0.iter_mut().for_each(|e| e.render(frame));
    }
    fn animating(&self) -> bool {
        true
    }
}

/// `src` (premultiplied RGBA8, `sw` px wide) over `dst` (`dw` px wide) at `x`, `y`,
/// rounded as the GPU rounds a blend into an RGBA8 target.
fn over_at(dst: &mut [u8], dw: u32, src: &[u8], sw: u32, x: u32, y: u32) {
    for (row, line) in src.chunks_exact((sw * 4) as usize).enumerate() {
        let start = (((y + row as u32) * dw + x) * 4) as usize;
        for (d, s) in dst[start..start + line.len()].as_chunks_mut::<4>().0.iter_mut().zip(line.as_chunks::<4>().0) {
            let keep = 1.0 - s[3] as f32 / 255.0;
            for k in 0..4 {
                d[k] = (s[k] as f32 + d[k] as f32 * keep).round().min(255.0) as u8;
            }
        }
    }
}

/// A rectangle of one color (Rectangle) over all of `dst`, rounded as the GPU blends.
fn fill_over(dst: &mut [u8], c: [f32; 4]) {
    for d in dst.as_chunks_mut::<4>().0 {
        for k in 0..4 {
            d[k] = ((c[k] + d[k] as f32 / 255.0 * (1.0 - c[3])) * 255.0).round().min(255.0) as u8;
        }
    }
}

fn premul(c: Color) -> [u8; 4] {
    c.premultiplied().map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// A PNG as premultiplied RGBA8 rows.
fn load(path: &Path) -> Result<(Vec<u8>, u32, u32), String> {
    let img = image::open(path).map_err(|e| format!("{}: {e}", path.display()))?.into_rgba8();
    let (w, h) = img.dimensions();
    let mut px = img.into_raw();
    for p in px.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        for v in &mut p[..3] {
            *v = ((*v as u32 * a + 127) / 255) as u8;
        }
    }
    Ok((px, w, h))
}

fn save(px: &[u8], w: u32, h: u32, path: &Path) -> Result<(), String> {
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
        // Its own vertex shader (Boulders.rock.frag draws with Boulders.vert), or Qt's.
        let own = name.replace(".frag", ".vert");
        let (theme, file) = name.split_once('/').unwrap_or(("", name));
        let base = format!("{theme}/{}.vert", file.split('.').next().unwrap_or(file));
        let vert = [own.as_str(), base.as_str()].into_iter().find(|v| crate::themes::fx::shader_source(v).is_some()).unwrap_or("qt.vert");
        // The pairing is the QML's; a name match is only a guess, so Qt's is the fallback.
        match gpu.program(name, vert).or_else(|| gpu.program(name, "qt.vert")) {
            Some(p) if !p.members.is_empty() => built += 1,
            Some(_) => failed.push(format!("{name}: no uniform block")),
            None => failed.push(name.to_string()),
        }
    }
    format!("{built} built in {:?}; failed: {failed:?}", t.elapsed())
}

/// A theme's painting: its shaders named in lowercase ("air/cloud-sea.frag"), its effects'
/// in PascalCase.
fn is_painting(name: &str) -> bool {
    name.split_once('/').is_some_and(|(_, file)| file.starts_with(|c: char| c.is_ascii_lowercase()) && file.ends_with(".frag"))
}

/// One painting, filling the frame.
struct Painting(ShaderItem);

impl Effect for Painting {
    fn advance(&mut self, _dt: f64) {}
    fn render(&mut self, frame: &mut Frame) {
        frame.draw(&mut [&mut self.0]);
    }
    fn animating(&self) -> bool {
        false
    }
}

/// `fx-check paint THEME out=DIR [size=WxH]`: each of the theme's paintings, whole, at
/// 3840 × 2160 or `size`, into DIR/<painting>.png, for `just paint` to make its wallpaper.
pub fn paint_scene(theme: Theme, out: &Path, (w, h): (u32, u32)) -> Result<String, String> {
    crate::platform::gl::make_current();
    let prefix = format!("{}/", theme.id());
    let paintings: Vec<&str> = crate::themes::fx::SHADERS.iter().map(|s| s.0).filter(|n| n.starts_with(&prefix) && is_painting(n)).collect();
    if paintings.is_empty() {
        return Err(format!("{} has no paintings", theme.id()));
    }
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let target = gpu().layer(w, h, false);
    let base = vec![0; (w * h * 4) as usize];
    let mut written = Vec::new();
    for name in paintings {
        let mut item = ShaderItem::new(name);
        item.set_rect(0.0, 0.0, w as f32, h as f32).set("resolution", (w as f32, h as f32));
        let px = draw_over(&target, &base, &mut Painting(item));
        let file = name.trim_start_matches(&prefix).trim_end_matches(".frag");
        let path = out.join(format!("{file}.png"));
        save(&px, w, h, &path)?;
        written.push(path.display().to_string());
    }
    Ok(written.join("\n"))
}

/// The time an EffectClock ticked by at the harness's frame `n` (previewTime n/60), its
/// first tick at frame `first`: a step first, then the time since the last.
fn tick(n: u32, first: u32) -> f64 {
    if n == first { 1.0 / 60.0 } else { n as f64 / 60.0 - (n - 1) as f64 / 60.0 }
}

/// The frame numbers the harness gives `times` (s): k at k/30 s.
fn frames(times: &[f32]) -> Vec<u32> {
    times.iter().map(|t| (t * 30.0).round() as u32).collect()
}

/// `fx-check clock THEME OUT`: ClockScene.qml, the theme's faces (196 and 400 px) over its
/// backdrop on its base color in a 708 × 448 item, ticking from 10:09:30 and still from
/// 3 s, at 0.5, 1.5, 2 and 3.5 s. The frames are that item alone (the scene's 16, 16).
pub fn clock_scene(theme: Theme, palette: &Palette, out: &Path) -> Result<String, String> {
    crate::platform::gl::make_current();
    let (w, h) = (708, 448);
    let target = gpu().layer(w, h, false);
    let mut base = premul(palette.bg).repeat((w * h) as usize);
    base = draw_over(&target, &base, &mut theme.backdrop(palette, w as f32, 1050.0));
    let mut faces = [theme.clock_face(palette, 24.0, 24.0, 196.0), theme.clock_face(palette, 284.0, 24.0, 400.0)];
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let wanted = frames(&[0.5, 1.5, 2.0, 3.5]);
    let mut written = Vec::new();
    for n in 1..=wanted.iter().max().unwrap() * 2 {
        let t = n as f32 / 60.0;
        let time = 10 * 3600 + 9 * 60 + 30 + t.floor() as i32;
        for f in faces.iter_mut() {
            f.set_time(time / 3600 % 24, time / 60 % 60, time % 60);
            f.set_running(t < 3.0);
            f.advance(tick(n, 1));
        }
        if n % 2 == 1 || !wanted.contains(&(n / 2)) {
            continue;
        }
        let [a, b] = &mut faces;
        let px = draw_over(&target, &base, &mut Siblings(vec![a, b]));
        let path = out.join(format!("{:04}.png", n / 2));
        save(&px, w, h, &path)?;
        written.push(path.display().to_string());
    }
    Ok(written.join("\n"))
}

/// LauncherScene.qml's panel: MockLauncher's place, size, and radius.
const MOCK_PANEL: Rect = Rect::new(690.0, 330.0, 540.0, 330.0);
const MOCK_RADIUS: f32 = 16.0;

/// What LauncherScene.qml draws besides the transition: the wallpaper (`wall`, the
/// scene's last frame), the dim, and MockLauncher grabbed alone (`panel`). The dim fades
/// in Qt's own (real) time once the launcher closes, so `dims` gives its alpha at the
/// frames after that, as measured from Qt's frames.
pub struct LauncherInputs<'a> {
    pub out: &'a Path,
    pub wall: &'a Path,
    pub panel: &'a Path,
    pub dims: Vec<(u32, f32)>,
    pub times: Vec<f32>,
    /// When it closes (s), as the scene's CLOSE_AT: 2.2 by default.
    pub close: f64,
}

/// LauncherScene.qml: the wallpaper, dimmed by black at 0.3 while open, the mock panel,
/// and `transition` over them, opened at 0 and closed at `inputs.close`. `closing` sets what
/// the transition picked at random as it closed in Qt's run. `on_step` runs after `advance` on
/// every virtual frame `n` (with `capture` true when `draw_over` will run on this frame),
/// so stateful GPU feedback passes like Fire's flames stay in lockstep with Qt's preview.
pub fn launcher_scene<T: LauncherEffect>(
    transition: T,
    closing: impl FnOnce(&mut T),
    mut on_step: impl FnMut(&mut T, &Texture, u32, bool),
    inputs: &LauncherInputs,
) -> Result<String, String> {
    crate::platform::gl::make_current();
    let (wall, w, h) = load(inputs.wall)?;
    let (panel, pw, ph) = load(inputs.panel)?;
    let target = gpu().layer(w, h, false);
    let mut transition = Some(transition);
    let mut closing = Some(closing);
    if let Some(t) = &mut transition {
        t.set_panel_image(&panel, pw, ph);
        t.set_active(true);
    }
    std::fs::create_dir_all(inputs.out).map_err(|e| e.to_string())?;
    let wanted = frames(&inputs.times);
    let mut log = Vec::new();
    for n in 1..=wanted.iter().max().copied().unwrap_or(0) * 2 {
        let opened = (n as f64 / 60.0) < inputs.close;
        if let Some(t) = &mut transition {
            t.set_active(opened);
            if !opened && let Some(c) = closing.take() {
                c(t);
            }
            t.advance(tick(n, 1));
            if t.closing_finished() {
                log.push(format!("closingFinished at {:.2}", n as f64 / 60.0));
                transition = None;
            }
        }
        let capture = n % 2 == 0 && wanted.contains(&(n / 2));
        if let Some(t) = &mut transition {
            on_step(t, &target, n, capture);
        }
        if !capture {
            continue;
        }
        let k = n / 2;
        let mut base = wall.clone();
        // The Rectangle's black at 0.3 reaches the GPU as an 8-bit vertex color, 77/255.
        let dim = inputs.dims.iter().find(|d| d.0 == k).map_or(if opened { 77.0 / 255.0 } else { 0.0 }, |d| d.1);
        fill_over(&mut base, [0.0, 0.0, 0.0, dim]);
        // The panel shows itself unless the transition, while capturing, draws it.
        if (opened || transition.is_some()) && !transition.as_ref().is_some_and(|t| t.capturing()) {
            over_at(&mut base, w, &panel, pw, MOCK_PANEL.x as u32, MOCK_PANEL.y as u32);
        }
        let px = match &mut transition {
            Some(t) => draw_over(&target, &base, t),
            None => draw_over(&target, &base, &mut Nothing),
        };
        let path = inputs.out.join(format!("{k:04}.png"));
        save(&px, w, h, &path)?;
        log.push(path.display().to_string());
    }
    Ok(log.join("\n"))
}

/// WallpaperScene.qml on WallpaperView.qml: `outgoing` (WALL_A as Qt drew it) carried away
/// onto `incoming` (WALL_B), which shows beneath the transition. The transition starts at
/// virtual frame `start` (from the scene's log). `on_step` runs after `advance` on every
/// virtual frame `n` (with `capture` true when `draw_over` will run on this frame), so
/// stateful GPU feedback passes like Fire's flames stay in lockstep with Qt's preview.
pub fn wallpaper_scene<T: Effect>(
    out: &Path,
    outgoing: &Path,
    incoming: &Path,
    start: u32,
    times: &[f32],
    make: impl FnOnce(f32, f32, Texture, Texture) -> T,
    mut on_step: impl FnMut(&mut T, &Texture, u32, bool),
) -> Result<String, String> {
    crate::platform::gl::make_current();
    let (a, w, h) = load(outgoing)?;
    let (b, _, _) = load(incoming)?;
    let gpu = gpu();
    let target = gpu.layer(w, h, false);
    let (ta, tb) = (gpu.texture_rgba(&a, w, h), gpu.texture_rgba(&b, w, h));
    let mut transition = Some(make(w as f32, h as f32, ta, tb));
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let wanted = frames(times);
    let mut log = Vec::new();
    let mut gpu_times = Vec::new();
    for n in start + 1..=wanted.iter().max().copied().unwrap_or(0) * 2 {
        if let Some(t) = &mut transition {
            t.advance(tick(n, start + 1));
            if t.finished() {
                log.push(format!("finished at {:.2}", n as f64 / 60.0));
                transition = None;
            }
        }
        let capture = n % 2 == 0 && wanted.contains(&(n / 2));
        if let Some(t) = &mut transition {
            on_step(t, &target, n, capture);
        }
        if !capture {
            continue;
        }
        let t0 = std::time::Instant::now();
        let px = match &mut transition {
            Some(t) => draw_over(&target, &b, t),
            None => draw_over(&target, &b, &mut Nothing),
        };
        let spent = t0.elapsed();
        let path = out.join(format!("{:04}.png", n / 2));
        save(&px, w, h, &path)?;
        match GPU_TIME.get().filter(|_| transition.is_some()) {
            Some(g) => {
                gpu_times.push(g);
                log.push(format!("{} ({spent:?}; GPU {g:?})", path.display()));
            }
            None => log.push(format!("{} ({spent:?})", path.display())),
        }
    }
    if let Some(max) = gpu_times.iter().max() {
        let mean = gpu_times.iter().sum::<std::time::Duration>() / gpu_times.len() as u32;
        log.push(format!("transition at {w}x{h}: GPU {mean:?} a frame on average, {max:?} at most, over {} frames", gpu_times.len()));
    }
    Ok(log.join("\n"))
}

/// fx-check's mock controls: rounded rectangles, filled and outlined, drawn in groups
/// between the knobs as the scenes stack them.
#[derive(Default)]
struct Rects {
    items: Vec<ShaderItem>,
    used: usize,
}

/// A mock control's rectangle: its place, radius, border width, fill, and border color.
type Mock = (Rect, f32, f32, Color, Color);

impl Rects {
    fn draw(&mut self, frame: &mut Frame, list: &[Mock]) {
        while self.items.len() < self.used + list.len() {
            self.items.push(ShaderItem::new("rect.frag"));
        }
        let start = self.used;
        self.used += list.len();
        let mut items: Vec<&mut ShaderItem> = Vec::new();
        for (item, (r, radius, border, fill, stroke)) in self.items[start..self.used].iter_mut().zip(list) {
            item.set_rect(r.x, r.y, r.w, r.h).set("size", (r.w, r.h)).set("radius", *radius).set("border", *border).set("fill", *fill).set("stroke", *stroke);
            items.push(item);
        }
        frame.draw(&mut items);
    }
}

/// One frame of a controls scene: the mock in groups, a knob after each of the first ones
/// (its square's top-left on the frame), and the interactions over everything.
struct ControlsFrame<'a> {
    rects: &'a mut Rects,
    groups: Vec<Vec<Mock>>,
    knobs: Vec<(&'a mut dyn KnobEffect, (f32, f32))>,
    fx: &'a mut dyn InteractionEffect,
}

impl Effect for ControlsFrame<'_> {
    fn advance(&mut self, _dt: f64) {}
    fn render(&mut self, frame: &mut Frame) {
        self.rects.used = 0;
        for (i, group) in self.groups.iter().enumerate() {
            self.rects.draw(frame, group);
            if let Some((knob, at)) = self.knobs.get_mut(i) {
                knob.render(frame, *at);
            }
        }
        self.fx.render(frame);
    }
    fn animating(&self) -> bool {
        true
    }
}

/// The GPU's time for what `f` draws (desktop GL's timer query).
fn timed(f: impl FnOnce()) -> Option<std::time::Duration> {
    let gpu = gpu();
    let query = crate::platform::gl::desktop().then(|| unsafe { gpu.gl.create_query() }.ok()).flatten();
    if let Some(q) = query {
        unsafe { gpu.gl.begin_query(glow::TIME_ELAPSED, q) };
    }
    f();
    query.map(|q| unsafe {
        gpu.gl.end_query(glow::TIME_ELAPSED);
        let ns = gpu.gl.get_query_parameter_u32(q, glow::QUERY_RESULT);
        gpu.gl.delete_query(q);
        std::time::Duration::from_nanos(ns as u64)
    })
}

/// What the shell draws for the controls each frame, on the GPU: each live knob into its own
/// texture and the interactions into their window's picture (a 1920 × 1080 one, the most a
/// window takes at 1080p), each turned into straight alpha after.
struct ShellCost {
    knob_textures: Vec<Option<Texture>>,
    overlay: Texture,
    straight: ShaderItem,
}

impl ShellCost {
    fn new() -> ShellCost {
        let mut straight = ShaderItem::new("unpremultiply.frag");
        straight.blending = false;
        ShellCost { knob_textures: Vec::new(), overlay: gpu().layer(1920, 1080, true), straight }
    }

    fn draw(&mut self, knobs: &mut [&mut dyn KnobEffect], fx: &mut dyn InteractionEffect, offset: (f32, f32)) -> Option<std::time::Duration> {
        use crate::themes::controls;
        let gpu = gpu();
        self.knob_textures.resize_with(knobs.len(), || None);
        let mut sized = Vec::new();
        for (knob, tex) in knobs.iter().zip(self.knob_textures.iter_mut()) {
            let (at, (w, h)) = controls::frame_for(knob.bounds(), 1.0);
            if !tex.as_ref().is_some_and(|t| t.width >= w && t.height >= h) {
                *tex = Some(gpu.layer(w.next_multiple_of(16), h.next_multiple_of(16), true));
            }
            sized.push(at);
        }
        let (straight, overlay, textures) = (&mut self.straight, &self.overlay, &self.knob_textures);
        timed(|| {
            for ((knob, tex), at) in knobs.iter_mut().zip(textures.iter()).zip(sized) {
                let t = tex.as_ref().expect("made above");
                controls::render(&mut **knob, t, (t.width as f32, t.height as f32), 1.0, at, Some(&mut *straight));
            }
            let saved = gpu.save();
            let size = (overlay.width as f32, overlay.height as f32);
            let mut frame = Frame::new(&gpu, overlay, size, 1.0);
            frame.draw(&mut []);
            let mut moved = Offset { fx, offset };
            moved.render(&mut frame);
            gpu.texture_barrier();
            straight.set_rect(0.0, 0.0, size.0, size.1).set_texture("source", overlay, false);
            frame.draw(&mut [&mut *straight]);
            gpu.restore(saved);
        })
    }
}

/// The interactions drawn `offset` px into their picture, as a panel's sit in a window
/// that is wider than it.
struct Offset<'a> {
    fx: &'a mut dyn InteractionEffect,
    offset: (f32, f32),
}

impl Offset<'_> {
    fn render(&mut self, frame: &mut Frame) {
        let size = frame.size;
        frame.size = (size.0 - self.offset.0 * 2.0, size.1 - self.offset.1 * 2.0);
        self.fx.render(frame);
        frame.size = size;
    }
}

/// The GPU times of a scene's phases: (name, from, to) in seconds, and the times seen.
struct Phases {
    phases: Vec<(&'static str, f32, f32, Vec<std::time::Duration>)>,
}

impl Phases {
    fn new(phases: &[(&'static str, f32, f32)]) -> Phases {
        Phases { phases: phases.iter().map(|(n, a, b)| (*n, *a, *b, Vec::new())).collect() }
    }

    fn add(&mut self, t: f32, gpu: Option<std::time::Duration>) {
        let Some(g) = gpu else { return };
        if let Some(p) = self.phases.iter_mut().find(|p| t >= p.1 && t < p.2) {
            p.3.push(g);
        }
    }

    fn report(&self) -> String {
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
        let lines: Vec<String> = self
            .phases
            .iter()
            .filter(|p| !p.3.is_empty())
            .map(|(n, a, b, times)| {
                let mean = times.iter().sum::<std::time::Duration>() / times.len() as u32;
                let max = times.iter().max().copied().unwrap_or_default();
                format!("  {n} ({a:.2}-{b:.2} s): GPU {:.3} ms a frame on average, {:.3} ms at most", ms(mean), ms(max))
            })
            .collect();
        let worst = self.phases.iter().flat_map(|p| p.3.iter()).max().copied().unwrap_or_default();
        format!("GPU per frame by phase, knobs and interactions as the shell draws them:\n{}\nworst {:.3} ms", lines.join("\n"), ms(worst))
    }
}

/// QML's smoothstep ease from ControlsScene.qml.
fn ease(a: f32, b: f32, t0: f32, t1: f32, t: f32) -> f32 {
    let k = ((t - t0) / (t1 - t0)).clamp(0.0, 1.0);
    a + (b - a) * k * k * (3.0 - 2.0 * k)
}

/// `fx-check controls THEME out=DIR [speed=K]`: ControlsScene.qml's panel (420 × 420): a
/// slider dragged and let go twice, another stepped by the wheel, an audio device and a
/// segment picked, a switch turned on and off, and a square button picked, the theme's
/// knobs on the thumbs and its interactions over all; the frames at the preview's strip
/// times, and the GPU's time for every frame, by phase.
pub fn controls_scene(theme: Theme, p: &Palette, out: &Path, speed: f32) -> Result<String, String> {
    use crate::themes::fx::knob::Hand;
    use crate::themes::fx::palette::alpha;
    crate::platform::gl::make_current();
    let (w, h) = (420, 420);
    let target = gpu().layer(w, h, false);
    let mut base = premul(p.bg).repeat((w * h) as usize);
    base = draw_over(&target, &base, &mut theme.backdrop(p, w as f32, h as f32));
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let clear = alpha(p.bg, 0.0);
    let wanted = frames(&[0.6, 1.0, 1.25, 1.6, 2.15, 2.45, 2.95, 3.45, 4.05, 4.45]);
    let end = 4.4 + 0.6 / speed.max(0.01);
    let fx_clock = EffectClock::new(0, speed);
    let mut fx = theme.interactions(p, fx_clock);
    let hand = |size: f32, travel: f32, hovered: bool, pressed: bool, pointer: (f32, f32)| Hand {
        size,
        travel,
        checked: true,
        hovered,
        pressed,
        pointer,
        switch_area: None,
    };
    let volume_at = |t: f32| if t < 1.2 { ease(0.2, 0.85, 0.3, 1.1, t) } else { ease(0.85, 0.45, 1.3, 1.6, t) };
    let dragging = |t: f32| (t > 0.25 && t < 1.15) || (t > 1.25 && t < 1.65);
    let brightness_at = |t: f32| 0.4 + 0.05 * [1.8, 1.9, 2.0, 2.1].iter().filter(|s| t >= **s).count() as f32;
    let volume_knob = |t: f32| {
        let size = if dragging(t) { 20.0 } else { 18.0 };
        (size, volume_at(t) * (300.0 - size))
    };
    // The volume slider's pointer x, in the slider's coordinates.
    let volume_pointer = |t: f32, knob_x: f32| {
        if t < 0.3 {
            ease(knob_x + 180.0, knob_x + 9.0, 0.0, 0.28, t)
        } else if t < 1.75 {
            knob_x + 9.0
        } else {
            ease(knob_x + 9.0, knob_x + 190.0, 1.75, 2.05, t)
        }
    };
    let (size0, x0) = volume_knob(0.0);
    let mut volume = theme.knob(p, &hand(size0, x0, true, false, (volume_pointer(0.0, x0) - x0, 10.0 - (10.0 - size0 / 2.0))));
    let mut brightness = theme.knob(p, &hand(18.0, brightness_at(0.0) * 282.0, false, false, (230.0 - brightness_at(0.0) * 282.0, 9.0)));
    let switch_hand = |on: bool, x: f32, hovered: bool| Hand {
        size: 14.0,
        travel: x,
        checked: on,
        hovered,
        pressed: false,
        pointer: (18.0 - x, 7.0),
        switch_area: Some(Rect::new(-x, -3.0, 36.0, 20.0)),
    };
    let mut switch = theme.knob(p, &switch_hand(false, 3.0, false));
    for k in [&mut volume, &mut brightness, &mut switch] {
        k.set_frame_rate(0);
    }
    let mut rects = Rects::default();
    let mut cost = ShellCost::new();
    let mut phases = Phases::new(&[
        ("drag", 0.25, 1.15),
        ("let go", 1.15, 1.25),
        ("drag again, let go", 1.25, 1.8),
        ("wheel", 1.8, 2.3),
        ("device picked", 2.3, 2.8),
        ("segment picked", 2.8, 3.3),
        ("switch on, off", 3.3, 4.3),
        ("button picked", 4.3, 6.0),
    ]);
    let (mut last_volume, mut last_brightness) = (x0, brightness_at(0.0) * 282.0);
    let mut switch_on = false;
    let mut switch_at = -10.0;
    let mut done = [false; 7];
    let mut log = Vec::new();
    let n_end = (end * 60.0).ceil() as u32;
    for n in 1..=n_end.max(wanted.iter().max().copied().unwrap_or(0) * 2) {
        let t = n as f32 / 60.0;
        // The script, as ControlsScene's onPreviewTimeChanged plays it.
        let (vs, vx) = volume_knob(t);
        let center = (80.0 + vx + vs / 2.0, 50.0);
        if dragging(t) && vx != last_volume {
            fx.slide(center, vx - last_volume);
        }
        last_volume = vx;
        let mut once = |i: usize, at: f32| {
            let fire = t >= at && !done[i];
            if fire {
                done[i] = true;
            }
            fire
        };
        if once(0, 1.15) {
            fx.release(center);
        }
        if once(1, 1.65) {
            fx.release(center);
        }
        let bx = brightness_at(t) * 282.0;
        if bx != last_brightness {
            fx.slide((80.0 + bx + 9.0, 290.0), bx - last_brightness);
        }
        last_brightness = bx;
        let pick_middle = |fx: &mut Box<dyn InteractionEffect>, r: Rect| fx.pick(r, (r.x + r.w / 2.0, r.y + r.h / 2.0));
        if once(2, 2.3) {
            pick_middle(&mut fx, Rect::new(88.0, 114.0, 14.0, 14.0));
        }
        if once(3, 2.8) {
            pick_middle(&mut fx, Rect::new(230.0, 162.0, 74.0, 26.0));
        }
        if once(4, 3.3) {
            fx.toggle(Rect::new(80.0, 220.0, 36.0, 20.0), true);
        }
        if once(5, 3.9) {
            fx.toggle(Rect::new(80.0, 220.0, 36.0, 20.0), false);
        }
        if once(6, 4.3) {
            pick_middle(&mut fx, Rect::new(11.0, 330.0, 38.0, 38.0));
        }
        let on = (3.3..3.9).contains(&t);
        if on != switch_on {
            switch_on = on;
            switch_at = t;
        }
        let k = ((t - switch_at) / 0.18).min(1.0);
        let thumb_x = if switch_on { 3.0 + 16.0 * k } else { 19.0 - 16.0 * k.max(0.0) };
        // The knobs follow their controls, and every effect steps a virtual 1/60 s.
        volume.set(&hand(vs, vx, t < 2.1, dragging(t), (volume_pointer(t, vx) - vx, vs / 2.0)));
        brightness.set(&hand(18.0, bx, t > 1.7 && t < 2.3, false, (230.0 - bx, 9.0)));
        switch.set(&switch_hand(switch_on, thumb_x, t > 3.1 && t < 4.25));
        for k in [&mut volume, &mut brightness, &mut switch] {
            k.advance(1.0 / 60.0);
        }
        fx.advance(1.0 / 60.0);
        phases.add(t, cost.draw(&mut [&mut *volume, &mut *switch, &mut *brightness], &mut *fx, (16.0, 16.0)));
        if n % 2 == 1 || !wanted.contains(&(n / 2)) {
            continue;
        }
        let picked = t >= 4.3;
        let groups = vec![
            vec![
                (
                    Rect::new(11.0, 330.0, 38.0, 38.0),
                    3.0,
                    1.0,
                    alpha(p.accent, if picked { 0.12 } else { 0.0 }),
                    alpha(p.accent, if picked { 0.45 } else { 0.0 }),
                ),
                (Rect::new(21.0, 340.0, 18.0, 18.0), 4.0, 2.0, clear, if picked { p.accent } else { p.subtext }),
                (Rect::new(80.0, 46.0, 300.0, 8.0), 4.0, 0.0, alpha(p.surface2, 0.5), clear),
                (Rect::new(80.0, 46.0, volume_at(t) * 300.0, 8.0), 4.0, 0.0, p.accent, clear),
            ],
            vec![
                (Rect::new(88.0, 84.0, 14.0, 14.0), 7.0, 2.0, if t < 2.3 { p.accent } else { clear }, p.accent),
                (Rect::new(88.0, 114.0, 14.0, 14.0), 7.0, 2.0, if t >= 2.3 { p.accent } else { clear }, p.accent),
                (Rect::new(80.0, 160.0, 300.0, 30.0), 5.0, 1.0, alpha(p.overlay, 0.08), alpha(p.overlay, 0.24)),
                (Rect::new(82.0 + if t >= 2.8 { 148.0 } else { 0.0 }, 162.0, 74.0, 26.0), 3.0, 1.0, alpha(p.accent, 0.2), p.accent),
                (Rect::new(80.0, 220.0, 36.0, 20.0), 10.0, 0.0, if switch_on { p.accent } else { alpha(p.surface2, 0.4) }, clear),
            ],
            vec![
                (Rect::new(80.0, 286.0, 300.0, 8.0), 4.0, 0.0, alpha(p.surface2, 0.5), clear),
                (Rect::new(80.0, 286.0, brightness_at(t) * 300.0, 8.0), 4.0, 0.0, p.yellow, clear),
            ],
        ];
        let knobs: Vec<(&mut dyn KnobEffect, (f32, f32))> =
            vec![(&mut *volume, (80.0 + vx, 50.0 - vs / 2.0)), (&mut *switch, (80.0 + thumb_x, 223.0)), (&mut *brightness, (80.0 + bx, 281.0))];
        let px = draw_over(&target, &base, &mut ControlsFrame { rects: &mut rects, groups, knobs, fx: &mut *fx });
        let path = out.join(format!("{:04}.png", n / 2));
        save(&px, w, h, &path)?;
        log.push(path.display().to_string());
    }
    log.push(phases.report());
    Ok(log.join("\n"))
}

/// `fx-check picks THEME out=DIR [speed=K]`: PicksScene.qml (420 × 300): a bar's clock clicked
/// near its end, a bar icon, a panel's row clicked on its label, and a square button, the
/// theme's pick effect from each click; the frames at the preview's strip times and around
/// each later pick, and the GPU's time for every frame, by phase.
pub fn picks_scene(theme: Theme, p: &Palette, out: &Path, speed: f32) -> Result<String, String> {
    use crate::themes::fx::palette::alpha;
    crate::platform::gl::make_current();
    let (w, h) = (420, 300);
    let target = gpu().layer(w, h, false);
    // The panel's backdrop below the bar.
    let mut base = premul(p.bg).repeat((w * h) as usize);
    let backdrop_layer = gpu().layer(w, h - 40, false);
    let backdrop = draw_over(&backdrop_layer, &premul(p.bg).repeat((w * (h - 40)) as usize), &mut theme.backdrop(p, w as f32, (h - 40) as f32));
    base[(w * 40 * 4) as usize..].copy_from_slice(&backdrop);
    fill_bar(&mut base, w, 40, premul(p.mantle));
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let clear = alpha(p.bg, 0.0);
    let wanted = frames(&[0.33, 0.37, 0.42, 0.5, 0.6, 0.75, 0.95, 1.3, 1.5, 2.2, 2.4, 3.1, 3.3]);
    let end = 3.0 + 0.9 / speed.max(0.01);
    let mut fx = theme.interactions(p, EffectClock::new(0, speed));
    let clock = Rect::new(112.0, 5.0, 168.0, 30.0);
    let bell = Rect::new(338.0, 5.0, 30.0, 30.0);
    let row = Rect::new(70.0, 120.0, 320.0, 30.0);
    let button = Rect::new(9.0, 200.0, 38.0, 38.0);
    let script = [(0.3, clock, 0.82, 0.5), (1.2, bell, 0.4, 0.6), (2.1, row, 0.22, 0.5), (3.0, button, 0.5, 0.5)];
    let mut done = [false; 4];
    let mut rects = Rects::default();
    let mut cost = ShellCost::new();
    let mut phases = Phases::new(&[("clock picked", 0.3, 1.2), ("bar icon picked", 1.2, 2.1), ("row picked", 2.1, 3.0), ("button picked", 3.0, 5.0)]);
    let mut log = Vec::new();
    for n in 1..=((end * 60.0).ceil() as u32).max(wanted.iter().max().copied().unwrap_or(0) * 2) {
        let t = n as f32 / 60.0;
        for (i, (at, r, u, v)) in script.iter().enumerate() {
            if t >= *at && !done[i] {
                done[i] = true;
                fx.pick(*r, (r.x + r.w * u, r.y + r.h * v));
            }
        }
        fx.advance(1.0 / 60.0);
        phases.add(t, cost.draw(&mut [], &mut *fx, (0.0, 0.0)));
        if n % 2 == 1 || !wanted.contains(&(n / 2)) {
            continue;
        }
        let lit = |at: f32| if t >= at { alpha(p.accent, 0.14) } else { clear };
        let on = |i: usize| if t >= 2.1 { i == 1 } else { i == 0 };
        let mut group = vec![
            (Rect::new(12.0, 16.0, 8.0, 8.0), 4.0, 0.0, p.surface2, clear),
            (Rect::new(26.0, 16.0, 22.0, 8.0), 4.0, 0.0, p.accent, clear),
            (Rect::new(54.0, 16.0, 8.0, 8.0), 4.0, 0.0, p.surface2, clear),
            (Rect::new(68.0, 16.0, 8.0, 8.0), 4.0, 0.0, p.surface2, clear),
            (clock, 4.0, if t >= 0.3 { 1.0 } else { 0.0 }, lit(0.3), alpha(p.accent, 0.5)),
            (bell, 4.0, 0.0, lit(1.2), clear),
            (Rect::new(346.0, 13.0, 14.0, 14.0), 7.0, 2.0, clear, p.text),
            (Rect::new(384.0, 13.0, 14.0, 14.0), 3.0, 2.0, clear, p.subtext),
            (button, 3.0, 1.0, alpha(p.accent, if t >= 3.0 { 0.12 } else { 0.0 }), alpha(p.accent, if t >= 3.0 { 0.45 } else { 0.0 })),
            (Rect::new(19.0, 210.0, 18.0, 18.0), 4.0, 2.0, clear, if t >= 3.0 { p.accent } else { p.subtext }),
        ];
        for i in 0..3 {
            let y = 84.0 + i as f32 * 36.0;
            group.push((Rect::new(70.0, y, 320.0, 30.0), 4.0, 0.0, if on(i) { alpha(p.accent, 0.1) } else { clear }, clear));
            group.push((Rect::new(80.0, y + 8.0, 14.0, 14.0), 7.0, 2.0, if on(i) { p.accent } else { clear }, p.accent));
        }
        let px = draw_over(&target, &base, &mut ControlsFrame { rects: &mut rects, groups: vec![group], knobs: Vec::new(), fx: &mut *fx });
        let path = out.join(format!("{:04}.png", n / 2));
        save(&px, w, h, &path)?;
        log.push(path.display().to_string());
    }
    log.push(phases.report());
    Ok(log.join("\n"))
}

/// The bar's color over the top `height` rows of `base` (`width` px wide).
fn fill_bar(base: &mut [u8], width: u32, height: u32, c: [u8; 4]) {
    for px in base[..(width * height * 4) as usize].as_chunks_mut::<4>().0 {
        px.copy_from_slice(&c);
    }
}

/// Parses `fx-check SCENE THEME key=value…` and runs the scene.
pub fn run(args: &str) -> String {
    let mut words = args.split_whitespace();
    let (Some(scene), Some(theme)) = (words.next(), words.next().and_then(Theme::named)) else {
        return "usage: fx-check clock|launcher|wallpaper|controls|picks|paint cosmos|christmas|air|water|fire|earth|relampago|sugar out=DIR …".into();
    };
    let kv: Vec<(&str, &str)> = words.filter_map(|w| w.split_once('=')).collect();
    let get = |k: &str| kv.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
    let path = |k: &str| get(k).map(Path::new).ok_or(format!("{k}= is missing"));
    let floats = |k: &str| get(k).map(|v| v.split(',').filter_map(|t| t.parse::<f32>().ok()).collect::<Vec<_>>()).unwrap_or_default();
    // Reference scenes always use the shipped theme, even with a user override.
    let ini_path = crate::core::paths::shell_dir().join("themes").join(theme.id()).join("theme.ini");
    let ini = std::fs::read_to_string(ini_path).unwrap_or_default();
    let palette = Palette::from(&crate::themes::library::Theme::parse(theme.id(), &ini).palette);
    // rng=FILE: the Math.random() values a Qt run drew, in order (one a line), for every
    // fx::random() of the scene to give first.
    let rng = || -> Result<Vec<f64>, String> {
        let Some(p) = get("rng") else { return Ok(Vec::new()) };
        let text = std::fs::read_to_string(p).map_err(|e| format!("rng=: {e}"))?;
        text.split_whitespace().map(|v| v.parse().map_err(|e| format!("rng=: {v}: {e}"))).collect()
    };
    let values = match rng() {
        Ok(v) => v,
        Err(e) => return format!("error: {e}"),
    };
    let count = values.len();
    crate::themes::fx::replay_random(values);
    let result = (|| match scene {
        "clock" => clock_scene(theme, &palette, path("out")?),
        "paint" => {
            let size = get("size").map_or(Some((3840, 2160)), |s| s.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))));
            paint_scene(theme, path("out")?, size.filter(|&(w, h)| w > 0 && h > 0).ok_or("size= is WIDTHxHEIGHT")?)
        }
        "controls" => controls_scene(theme, &palette, path("out")?, get("speed").and_then(|s| s.parse().ok()).unwrap_or(1.0)),
        "picks" => picks_scene(theme, &palette, path("out")?, get("speed").and_then(|s| s.parse().ok()).unwrap_or(1.0)),
        "launcher" => {
            let dims =
                get("dims").unwrap_or("").split(',').filter_map(|d| d.split_once(':')).filter_map(|(k, a)| Some((k.parse().ok()?, a.parse().ok()?))).collect();
            let close = get("close").and_then(|c| c.parse().ok()).unwrap_or(2.2);
            let inputs = LauncherInputs { out: path("out")?, wall: path("wall")?, panel: path("panel")?, dims, times: floats("times"), close };
            let clock = EffectClock::new(60, 1.0);
            match theme {
                Theme::Christmas => {
                    let tilt: f32 = get("tilt").and_then(|t| t.parse().ok()).ok_or("tilt= is missing")?;
                    launcher_scene(christmas::LauncherTransition::new(&palette, MOCK_PANEL, MOCK_RADIUS, clock), |t| t.tilt = tilt, |_, _, _, _| {}, &inputs)
                }
                Theme::Cosmos => launcher_scene(cosmos::LauncherTransition::new(&palette, MOCK_PANEL, MOCK_RADIUS, clock), |_| {}, |_, _, _, _| {}, &inputs),
                Theme::Air => launcher_scene(air::LauncherTransition::new(&palette, MOCK_PANEL, clock), |_| {}, |_, _, _, _| {}, &inputs),
                Theme::Fire => {
                    launcher_scene(
                        fire::LauncherTransition::new(&palette, MOCK_PANEL, MOCK_RADIUS, clock),
                        |_| {},
                        |t, target, n, capture| {
                            if n % 2 == 1 {
                                let gpu = gpu();
                                let saved = gpu.save();
                                let mut frame = Frame::new(&gpu, target, (target.width as f32, target.height as f32), 1.0);
                                t.step_flames(&mut frame, false);
                                gpu.restore(saved);
                            } else {
                                // Deliver the odd frame's scheduledUpdateCompleted, queuing the even frame's step.
                                t.complete_flames_step();
                                if !capture {
                                    let gpu = gpu();
                                    let saved = gpu.save();
                                    let mut frame = Frame::new(&gpu, target, (target.width as f32, target.height as f32), 1.0);
                                    t.step_flames(&mut frame, true);
                                    gpu.restore(saved);
                                }
                            }
                        },
                        &inputs,
                    )
                }
                Theme::Water => launcher_scene(water::LauncherTransition::new(&palette, MOCK_PANEL, MOCK_RADIUS, clock), |_| {}, |_, _, _, _| {}, &inputs),
                Theme::Earth => launcher_scene(earth::LauncherTransition::new(&palette, MOCK_PANEL, MOCK_RADIUS, clock), |_| {}, |_, _, _, _| {}, &inputs),
                Theme::Relampago => {
                    launcher_scene(relampago::LauncherTransition::new(&palette, MOCK_PANEL, MOCK_RADIUS, clock), |_| {}, |_, _, _, _| {}, &inputs)
                }
                Theme::Sugar => launcher_scene(sugar::LauncherTransition::new(&palette, MOCK_PANEL, MOCK_RADIUS, clock), |_| {}, |_, _, _, _| {}, &inputs),
            }
        }
        "wallpaper" => {
            let out = path("out")?;
            let outgoing = path("outgoing")?;
            let incoming = path("incoming")?;
            let start = get("start").and_then(|s| s.parse().ok()).ok_or("start= is missing")?;
            let times = floats("times");
            let clock = EffectClock::new(60, 1.0);
            match theme {
                Theme::Christmas => {
                    let picks: serde_json::Value = serde_json::from_str(get("picks").ok_or("picks= is missing")?).map_err(|e| e.to_string())?;
                    let spots = picks["picks"].as_array().ok_or("no picks")?.iter().map(|s| std::array::from_fn(|i| s[i].as_f64().unwrap_or(0.0))).collect();
                    let picks = Picks { seed: picks["seed"].as_f64().ok_or("no seed")?, spots };
                    wallpaper_scene(
                        out,
                        outgoing,
                        incoming,
                        start,
                        &times,
                        |w, h, ta, tb| christmas::WallpaperTransition::new(&palette, w, h, ta, tb, &picks, clock),
                        |_, _, _, _| {},
                    )
                }
                Theme::Cosmos => wallpaper_scene(
                    out,
                    outgoing,
                    incoming,
                    start,
                    &times,
                    |w, h, ta, _| cosmos::WallpaperTransition::new(&palette, w, h, ta, clock),
                    |_, _, _, _| {},
                ),
                Theme::Air => wallpaper_scene(
                    out,
                    outgoing,
                    incoming,
                    start,
                    &times,
                    |w, h, ta, _| air::WallpaperTransition::new(&palette, w, h, ta, clock),
                    |_, _, _, _| {},
                ),
                Theme::Water => wallpaper_scene(
                    out,
                    outgoing,
                    incoming,
                    start,
                    &times,
                    |w, h, ta, tb| water::WallpaperTransition::new(&palette, w, h, ta, tb, clock),
                    |_, _, _, _| {},
                ),
                Theme::Sugar => wallpaper_scene(
                    out,
                    outgoing,
                    incoming,
                    start,
                    &times,
                    |w, h, ta, _| sugar::WallpaperTransition::new(&palette, w, h, ta, clock),
                    |_, _, _, _| {},
                ),
                Theme::Relampago => wallpaper_scene(
                    out,
                    outgoing,
                    incoming,
                    start,
                    &times,
                    |w, h, ta, _| relampago::WallpaperTransition::new(&palette, w, h, ta, clock),
                    |_, _, _, _| {},
                ),
                Theme::Earth => wallpaper_scene(
                    out,
                    outgoing,
                    incoming,
                    start,
                    &times,
                    |w, h, ta, _| earth::WallpaperTransition::new(&palette, w, h, ta, clock),
                    |_, _, _, _| {},
                ),
                Theme::Fire => wallpaper_scene(
                    out,
                    outgoing,
                    incoming,
                    start,
                    &times,
                    |w, h, ta, _| fire::WallpaperTransition::new(&palette, w, h, ta, clock),
                    |t, target, n, capture| {
                        if n % 2 == 1 {
                            let gpu = gpu();
                            let saved = gpu.save();
                            let mut frame = Frame::new(&gpu, target, (target.width as f32, target.height as f32), 1.0);
                            t.step_flames(&mut frame, false);
                            gpu.restore(saved);
                        } else {
                            // Deliver the preceding odd frame's scheduledUpdateCompleted, queuing the even frame's step.
                            if n > start + 1 {
                                t.complete_flames_step();
                            }
                            if !capture {
                                let gpu = gpu();
                                let saved = gpu.save();
                                let mut frame = Frame::new(&gpu, target, (target.width as f32, target.height as f32), 1.0);
                                t.step_flames(&mut frame, true);
                                gpu.restore(saved);
                            }
                        }
                    },
                ),
            }
        }
        _ => Err(format!("no {scene} scene for {}", theme.id())),
    })();
    // Whatever the scene left goes, so live effects draw real random numbers again.
    let left = crate::themes::fx::replay_random(Vec::new());
    match result {
        Ok(log) if count > 0 => format!("{log}\nreplayed {} of {count} random values", count - left),
        Ok(log) => log,
        Err(e) => format!("error: {e}"),
    }
}
