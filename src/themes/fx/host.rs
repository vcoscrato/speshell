//! An effect drawn into a Slint image or directly over the finished window. Before each frame of its
//! window, outside Slint's drawing, the host brings it up to date with the window, it steps, and the
//! host updates the window from it. While it animates, frames come at the display's rate, or at the
//! power mode's frame rate from a timer whose ticks alone step it.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use chrono::Timelike;

use crate::themes::fx::{Effect, Frame, Texture, Theme, gpu, item::ShaderItem, palette::Palette, stage::Face};

pub type ClockFace = Picture<Option<Face>>;

impl ClockFace {
    /// Theme changes clear the old face. Resizing only needs a new face when the logical dial size changes.
    pub fn update_clock(&mut self, theme: Theme, palette: &Palette, size: f32, scale: f32, awake: bool) {
        if self.effect.as_ref().is_some_and(|face| face.size != size) {
            self.effect = None;
        }
        let face = self.effect.get_or_insert_with(|| theme.clock_face(palette, 0.0, 0.0, size));
        let now = chrono::Local::now();
        face.time.set_time(now.hour() as i32, now.minute() as i32, now.second() as i32);
        face.time.set_running(awake && frame_rate().is_some());
        self.fit(size, size, scale);
    }
}

/// Hosts a themed clock face on `window`, rebuilding or clearing it whenever `want` changes.
pub fn attach_clock_face<W: slint::ComponentHandle + 'static>(
    window: &W,
    set_face: impl Fn(&W, slint::Image) + 'static,
    mut want: impl FnMut(&W) -> Option<(Theme, Palette, f32, bool)> + 'static,
    showing: impl Fn(&W) -> bool + 'static,
) -> (Rc<RefCell<ClockFace>>, HostHandle) {
    let (w1, w2, w3, showing) = (window.as_weak(), window.as_weak(), window.as_weak(), Rc::new(showing));
    let picture: Rc<RefCell<ClockFace>> = Rc::new(RefCell::new(Picture::new(None, move |img| {
        if let Some(w) = w1.upgrade() {
            set_face(&w, img);
        }
    })));
    let (mut made, show_cb) = (None, showing.clone());
    let handle = attach(
        window.window(),
        picture.clone(),
        move |p| {
            let Some(w) = w2.upgrade().filter(|w| show_cb(w)) else { return };
            let Some((theme, palette, size, awake)) = want(&w).filter(|(_, _, s, _)| *s > 0.0) else {
                (p.effect, made) = (None, None);
                return;
            };
            if made != Some((theme, palette)) {
                (made, p.effect) = (Some((theme, palette)), None);
            }
            p.update_clock(theme, &palette, size, w.window().scale_factor(), awake);
        },
        |_| {},
        move || {
            w3.upgrade().is_some_and(|w| {
                let vis = w.window().is_visible() && showing(&w);
                if vis {
                    w.window().request_redraw();
                }
                vis
            })
        },
    );
    (picture, handle)
}

/// Shared timer pacer for capped-FPS animation loops (`attach` and live control knobs).
#[derive(Default)]
pub struct Pacer {
    ticked: Rc<Cell<bool>>,
    timer: slint::Timer,
}

impl Pacer {
    pub fn take_tick(&self) -> bool {
        self.ticked.replace(false)
    }

    pub fn stop(&self) {
        self.timer.stop();
    }

    /// Updates pacing for `animating` at `rate`; returns whether display-rate frames are wanted.
    pub fn update(&self, animating: bool, rate: Option<u32>, on_tick: impl Fn() -> bool + 'static) -> bool {
        let fps = rate.unwrap_or(0);
        if animating && fps > 0 {
            let interval = Duration::from_secs_f64(1.0 / fps as f64);
            if !(self.timer.running() && self.timer.interval() == interval) {
                let ticked = self.ticked.clone();
                self.timer.start(slint::TimerMode::Repeated, interval, move || {
                    if on_tick() {
                        ticked.set(true);
                    }
                });
            }
        } else {
            self.timer.stop();
        }
        animating && fps == 0
    }
}

