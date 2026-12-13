//! The desktop's wallpaper: the theme's picture (or one of the user's, from a folder of
//! pictures in their themes folder), scaled and cropped to cover each screen, or for a theme
//! without one Speshell's default, the mark on the theme's darkest color. A change plays
//! live on every screen as WallpaperView plays it: the incoming theme's transition carries
//! the old picture away over the new one (a short fade for a theme without effects), in a
//! window over the still wallpaper that goes, with what it drew, once the still below shows
//! the new picture. Nothing of it runs between changes.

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
use crate::themes::fx::{self, Effect, Frame, Texture, gpu, item::ShaderItem};

/// How long the fade takes, for a theme without effects (Theme.animDurationSlow).
const FADE: f64 = 0.35;

/// What a wallpaper shows: a picture, or Speshell's default in a theme's colors.
#[derive(Clone, PartialEq)]
pub enum Source {
    File(PathBuf),
    /// The default wallpaper's crust, and its mark's left and right colors.
    Default([u8; 3], [u8; 3], [u8; 3]),
}

impl Source {
    /// The default wallpaper in a palette: the mark in surface2 and an opaque tint of the
    /// accent, so its overlapping strokes show no seams.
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
    let image = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let (iw, ih) = (image.width(), image.height());
    let scale = (w as f32 / iw as f32).max(h as f32 / ih as f32);
    let (cw, ch) = (((w as f32 / scale).round() as u32).clamp(1, iw), ((h as f32 / scale).round() as u32).clamp(1, ih));
    let cropped = image.crop_imm((iw - cw) / 2, (ih - ch) / 2, cw, ch);
    drop(image);
    Some(cropped.resize_exact(w, h, image::imageops::FilterType::Triangle).to_rgba8().into_raw())
}

