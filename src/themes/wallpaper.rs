//! The desktop's wallpaper and animated theme wallpaper transitions.
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::WallpaperWindow;
use crate::core::settings;
use crate::platform::{self, LayerSpec, Paint, gl};
use crate::themes::fx::{
    self, Effect, Frame, Texture, gpu,
    host::{HostHandle, redraw_visible},
    item::ShaderItem,
};

const FADE: f64 = 0.35;

/// What a wallpaper shows: a picture, or Speshell's default in a theme's colors.
#[derive(Clone, PartialEq)]
pub enum Source {
    File(PathBuf),
    Default([u8; 3], [u8; 3], [u8; 3]),
}

impl Source {
    pub fn default_for(p: &crate::themes::palette::Palette) -> Source {
        let rgb = |c: slint::Color| [c.red(), c.green(), c.blue()];
        let crust = p.get("crust");
        Source::Default(rgb(crust), rgb(p.get("surface2")), rgb(crate::themes::palette::mix(crust, p.get("accent"), 0.6)))
    }

    /// Its picture covering `w` × `h` px, as RGBA rows; slow, for a thread.
    pub fn pixels(&self, w: u32, h: u32) -> Option<Vec<u8>> {
        match self {
            Source::File(path) => decode_cover(path, w, h),
            Source::Default(crust, left, right) => Some(paint_default(*crust, *left, *right, w, h)),
        }
    }

    fn paint(&self) -> Paint {
        let source = self.clone();
        Arc::new(move |w, h| source.pixels(w, h))
    }
}

/// Decodes a picture scaled to cover `w` × `h` and cropped to it about its middle, as RGBA rows.
pub fn decode_cover(path: &Path, w: u32, h: u32) -> Option<Vec<u8>> {
    if w == 0 || h == 0 {
        return None;
    }
    let image = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let (iw, ih) = (image.width(), image.height());
    if iw == 0 || ih == 0 {
        return None;
    }
    let scale = (w as f32 / iw as f32).max(h as f32 / ih as f32);
    let (cw, ch) = (((w as f32 / scale).round() as u32).clamp(1, iw), ((h as f32 / scale).round() as u32).clamp(1, ih));
    let cropped = image.crop_imm((iw - cw) / 2, (ih - ch) / 2, cw, ch);
    drop(image);
    Some(cropped.resize_exact(w, h, image::imageops::FilterType::Triangle).to_rgba8().into_raw())
}