/// Requests a redraw on `weak` when visible; returns whether it was visible.
pub fn redraw_visible<W: slint::ComponentHandle + 'static>(weak: slint::Weak<W>) -> impl Fn() -> bool {
    move || {
        weak.upgrade().is_some_and(|w| {
            let shown = w.window().is_visible();
            if shown {
                w.window().request_redraw();
            }
            shown
        })
    }
}

type Hosted = Rc<RefCell<Vec<Rc<RefCell<dyn Drawn>>>>>;

thread_local! {
    static CAPTURING: Cell<bool> = const { Cell::new(false) };
    static FRAME_RATE: Cell<Option<u32>> = const { Cell::new(Some(0)) };
    static HOSTS: RefCell<Vec<(std::rc::Weak<crate::platform::LayerWindow>, Hosted)>> = const { RefCell::new(Vec::new()) };
}

trait Drawn {
    fn draw(&mut self, after_slint: bool);
}

impl<E: Effect> Drawn for Picture<E> {
    fn draw(&mut self, after_slint: bool) {
        if self.show.is_none() == after_slint {
            Picture::draw(self);
        }
    }
}

fn hosted(window: &slint::Window) -> Hosted {
    let adapter = crate::platform::adapter_of(window);
    HOSTS.with(|hosts| {
        let mut hosts = hosts.borrow_mut();
        hosts.retain(|(w, _)| w.strong_count() > 0);
        if let Some(a) = &adapter
            && let Some((_, list)) = hosts.iter().find(|(w, _)| std::ptr::eq(w.as_ptr(), Rc::as_ptr(a)))
        {
            return list.clone();
        }
        let list: Hosted = Rc::default();
        let drawn = list.clone();
        let _ = window.set_rendering_notifier(move |state, _| {
            if CAPTURING.get() {
                return;
            }
            let after_slint = match state {
                slint::RenderingState::BeforeRendering => false,
                slint::RenderingState::AfterRendering => true,
                _ => return,
            };
            for picture in drawn.borrow().iter() {
                picture.borrow_mut().draw(after_slint);
            }
        });
        if let Some(a) = adapter {
            hosts.push((Rc::downgrade(&a), list.clone()));
        }
        list
    })
}

/// The power mode's frames per second for effects (0: every display frame), or None for none.
pub fn set_frame_rate(fps: Option<u32>) {
    FRAME_RATE.set(fps);
}

pub fn frame_rate() -> Option<u32> {
    FRAME_RATE.get()
}

/// Runs `f` (a snapshot of a window) with effects left out of the frames it draws.
pub fn without_effects<T>(f: impl FnOnce() -> T) -> T {
    CAPTURING.set(true);
    let r = f();
    CAPTURING.set(false);
    r
}

pub struct Picture<E: Effect> {
    pub effect: E,
    show: Option<Box<dyn Fn(slint::Image)>>,
    target: Option<Texture>,
    opaque: bool,
    size: (f32, f32),
    scale: f32,
    last: Option<Instant>,
    pub drawn: bool,
}

impl<E: Effect> Picture<E> {
    pub fn new(effect: E, show: impl Fn(slint::Image) + 'static) -> Self {
        Self { show: Some(Box::new(show)), ..Self::overlay(effect) }
    }

    pub fn overlay(effect: E) -> Self {
        Picture { effect, show: None, target: None, opaque: false, size: (0.0, 0.0), scale: 1.0, last: None, drawn: false }
    }

    pub fn opaque(mut self) -> Self {
        self.opaque = true;
        self
    }

    /// A copy of what it last drew, as a texture of its size; None before its first frame.
    pub fn snapshot(&self) -> Option<Texture> {
        let target = self.target.as_ref().filter(|_| self.drawn)?;
        let gpu = gpu();
        let copy = gpu.layer(target.width, target.height, true);
        let saved = gpu.save();
        let mut blit = ShaderItem::new("copy.frag").blending(false);
        blit.set_rect(0.0, 0.0, self.size.0, self.size.1).set_texture("source", target, false);
        Frame::new(&gpu, &copy, self.size, self.scale).draw(&mut [&mut blit]);
        gpu.restore(saved);
        Some(copy)
    }

