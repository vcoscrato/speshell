//! Offscreen scenes use the same effect constructors and render passes as the live shell.
use super::check::save_png;
use crate::themes::fx::{
    Effect, Frame, Rect, Texture, Theme,
    clock::EffectClock,
    gpu,
    palette::{Color, Palette},
};
use glow::HasContext;
use std::{cell::RefCell, collections::VecDeque, path::Path, rc::Rc, time::Duration};

mod controls;

thread_local! {
    static REPLAY: RefCell<VecDeque<f64>> = const { RefCell::new(VecDeque::new()) };
}

pub(super) fn next_random() -> Option<f64> {
    REPLAY.with_borrow_mut(VecDeque::pop_front)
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

fn render(target: &Texture, base: &[u8], draw: impl FnOnce(&mut Frame)) -> Option<Duration> {
    let gpu = gpu();
    let saved = gpu.save();
    gpu.write_texture(target, base);
    let mut frame = Frame::new(&gpu, target, (target.width as f32, target.height as f32), 1.0);
    frame.cleared = true;
    let elapsed = timed(|| draw(&mut frame));
    gpu.restore(saved);
    elapsed
}

fn capture(target: &Texture, out: &Path, n: u32) -> Result<String, String> {
    let mut pixels = vec![0; target.width as usize * target.height as usize * 4];
    gpu().read_rgba(target, &mut pixels);
    let path = out.join(format!("{:04}.png", n / 2));
    save_png(&pixels, target.width, target.height, &path)?;
    Ok(path.display().to_string())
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
/// The time an EffectClock ticked by at the harness's frame `n` (previewTime n/60), its
/// first tick at frame `first`: a step first, then the time since the last.
fn tick(n: u32, first: u32) -> f64 {
    if n == first { 1.0 / 60.0 } else { n as f64 / 60.0 - (n - 1) as f64 / 60.0 }
}

/// The frame numbers the harness gives `times` (s): k at k/30 s.
fn frames(times: &[f32]) -> Vec<u32> {
    times.iter().map(|t| (t * 30.0).round() as u32).collect()
}
fn clock_scene(theme: Theme, palette: &Palette, out: &Path) -> Result<String, String> {
    let (w, h) = (708, 448);
    let target = gpu().layer(w, h, false);
    let base = premul(palette.bg).repeat((w * h) as usize);
    let mut faces = [theme.clock_face(palette, 24.0, 24.0, 196.0), theme.clock_face(palette, 284.0, 24.0, 400.0)];
    let wanted = frames(&[0.5, 1.5, 2.0, 3.5]);
    let mut written = Vec::new();
    for n in 1..=wanted.iter().max().unwrap() * 2 {
        let t = n as f32 / 60.0;
        let time = 10 * 3600 + 9 * 60 + 30 + t.floor() as i32;
        for f in faces.iter_mut() {
            f.time.set_time(time / 3600 % 24, time / 60 % 60, time % 60);
            f.time.set_running(t < 3.0);
            f.advance(tick(n, 1));
        }
        if n % 2 == 1 || !wanted.contains(&(n / 2)) {
            continue;
        }
        render(&target, &base, |frame| {
            for face in &mut faces {
                face.render(frame);
            }
        });
        written.push(capture(&target, out, n)?);
    }
    Ok(written.join("\n"))
}

/// Run the animation at 60 Hz and number captures at 30 Hz. Fire's feedback
/// texture needs a render between captures as well as an advance.
fn animate(
    theme: Theme,
    out: &Path,
    target: &Texture,
    start: u32,
    times: &[u32],
    mut step: impl FnMut(u32, f64, bool) -> Option<Duration>,
) -> Result<String, String> {
    let mut log = Vec::new();
    let mut samples = Vec::new();
    let end = times.iter().max().copied().unwrap_or_default() * 2;
    if start >= end {
        return Err("times= must include a capture after the start".into());
    }
    for n in start + 1..=end {
        let capture_frame = n % 2 == 0 && times.contains(&(n / 2));
        let elapsed = step(n, tick(n, start + 1), capture_frame || theme == Theme::Fire);
        if capture_frame {
            log.push(capture(target, out, n)?);
            samples.extend(elapsed);
        }
    }
    if let Some(max) = samples.iter().max() {
        let mean = samples.iter().sum::<Duration>() / samples.len() as u32;
        log.push(format!("GPU {mean:?} a frame on average, {max:?} at most"));
    }
    Ok(log.join("\n"))
}

fn transition<'a>(scene: &str, theme: Theme, palette: &Palette, out: &Path, get: impl Fn(&str) -> Option<&'a str>) -> Result<String, String> {
    let image = |key: &str| load(Path::new(get(key).ok_or_else(|| format!("{key}= is missing"))?));
    let times = get("times")
        .unwrap_or("0.5,1,1.5,2.5,3")
        .split(',')
        .map(|s| s.parse::<f32>().ok().filter(|t| t.is_finite() && *t >= 0.0 && *t < u32::MAX as f32 / 60.0).ok_or("invalid times="))
        .collect::<Result<Vec<_>, _>>()?;
    let times = frames(&times);
    let clock = EffectClock::default();
    let gpu = gpu();
    if scene == "launcher" {
        let (wall, w, h) = image("wall")?;
        let (panel, pw, ph) = image("panel")?;
        if pw > w || ph > h {
            return Err("panel is larger than the wallpaper".into());
        }
        let (x, y) = ((w - pw) / 2, (h - ph) / 2);
        let rect = Rect::new(x as f32, y as f32, pw as f32, ph as f32);
        let mut effect = theme.launcher_transition(palette, rect, 16.0, clock);
        let target = gpu.layer(w, h, false);
        effect.set_panel_image(&panel, pw, ph);
        effect.set_active(true);
        let close = get("close").unwrap_or("2.2").parse::<f64>().map_err(|_| "invalid close=")?;
        let dims: Vec<(u32, f32)> =
            get("dims").unwrap_or("").split(',').filter_map(|s| s.split_once(':')).filter_map(|(k, a)| Some((k.parse().ok()?, a.parse().ok()?))).collect();
        let tilt = get("tilt").map(|s| s.parse::<f32>().map_err(|_| "invalid tilt=")).transpose()?;
        let mut opened = true;
        animate(theme, out, &target, 0, &times, |n, dt, draw| {
            if opened && n as f64 / 60.0 >= close {
                if theme == Theme::Christmas
                    && let Some(tilt) = tilt
                {
                    REPLAY.with_borrow_mut(|r| r.push_front(if tilt < 0.0 { 0.0 } else { 0.5 }));
                }
                opened = false;
                effect.set_active(false);
            }
            if !effect.closing_finished() {
                effect.advance(dt);
            }
            if !draw {
                return None;
            }
            let mut base = wall.clone();
            let dim = dims.iter().find(|d| d.0 == n / 2).map_or(if opened { 77.0 / 255.0 } else { 0.0 }, |d| d.1);
            fill_over(&mut base, [0.0, 0.0, 0.0, dim]);
            if !effect.closing_finished() && !effect.capturing() {
                over_at(&mut base, w, &panel, pw, x, y);
            }
            render(&target, &base, |frame| {
                if !effect.closing_finished() {
                    effect.render(frame);
                }
            })
        })
    } else {
        let (a, w, h) = image("outgoing")?;
        let (b, bw, bh) = image("incoming")?;
        if (w, h) != (bw, bh) {
            return Err("wallpaper dimensions differ".into());
        }
        let target = gpu.layer(w, h, false);
        let start = get("start").unwrap_or("0").parse().map_err(|_| "invalid start=")?;
        let outgoing = gpu.texture_rgba(&a, w, h);
        let incoming = Rc::new(gpu.texture_rgba(&b, w, h));
        let mut effect: Box<dyn Effect> = if theme == Theme::Christmas
            && let Some(json) = get("picks")
        {
            #[derive(serde::Deserialize)]
            struct Picks {
                seed: f32,
                picks: Vec<[f64; 4]>,
            }
            let picks: Picks = serde_json::from_str(json).map_err(|e| e.to_string())?;
            Box::new(crate::themes::christmas::wallpaper_with_picks(palette, (w as f32, h as f32), outgoing, &incoming, clock, (picks.seed, picks.picks)))
        } else {
            theme.wallpaper_transition(palette, w as f32, h as f32, outgoing, &incoming, clock)
        };
        animate(theme, out, &target, start, &times, |_, dt, draw| {
            if !effect.finished() {
                effect.advance(dt);
            }
            if !draw {
                return None;
            }
            render(&target, &b, |frame| {
                if !effect.finished() {
                    effect.render(frame);
                }
            })
        })
    }
}

pub(super) fn run<'a>(scene: &str, theme: Theme, get: impl Fn(&str) -> Option<&'a str>) -> Result<String, String> {
    let out = Path::new(get("out").ok_or("out= is missing")?);
    let ini = crate::core::paths::shell_dir().join("themes").join(theme.id()).join("theme.ini");
    let ini = std::fs::read_to_string(ini).map_err(|e| e.to_string())?;
    let palette = Palette::from(&crate::themes::library::Theme::parse(theme.id(), &ini).palette);
    let speed = get("speed").unwrap_or("1").parse::<f32>().map_err(|_| "invalid speed=")?;
    let mut values = VecDeque::new();
    if let Some(path) = get("rng") {
        for s in std::fs::read_to_string(path).map_err(|e| e.to_string())?.split_whitespace() {
            values.push_back(s.parse::<f64>().ok().filter(|n| (0.0..1.0).contains(n)).ok_or("invalid rng value")?);
        }
    }
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    crate::platform::gl::make_current();
    let count = values.len();
    REPLAY.set(values);
    let result = match scene {
        "clock" => clock_scene(theme, &palette, out),
        "controls" => controls::controls_scene(theme, &palette, out, speed),
        "picks" => controls::picks_scene(theme, &palette, out, speed),
        "launcher" | "wallpaper" => transition(scene, theme, &palette, out, get),
        _ => Err(format!("unknown scene {scene}")),
    };
    let left = REPLAY.take().len();
    gpu().collect();
    result.map(|log| if count == 0 { log } else { format!("{log}\nreplayed {} of {count} random values", count.saturating_sub(left)) })
}