/// Draw the fallback wallpaper in `crust`, with the Speshell mark in the middle.
pub fn paint_default(crust: [u8; 3], left: [u8; 3], right: [u8; 3], w: u32, h: u32) -> Vec<u8> {
    let mut px: Vec<u8> = std::iter::repeat_n([crust[0], crust[1], crust[2], 255], (w as usize) * (h as usize)).flatten().collect();
    let unit = (h as f32 * 0.16 / 29.0).round().max(1.0).floor();
    let size = unit * 29.0;
    let (x0, y0) = (((w as f32 - size) / 2.0).round(), ((h as f32 - size) / 2.0).round());
    let clamp_x = |v: f32| v.clamp(0.0, w as f32) as u32;
    let clamp_y = |v: f32| v.clamp(0.0, h as f32) as u32;
    let cover = |d: f32| (0.5 - d).clamp(0.0, 1.0);
    let mut blend = |x: u32, y: u32, c: [u8; 3], a: f32| {
        let i = ((y as usize) * (w as usize) + (x as usize)) * 4;
        for k in 0..3 {
            px[i + k] = (px[i + k] as f32 + (c[k] as f32 - px[i + k] as f32) * a).round() as u8;
        }
    };
    let rects: [(f32, f32, f32, f32, [u8; 3]); 6] = [
        (0.0, 2.0, 2.0, 25.0, left),
        (0.0, 2.0, 9.0, 2.0, left),
        (0.0, 25.0, 9.0, 2.0, left),
        (27.0, 2.0, 2.0, 25.0, right),
        (20.0, 2.0, 9.0, 2.0, right),
        (20.0, 25.0, 9.0, 2.0, right),
    ];
    for (rx, ry, rw, rh, c) in rects {
        for y in clamp_y(y0 + ry * unit)..clamp_y(y0 + (ry + rh) * unit) {
            for x in clamp_x(x0 + rx * unit)..clamp_x(x0 + (rx + rw) * unit) {
                blend(x, y, c, 1.0);
            }
        }
    }
    let strokes = [((14.5, 8.0), (14.5, 21.0)), ((8.871, 11.25), (20.129, 17.75)), ((8.871, 17.75), (20.129, 11.25))];
    for y in clamp_y(y0 + 6.0 * unit)..clamp_y(y0 + 23.0 * unit) {
        for x in clamp_x(x0 + 7.0 * unit)..clamp_x(x0 + 22.0 * unit) {
            let (px_, py_) = ((x as f32 + 0.5 - x0) / unit, (y as f32 + 0.5 - y0) / unit);
            let d = strokes
                .iter()
                .map(|&((ax, ay), (bx, by))| {
                    let (dx, dy) = (bx - ax, by - ay);
                    let t = (((px_ - ax) * dx + (py_ - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                    ((px_ - ax - t * dx).powi(2) + (py_ - ay - t * dy).powi(2)).sqrt()
                })
                .fold(f32::MAX, f32::min);
            let a = cover(d * unit - unit);
            if a > 0.0 {
                blend(x, y, right, a);
            }
        }
    }
    px
}

struct Change {
    incoming: Rc<Texture>,
    base: ShaderItem,
    transition: Box<dyn Effect>,
}

impl Effect for Change {
    fn advance(&mut self, dt: f64) {
        self.transition.advance(dt);
    }

    fn render(&mut self, frame: &mut Frame) {
        self.base.set_rect(0.0, 0.0, frame.size.0, frame.size.1).set_texture("source", &self.incoming, false);
        frame.draw(&mut [&mut self.base]);
        if !self.transition.finished() {
            self.transition.render(frame);
        }
    }

    fn animating(&self) -> bool {
        !self.transition.finished()
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.transition.set_frame_rate(fps);
    }

    fn finished(&self) -> bool {
        self.transition.finished()
    }
}

/// The old picture fading out, for a theme without effects.
pub struct Fade {
    outgoing: Texture,
    item: ShaderItem,
    clock: fx::clock::EffectClock,
}

impl Fade {
    pub fn new(outgoing: Texture, clock: fx::clock::EffectClock) -> Fade {
        Fade { outgoing, item: ShaderItem::new("copy.frag"), clock }
    }
}

impl Effect for Fade {
    fn advance(&mut self, dt: f64) {
        self.clock.advance(dt);
    }

    fn render(&mut self, frame: &mut Frame) {
        let t = (self.clock.clock / FADE).min(1.0) as f32;
        self.item.opacity = 1.0 - t * t * (3.0 - 2.0 * t);
        self.item.set_rect(0.0, 0.0, frame.size.0, frame.size.1).set_texture("source", &self.outgoing, false);
        frame.draw(&mut [&mut self.item]);
    }

    fn animating(&self) -> bool {
        !self.finished()
    }

    fn finished(&self) -> bool {
        self.clock.clock >= FADE
    }
}

struct Screen {
    output: String,
    window: WallpaperWindow,
    picture: Rc<RefCell<fx::Picture<Option<Change>>>>,
    _handle: HostHandle,
    asked: Cell<u64>,
    waiting: Cell<bool>,
    failed: Cell<bool>,
    shown: Cell<bool>,
}

impl Screen {
    fn covered(&self) -> bool {
        self.failed.get() || (!self.waiting.get() && self.picture.borrow().drawn)
    }

    fn ended(&self) -> bool {
        self.failed.get() || (!self.waiting.get() && self.picture.borrow().effect.finished())
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let mut p = self.picture.borrow_mut();
        p.effect = None;
        p.release();
        drop(p);
        let _ = self.window.hide();
        platform::release(self.window.window());
    }
}

thread_local! {
    static SHOWN: RefCell<Option<Source>> = const { RefCell::new(None) };
    static SCREENS: RefCell<Vec<Rc<Screen>>> = const { RefCell::new(Vec::new()) };
    static PENDING: RefCell<Option<Source>> = const { RefCell::new(None) };
    static ASKED: Cell<u64> = const { Cell::new(0) };
    static SAFETY: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
    static STARTED: Cell<bool> = const { Cell::new(false) };
}

fn start() {
    if STARTED.replace(true) {
        return;
    }
    // Screen::drop uses Slint and the renderer. Release transition windows
    // before the event loop tears down their thread-local state.
    platform::on_exit(|| {
        SAFETY.set(None);
        SCREENS.with(|s| s.borrow_mut().clear());
    });
    platform::on_wallpaper_shown(|output| {
        if let Some(screen) = screen(output) {
            screen.shown.set(true);
        }
        settle();
    });
    platform::on_outputs_changed(|| {
        let outputs: Vec<String> = platform::outputs().into_iter().map(|o| o.0).collect();
        SCREENS.with(|s| s.borrow_mut().retain(|s| outputs.contains(&s.output)));
        settle();
    });
}

fn screen(output: &str) -> Option<Rc<Screen>> {
    SCREENS.with(|s| s.borrow().iter().find(|s| s.output == output).cloned())
}

/// Shows `source` on every screen, playing a transition unless `instant`, no effects, or speed is 0.
pub fn show(source: Option<Source>, effects: Option<fx::Theme>, palette: &fx::palette::Palette, instant: bool, force: bool) {
    start();
    let was = SHOWN.with(|s| s.replace(source.clone()));
    if !force && was == source {
        return;
    }
    let speed = settings::get().appearance.wallpaper_transition_speed as f32;
    let plays = !instant && speed > 0.0 && fx::host::frame_rate().is_some() && crate::themes::effects_can_draw() && was.is_some() && source.is_some();
    let (Some(source), true) = (source.clone(), plays) else {
        end_all();
        platform::set_wallpaper(source.map(|s| s.paint()));
        return;
    };
    let was = was.expect("plays");
    let asked = ASKED.get() + 1;
    ASKED.set(asked);
    PENDING.set(Some(source.clone()));
    let outputs: Vec<String> = platform::outputs().into_iter().map(|o| o.0).collect();
    SCREENS.with(|s| s.borrow_mut().retain(|s| outputs.contains(&s.output)));
    for output in outputs {
        let screen = screen(&output).unwrap_or_else(|| {
            let made = make_screen(&output);
            SCREENS.with(|s| s.borrow_mut().push(made.clone()));
            made
        });
        screen.asked.set(asked);
        screen.waiting.set(true);
        screen.failed.set(false);
        let (w, h) = platform::screen_size(Some(&output));
        let scale = platform::scale_of(&output);
        let (pw, ph) = ((w as f64 * scale).round().max(1.0) as u32, (h as f64 * scale).round().max(1.0) as u32);
        let frozen = screen.picture.borrow().effect.is_some();
        let outgoing = (!frozen).then(|| was.clone());
        let (incoming, palette) = (source.clone(), *palette);
        std::thread::spawn(move || {
            let old = outgoing.map(|s| s.pixels(pw, ph));
            let new = incoming.pixels(pw, ph);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(screen) = self::screen(&output).filter(|s| s.asked.get() == asked) else { return };
                let (Some(new), Some(old)) = (new, old.unwrap_or(Some(Vec::new()))) else {
                    return finish(&screen);
                };
                gl::make_current();
                let gpu = gpu();
                let outgoing = if old.is_empty() { screen.picture.borrow().snapshot() } else { Some(gpu.texture_rgba(&old, pw, ph)) };
                let Some(outgoing) = outgoing else { return finish(&screen) };
                let incoming = Rc::new(gpu.texture_rgba(&new, pw, ph));
                drop(new);
                let size = (w as f32, h as f32);
                let clock = fx::clock::EffectClock::new(fx::host::frame_rate().unwrap_or(0), speed);
                let transition: Box<dyn Effect> = match effects {
                    Some(theme) => {
                        gpu.prewarm_theme(theme.id());
                        theme.wallpaper_transition(&palette, size.0, size.1, outgoing, &incoming, clock)
                    }
                    None => Box::new(Fade::new(outgoing, clock)),
                };
                let mut p = screen.picture.borrow_mut();
                p.effect = Some(Change { incoming, base: ShaderItem::new("copy.frag").blending(false), transition });
                p.drawn = false;
                drop(p);
                screen.waiting.set(false);
                if !screen.window.window().is_visible() {
                    let _ = screen.window.show();
                }
                screen.window.window().request_redraw();
            });
        });
    }
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::SingleShot, Duration::from_secs_f32(5.0 / speed.max(0.05)), move || {
        if ASKED.get() == asked {
            end_all();
        }
    });
    SAFETY.set(Some(timer));
    settle();
}