    /// Sizes the picture in logical px, making its texture if needed. True if the size changed.
    pub fn fit(&mut self, width: f32, height: f32, scale: f32) -> bool {
        if (width, height, scale) == (self.size.0, self.size.1, self.scale) {
            return false;
        }
        self.size = (width, height);
        self.scale = scale;
        if self.target.is_some() {
            self.free();
        }
        let Some(show) = &self.show else { return true };
        let (w, h) = ((width * scale).round() as u32, (height * scale).round() as u32);
        let t = self.target.insert(gpu().layer(w, h, true));
        // SAFETY: the texture is the shell's context's, and `free` swaps the image out of
        // the window before it deletes the texture.
        let image = unsafe { slint::BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(t.id.0, (t.width, t.height).into()) }
            .origin(slint::BorrowedOpenGLTextureOrigin::TopLeft)
            .build();
        show(image);
        true
    }

    fn free(&mut self) {
        if let Some(show) = &self.show {
            show(slint::Image::default());
        }
        crate::platform::gl::make_current();
        self.target = None;
        self.drawn = false;
        gpu().collect();
    }

    pub fn release(&mut self) {
        self.free();
        self.size = (0.0, 0.0);
        self.last = None;
    }

    pub fn step(&mut self, first: f64) {
        let now = Instant::now();
        let dt = self.last.map_or(first, |t| (now - t).as_secs_f64());
        self.last = Some(now);
        self.effect.advance(dt);
    }

    pub fn pause(&mut self) {
        self.last = None;
    }

    fn draw(&mut self) {
        if self.size.0 <= 0.0 || self.size.1 <= 0.0 {
            return;
        }
        let gpu = gpu();
        gpu.collect();
        let saved = gpu.save();
        let mut frame = match &self.target {
            Some(target) => Frame::new(&gpu, target, self.size, self.scale),
            None => Frame::overlay(&gpu, &saved, self.size, self.scale),
        };
        self.effect.render(&mut frame);
        if !frame.cleared {
            frame.draw(&mut []);
        }
        if !self.opaque
            && let Some(target) = &self.target
        {
            gpu.unpremultiply(&mut frame, target, self.size);
        }
        gpu.restore(saved);
        self.drawn = true;
    }
}

/// Keeps an attached picture's timer alive while held.
pub type HostHandle = Rc<Pacer>;

/// Shows `picture` in `window`, stepping and pacing it according to the active power mode.
pub fn attach<E: Effect + 'static>(
    window: &slint::Window,
    picture: Rc<RefCell<Picture<E>>>,
    mut prepare: impl FnMut(&mut Picture<E>) + 'static,
    mut follow: impl FnMut(&mut Picture<E>) + 'static,
    redraw: impl Fn() -> bool + 'static,
) -> HostHandle {
    let pacer = Rc::new(Pacer::default());
    hosted(window).borrow_mut().push(picture.clone());
    let redraw = Rc::new(redraw);
    let weak = Rc::downgrade(&pacer);
    crate::platform::add_frame_hook(window, move || {
        let rate = FRAME_RATE.get();
        let ticked = weak.upgrade().is_some_and(|p| p.take_tick());
        let animating = {
            let mut p = picture.borrow_mut();
            if let Some(fps) = rate {
                p.effect.set_frame_rate(fps);
            }
            prepare(&mut p);
            match rate {
                Some(0) => p.step(0.0),
                Some(fps) if ticked => p.step(1.0 / fps as f64),
                _ => {}
            }
            follow(&mut p);
            let active = rate.is_some() && p.effect.animating();
            if !active {
                p.pause();
            }
            active
        };
        let Some(pacer) = weak.upgrade() else { return false };
        let (redraw, picture, weak) = (redraw.clone(), picture.clone(), weak.clone());
        pacer.update(animating, rate, move || {
            if redraw() {
                true
            } else {
                picture.borrow_mut().pause();
                if let Some(p) = weak.upgrade() {
                    p.stop();
                }
                false
            }
        })
    });
    pacer
}