/// Draw the fallback wallpaper in `crust`, with the Speshell mark in the middle, a sixth of the
/// height on its 29-unit grid; its brackets in `left` and `right`, its asterisk's three
/// round-capped strokes in `right`.
pub fn paint_default(crust: [u8; 3], left: [u8; 3], right: [u8; 3], w: u32, h: u32) -> Vec<u8> {
    let mut px: Vec<u8> = std::iter::repeat_n([crust[0], crust[1], crust[2], 255], (w * h) as usize).flatten().collect();
    let unit = ((h as f32 * 0.16 / 29.0).round().max(1.0)).floor();
    let size = unit * 29.0;
    let (x0, y0) = (((w as f32 - size) / 2.0).round(), ((h as f32 - size) / 2.0).round());
    // Coverage of a pixel by a shape, from its signed distance (negative inside).
    let cover = |d: f32| (0.5 - d).clamp(0.0, 1.0);
    let mut blend = |x: u32, y: u32, c: [u8; 3], a: f32| {
        let i = ((y * w + x) * 4) as usize;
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
        let (ax, ay) = ((x0 + rx * unit) as u32, (y0 + ry * unit) as u32);
        for y in ay..(ay + (rh * unit) as u32).min(h) {
            for x in ax..(ax + (rw * unit) as u32).min(w) {
                blend(x, y, c, 1.0);
            }
        }
    }
    let strokes = [((14.5, 8.0), (14.5, 21.0)), ((8.871, 11.25), (20.129, 17.75)), ((8.871, 17.75), (20.129, 11.25))];
    let half = unit;
    let (bx0, by0) = ((x0 + 7.0 * unit) as u32, (y0 + 6.0 * unit) as u32);
    let (bx1, by1) = (((x0 + 22.0 * unit) as u32).min(w), ((y0 + 23.0 * unit) as u32).min(h));
    for y in by0..by1 {
        for x in bx0..bx1 {
            let (px_, py_) = ((x as f32 + 0.5 - x0) / unit, (y as f32 + 0.5 - y0) / unit);
            let d = strokes
                .iter()
                .map(|&((ax, ay), (bx, by))| {
                    let (dx, dy) = (bx - ax, by - ay);
                    let t = (((px_ - ax) * dx + (py_ - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                    ((px_ - ax - t * dx).powi(2) + (py_ - ay - t * dy).powi(2)).sqrt()
                })
                .fold(f32::MAX, f32::min);
            let a = cover(d * unit - half);
            if a > 0.0 {
                blend(x, y, right, a);
            }
        }
    }
    px
}

/// A change on one screen: the new picture, copied in beneath the transition that carries
/// the old one away.
struct Change {
    incoming: Texture,
    base: ShaderItem,
    transition: Box<dyn Effect>,
    size: (f32, f32),
}

impl Effect for Change {
    fn advance(&mut self, dt: f64) {
        self.transition.advance(dt);
    }

    fn render(&mut self, frame: &mut Frame) {
        self.base.set_rect(0.0, 0.0, self.size.0, self.size.1).set_texture("source", &self.incoming, false);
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
    size: (f32, f32),
}

impl Fade {
    pub fn new(outgoing: Texture, size: (f32, f32), clock: fx::clock::EffectClock) -> Fade {
        Fade { outgoing, item: ShaderItem::new("copy.frag"), clock, size }
    }
}

impl Effect for Fade {
    fn advance(&mut self, dt: f64) {
        self.clock.advance(dt);
    }

    fn render(&mut self, frame: &mut Frame) {
        let t = (self.clock.clock / FADE).min(1.0) as f32;
        self.item.opacity = 1.0 - t * t * (3.0 - 2.0 * t);
        self.item.set_rect(0.0, 0.0, self.size.0, self.size.1).set_texture("source", &self.outgoing, false);
        frame.draw(&mut [&mut self.item]);
    }

    fn animating(&self) -> bool {
        !self.finished()
    }

    fn finished(&self) -> bool {
        self.clock.clock >= FADE
    }
}

/// One screen's window while a change plays on it.
struct Screen {
    output: String,
    window: WallpaperWindow,
    picture: Rc<RefCell<fx::Picture<Option<Change>>>>,
    _timer: Rc<slint::Timer>,
    /// The change asked for last, and whether it is still being made: a decode for an
    /// earlier one is dropped, and until it is in, the screen waits.
    asked: Cell<u64>,
    waiting: Cell<bool>,
    /// It could not be made: the still shows the new picture at once.
    failed: Cell<bool>,
    /// The still below shows the wallpaper last set.
    shown: Cell<bool>,
}

impl Screen {
    /// Its window shows the change, covering the still below.
    fn covered(&self) -> bool {
        self.failed.get() || (!self.waiting.get() && self.picture.borrow().frames > 0)
    }

    fn ended(&self) -> bool {
        self.failed.get() || (!self.waiting.get() && self.picture.borrow().effect.finished())
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let mut p = self.picture.borrow_mut();
        p.release();
        p.effect = None;
        drop(p);
        let _ = self.window.hide();
        platform::release(self.window.window());
    }
}

thread_local! {
    /// What the stills show, or are about to.
    static SHOWN: RefCell<Option<Source>> = const { RefCell::new(None) };
    static SCREENS: RefCell<Vec<Rc<Screen>>> = const { RefCell::new(Vec::new()) };
    /// The source the stills are to show once every screen is covered, or None once asked.
    static PENDING: RefCell<Option<Source>> = const { RefCell::new(None) };
    static ASKED: Cell<u64> = const { Cell::new(0) };
    static SAFETY: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
    static STARTED: Cell<bool> = const { Cell::new(false) };
    /// Told with an output's name when the still there shows the wallpaper last set.
    static WATCHERS: RefCell<Vec<OnShown>> = const { RefCell::new(Vec::new()) };
}

type OnShown = Rc<dyn Fn(&str)>;

/// Runs `f` with an output's name each time the still wallpaper there shows the last one set.
pub fn on_shown(f: impl Fn(&str) + 'static) {
    WATCHERS.with(|w| w.borrow_mut().push(Rc::new(f)));
}

fn start() {
    if STARTED.replace(true) {
        return;
    }
    platform::on_wallpaper_shown(|output| {
        if let Some(screen) = screen(output) {
            screen.shown.set(true);
        }
        settle();
        for f in WATCHERS.with(|w| w.borrow().clone()) {
            f(output);
        }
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

/// Shows `source` on every screen. With `effects` (the incoming theme's, None for a fade)
/// and motion, it plays there, but on `placed`, the screen already showing it (as the
/// theme gallery does); otherwise, or with `instant`, the still changes in place.
pub fn show(source: Option<Source>, effects: Option<fx::Theme>, palette: &fx::palette::Palette, instant: bool, placed: Option<&str>) {
    start();
    let was = SHOWN.with(|s| s.replace(source.clone()));
    if was == source {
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
    let outputs: Vec<String> = platform::outputs().into_iter().map(|o| o.0).filter(|o| Some(o.as_str()) != placed).collect();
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
        // A change already playing there goes from the frame it shows.
        let frozen = screen.picture.borrow().effect.is_some();
        let outgoing = if frozen { None } else { Some(was.clone()) };
        let (incoming, palette) = (source.clone(), *palette);
        std::thread::spawn(move || {
            let old = outgoing.map(|s| s.pixels(pw, ph));
            let new = incoming.pixels(pw, ph);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(screen) = screen_asked(&output, asked) else { return };
                let (Some(new), Some(old)) = (new, old.unwrap_or(Some(Vec::new()))) else {
                    return finish(&screen);
                };
                gl::make_current();
                let gpu = gpu();
                let outgoing = if old.is_empty() { screen.picture.borrow().snapshot() } else { Some(gpu.texture_rgba(&old, pw, ph)) };
                let Some(outgoing) = outgoing else { return finish(&screen) };
                let size = (w as f32, h as f32);
                let clock = fx::clock::EffectClock::new(fx::host::frame_rate().unwrap_or(0), speed);
                let transition: Box<dyn Effect> = match effects {
                    Some(theme) => theme.wallpaper_transition(&palette, size.0, size.1, outgoing, || gpu.texture_rgba(&new, pw, ph), clock),
                    None => Box::new(Fade::new(outgoing, size, clock)),
                };
                // Its programs built now, not in its first frame, which would then stall.
                gpu.prewarm();
                let mut base = ShaderItem::new("copy.frag");
                base.blending = false;
                let incoming = gpu.texture_rgba(&new, pw, ph);
                drop(new);
                let mut p = screen.picture.borrow_mut();
                p.effect = Some(Change { incoming, base, transition, size });
                p.frames = 0;
                p.request();
                drop(p);
                screen.waiting.set(false);
                if !screen.window.window().is_visible() {
                    let _ = screen.window.show();
                }
                screen.window.window().request_redraw();
            });
        });
    }
    // However it goes, it is over after 5 s at the speed's pace.
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::SingleShot, Duration::from_secs_f32(5.0 / speed.max(0.05)), move || {
        if ASKED.get() == asked {
            end_all();
        }
    });
    SAFETY.set(Some(timer));
    settle();
}

fn screen_asked(output: &str, asked: u64) -> Option<Rc<Screen>> {
    screen(output).filter(|s| s.asked.get() == asked)
}

/// A screen whose change can't play shows the still at once.
fn finish(screen: &Screen) {
    screen.waiting.set(false);
    screen.failed.set(true);
    settle();
}

fn make_screen(output: &str) -> Rc<Screen> {
    let spec = LayerSpec {
        namespace: "speshell-wallpaper".into(),
        // Keep the transition with the still wallpaper, below the bar.
        layer: Layer::Background,
        anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
        exclusive_zone: -1,
        keyboard: KeyboardInteractivity::None,
        input: false,
        output: Some(output.to_string()),
        ..LayerSpec::default()
    };
    let window = platform::with_spec(spec, || WallpaperWindow::new().expect("wallpaper window"));
    let picture = Rc::new(RefCell::new(
        fx::Picture::new(None, {
            let window = window.as_weak();
            move |image| {
                if let Some(w) = window.upgrade() {
                    w.set_picture(image);
                }
            }
        })
        .opaque(),
    ));
    let timer = fx::host::attach(
        window.window(),
        picture.clone(),
        {
            let window = window.as_weak();
            move |p| {
                if let Some(w) = window.upgrade() {
                    let size = w.window().size().to_logical(w.window().scale_factor());
                    p.fit(size.width, size.height, w.window().scale_factor());
                }
            }
        },
        {
            // Its first frame drawn, or its end: the changes move along.
            let mut last = (false, false);
            move |p| {
                let now = (p.frames > 0, p.effect.finished());
                if now != last {
                    last = now;
                    slint::Timer::single_shot(Duration::ZERO, settle);
                }
            }
        },
        {
            let window = window.as_weak();
            move || {
                window.upgrade().is_some_and(|w| {
                    let showing = w.window().is_visible();
                    if showing {
                        w.window().request_redraw();
                    }
                    showing
                })
            }
        },
    );
    Rc::new(Screen {
        output: output.to_string(),
        window,
        picture,
        _timer: timer,
        asked: Cell::new(0),
        waiting: Cell::new(true),
        failed: Cell::new(false),
        shown: Cell::new(false),
    })
}

/// Moves the changes along: once every screen's window covers its still, the stills take the
/// new picture; a screen whose transition has ended goes once its still shows it.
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

/// Ends every change at once: the stills take the picture, and the windows go.
fn end_all() {
    if let Some(source) = PENDING.take() {
        platform::set_wallpaper(Some(source.paint()));
    }
    SCREENS.with(|s| s.borrow_mut().clear());
    SAFETY.set(None);
}

/// The changes playing, for `msg theme`'s report.
pub fn playing() -> usize {
    SCREENS.with(|s| s.borrow().len())
}