fn finish(screen: &Screen) {
    screen.waiting.set(false);
    screen.failed.set(true);
    settle();
}

fn make_screen(output: &str) -> Rc<Screen> {
    let spec = LayerSpec {
        namespace: "speshell-wallpaper".into(),
        layer: Layer::Background,
        anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
        exclusive_zone: -1,
        keyboard: KeyboardInteractivity::None,
        input: false,
        output: Some(output.to_string()),
        ..LayerSpec::default()
    };
    let window = platform::with_spec(spec, || WallpaperWindow::new().expect("wallpaper window"));
    let shows = window.as_weak();
    let picture = Rc::new(RefCell::new(
        fx::Picture::new(None, move |image| {
            if let Some(w) = shows.upgrade() {
                w.set_picture(image);
            }
        })
        .opaque(),
    ));
    let fits = window.as_weak();
    let mut last = (false, false);
    let handle = fx::host::attach(
        window.window(),
        picture.clone(),
        move |p| {
            if let Some(w) = fits.upgrade() {
                let scale = w.window().scale_factor();
                let size = w.window().size().to_logical(scale);
                p.fit(size.width, size.height, scale);
            }
        },
        move |p| {
            let now = (p.drawn, p.effect.finished());
            if now != last {
                last = now;
                slint::Timer::single_shot(Duration::ZERO, settle);
            }
        },
        redraw_visible(window.as_weak()),
    );
    Rc::new(Screen {
        output: output.to_string(),
        window,
        picture,
        _handle: handle,
        asked: Cell::new(0),
        waiting: Cell::new(true),
        failed: Cell::new(false),
        shown: Cell::new(false),
    })
}

fn settle() {
    let screens = SCREENS.with(|s| s.borrow().clone());
    if screens.iter().all(|s| s.covered())
        && let Some(source) = PENDING.take()
    {
        platform::set_wallpaper(Some(source.paint()));
        screens.iter().for_each(|s| s.shown.set(false));
    }
    if PENDING.with(|p| p.borrow().is_some()) {
        return;
    }
    SCREENS.with(|s| s.borrow_mut().retain(|s| !(s.ended() && s.shown.get())));
    if SCREENS.with(|s| s.borrow().is_empty()) {
        SAFETY.set(None);
        if crate::themes::effects_can_draw() {
            gl::make_current();
            gpu().collect();
        }
    }
}

fn end_all() {
    if let Some(source) = PENDING.take() {
        platform::set_wallpaper(Some(source.paint()));
    }
    SCREENS.with(|s| s.borrow_mut().clear());
    SAFETY.set(None);
}

pub fn playing() -> usize {
    SCREENS.with(|s| s.borrow().len())
}
