//! An effect drawn into a Slint image or directly over the finished window. Before each frame of its
//! window, outside Slint's drawing, the host brings it up to date with the window, it steps, and the
//! host updates the window from it. While it animates, frames come at the display's rate, or at the
//! power mode's frame rate from a timer whose ticks alone step it.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use crate::themes::fx::{Effect, Frame, Look, Texture, gpu, gpu::Surface, stage::Face};

/// Where a clock dial sits in its window, in logical px, and its opacity there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Dial {
    x: f32,
    y: f32,
    size: f32,
    opacity: f32,
}

/// The theme's clock face, drawn over its window where Slint last drew the dial.
#[derive(Default)]
pub struct DialFace {
    face: Option<Face>,
    worn: Option<u64>,
    shown: bool,
    dial: Rc<Cell<Dial>>,
}

impl DialFace {
    /// Drops the face until a frame wears the theme again.
    pub fn clear(&mut self) {
        (self.face, self.worn) = (None, None);
    }

    /// Answers the window's `Fx.dial`. Slint reports the dial as it draws it, so the face drawn
    /// over the window right after is where the dial is, as faded. One that comes back needs a frame to go on.
    pub fn reporter<W: slint::ComponentHandle + 'static>(&self, window: &W) -> impl Fn(f32, f32, f32, f32) -> f32 + 'static {
        let (dial, window) = (self.dial.clone(), window.as_weak());
        move |x, y, size, opacity| {
            let was = dial.replace(Dial { x, y, size, opacity });
            if was.size <= 0.0
                && size > 0.0
                && let Some(window) = window.upgrade()
            {
                window.window().request_redraw();
            }
            0.0
        }
    }
}

impl Effect for DialFace {
    fn advance(&mut self, dt: f64) {
        self.face.advance(dt);
    }

    fn render(&mut self, frame: &Frame) {
        let dial = self.dial.get();
        if self.shown
            && dial.size > 0.0
            && let Some(face) = &mut self.face
        {
            (face.x, face.y, face.size, face.opacity) = (dial.x, dial.y, dial.size, dial.opacity);
            face.render(frame);
        }
    }

    fn animating(&self) -> bool {
        self.shown && self.dial.get().size > 0.0 && self.face.animating()
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.face.set_frame_rate(fps);
    }
}

pub type ClockFace = Picture<DialFace>;

/// The local time of day: hours, minutes, seconds. Frames only read the realtime clock; the UTC
/// offset is looked up once a minute, as time zones change on the minute.
fn time_of_day() -> (i32, i32, i32) {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let minute = now.div_euclid(60);
    let offset = match UTC_OFFSET.get() {
        Some((at, offset)) if at == minute => offset,
        _ => {
            let offset = i64::from(crate::clock::now().offset().seconds());
            UTC_OFFSET.set(Some((minute, offset)));
            offset
        }
    };
    let second = (now + offset).rem_euclid(86_400);
    ((second / 3600) as i32, (second / 60 % 60) as i32, (second % 60) as i32)
}

/// Brings `face` to the theme `worn` names, asking `style` for it only when `worn` changes
/// (None: no face), and sets it to the time of day.
fn wear(face: &mut Option<Face>, made: &mut Option<u64>, worn: Option<u64>, style: impl FnOnce() -> Option<Look>, size: f32) {
    if *made != worn {
        *made = worn;
        *face = worn.and_then(|_| style()).map(|look| look.clock_face(0.0, 0.0, size));
    }
    if let Some(face) = face {
        let (hours, minutes, seconds) = time_of_day();
        face.time.set_time(hours, minutes, seconds);
        face.time.set_running(frame_rate().is_some());
    }
}

/// Some drivers compile on the first draw, even after linking: draws the theme's clock face once,
/// as the launcher's sample face is.
pub fn prewarm_clock(look: Look, size: f32) {
    crate::platform::gl::make_current();
    let mut picture = Picture::new(look.clock_face(0.0, 0.0, size), |_| {});
    picture.fit(size, size, 1.0);
    picture.draw();
    picture.release();
}

/// Draws the theme's clock face over `window` while `showing`, where its ClockDial reports
/// itself: the window's `Fx.dial`, which `DialFace::reporter` answers.
pub fn attach_dial<W: slint::ComponentHandle + 'static>(window: &W, showing: impl Fn(&W) -> bool + 'static) -> (Rc<RefCell<ClockFace>>, HostHandle) {
    let picture = Rc::new(RefCell::new(Picture::overlay(DialFace::default())));
    let weak = window.as_weak();
    let handle = attach(
        window.window(),
        picture.clone(),
        move |p| {
            let Some(w) = weak.upgrade() else { return };
            p.effect.shown = showing(&w);
            if !p.effect.shown {
                return;
            }
            p.fit_window(w.window());
            let DialFace { face, worn, .. } = &mut p.effect;
            wear(face, worn, Some(crate::themes::generation()), || crate::themes::active().look(), 0.0);
        },
        |_| {},
    );
    (picture, handle)
}

/// Hosts a clock face `size` logical px square as `window`'s image, through `set_face`: the one
/// `style` gives whenever `worn` changes (None: no face). Its effect draws once a frame.
pub fn attach_clock_image<W: slint::ComponentHandle + 'static>(
    window: &W,
    size: f32,
    set_face: impl Fn(&W, slint::Image) + 'static,
    worn: impl Fn() -> Option<u64> + 'static,
    style: impl Fn() -> Option<Look> + 'static,
) -> HostHandle {
    let (w1, w2) = (window.as_weak(), window.as_weak());
    let picture = Rc::new(RefCell::new(Picture::<Option<Face>>::new(None, move |image| {
        if let Some(w) = w1.upgrade() {
            set_face(&w, image);
        }
    })));
    let mut made = None;
    attach(
        window.window(),
        picture,
        move |p| {
            let Some(w) = w2.upgrade() else { return };
            wear(&mut p.effect, &mut made, worn(), &style, size);
            if p.effect.is_some() {
                p.fit(size, size, w.window().scale_factor());
            } else if p.drawn {
                p.release();
            }
        },
        |_| {},
    )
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
    /// `on_tick` makes the timer's callback, only when the timer starts.
    pub fn update<F: Fn() -> bool + 'static>(&self, animating: bool, rate: Option<u32>, on_tick: impl FnOnce() -> F) -> bool {
        let fps = rate.unwrap_or(0);
        if animating && fps > 0 {
            let interval = Duration::from_secs_f64(1.0 / fps as f64);
            if !(self.timer.running() && self.timer.interval() == interval) {
                let (ticked, on_tick) = (self.ticked.clone(), on_tick());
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

/// The pictures in a window, and Slint's drawing of it, kept while one over it animates.
#[derive(Default)]
struct Hosted {
    pictures: RefCell<Vec<Rc<RefCell<dyn Drawn>>>>,
    beneath: RefCell<Option<Texture>>,
}

thread_local! {
    static CAPTURING: Cell<bool> = const { Cell::new(false) };
    static FRAME_RATE: Cell<Option<u32>> = const { Cell::new(Some(0)) };
    static RESUMED: crate::core::Listeners = crate::core::Listeners::new();
    static HOSTS: RefCell<Vec<(std::rc::Weak<crate::platform::LayerWindow>, Rc<Hosted>)>> = const { RefCell::new(Vec::new()) };
    /// The minute (since the epoch) the local UTC offset was looked up in, and the offset in seconds.
    static UTC_OFFSET: Cell<Option<(i64, i64)>> = const { Cell::new(None) };
}

trait Drawn {
    fn draw(&mut self, after_slint: bool);
    /// Whether it is animating over what Slint drew.
    fn moves_over(&self) -> bool;
}

impl<E: Effect> Drawn for Picture<E> {
    fn draw(&mut self, after_slint: bool) {
        if self.show.is_none() == after_slint {
            Picture::draw(self);
        }
    }

    fn moves_over(&self) -> bool {
        self.show.is_none() && self.last.is_some()
    }
}

impl Hosted {
    fn draw(&self, after_slint: bool) {
        if after_slint {
            self.keep();
        }
        for picture in self.pictures.borrow().iter() {
            picture.borrow_mut().draw(after_slint);
        }
    }

    /// Keeps what Slint just drew into the window while a picture moves over it.
    fn keep(&self) {
        let mut beneath = self.beneath.borrow_mut();
        if !self.pictures.borrow().iter().any(|p| p.borrow().moves_over()) {
            *beneath = None;
            return;
        }
        let gpu = gpu();
        let window = gpu.save();
        let Some(size) = window.window_size() else { return };
        let kept = match beneath.take_if(|t| (t.width, t.height) == size) {
            Some(kept) => kept,
            None => gpu.layer(size.0, size.1, false),
        };
        gpu.copy(window, kept.surface());
        *beneath = Some(kept);
    }
}

/// What is drawn in `window`, when anything is.
fn hosted_by(window: &Rc<crate::platform::LayerWindow>) -> Option<Rc<Hosted>> {
    HOSTS.with_borrow(|hosts| hosts.iter().find(|(w, _)| std::ptr::eq(w.as_ptr(), Rc::as_ptr(window))).map(|(_, hosted)| hosted.clone()))
}

/// Frees what was kept of Slint's drawing in `window`, whose surface goes.
pub fn let_go(window: &Rc<crate::platform::LayerWindow>) {
    if hosted_by(window).is_some_and(|h| h.beneath.take().is_some()) {
        crate::platform::gl::make_current();
        gpu().collect();
    }
}

/// Draws a frame of the effects alone over what Slint last drew in `window`; false when that
/// wasn't kept, so Slint must draw.
pub fn draw_over(window: &Rc<crate::platform::LayerWindow>, target: &crate::platform::gl::Target) -> bool {
    let Some(hosted) = hosted_by(window) else { return false };
    let kept = hosted.beneath.borrow().as_ref().map(|t| (t.surface(), Surface::window((t.width, t.height))));
    let Some((beneath, window)) = kept else { return false };
    let drawn = target.present(|| {
        let gpu = gpu();
        window.bind(&gpu.gl);
        gpu.copy(beneath, window);
        for picture in hosted.pictures.borrow().iter() {
            picture.borrow_mut().draw(true);
        }
    });
    drawn.is_ok()
}

fn hosted(window: &slint::Window) -> Rc<Hosted> {
    let adapter = crate::platform::adapter_of(window);
    HOSTS.with(|hosts| {
        let mut hosts = hosts.borrow_mut();
        hosts.retain(|(w, _)| w.strong_count() > 0);
        if let Some(a) = &adapter
            && let Some((_, list)) = hosts.iter().find(|(w, _)| std::ptr::eq(w.as_ptr(), Rc::as_ptr(a)))
        {
            return list.clone();
        }
        let list: Rc<Hosted> = Rc::default();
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
            drawn.draw(after_slint);
        });
        if let Some(a) = adapter {
            hosts.push((Rc::downgrade(&a), list.clone()));
        }
        list
    })
}

/// The power mode's frames per second for effects (0: every display frame), or None for none.
pub fn set_frame_rate(fps: Option<u32>) {
    if FRAME_RATE.replace(fps).is_none() && fps.is_some() {
        RESUMED.with(|l| l.notify());
    }
}

/// Calls `f` whenever effects resume after the power mode or idling stopped them.
pub fn on_resumed(f: impl Fn() + 'static) {
    RESUMED.with(|l| l.push(f));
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

/// An effect over its window, drawn after Slint, or (from `new`) a Slint image it draws into
/// before, in straight alpha: each pixel of that image must be one draw's.
pub struct Picture<E: Effect> {
    pub effect: E,
    show: Option<Box<dyn Fn(slint::Image)>>,
    target: Option<Texture>,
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
        Picture { effect, show: None, target: None, size: (0.0, 0.0), scale: 1.0, last: None, drawn: false }
    }

    /// What it last drew, drawn again into a premultiplied texture of its size; None before its
    /// first frame.
    pub fn snapshot(&mut self) -> Option<Texture> {
        if !self.drawn || self.size.0 <= 0.0 || self.size.1 <= 0.0 {
            return None;
        }
        let gpu = gpu();
        let copy = gpu.layer((self.size.0 * self.scale).round() as u32, (self.size.1 * self.scale).round() as u32, false);
        let saved = gpu.save();
        self.effect.render(&Frame::new(&gpu, &copy, self.size, self.scale).cleared());
        gpu.restore(saved);
        Some(copy)
    }

    /// Sizes the picture to fill `window`, once that has a size. True if the size changed.
    pub fn fit_window(&mut self, window: &slint::Window) -> bool {
        let scale = window.scale_factor();
        let size = window.size().to_logical(scale);
        size.width > 0.0 && size.height > 0.0 && self.fit(size.width, size.height, scale)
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
        // `free` swaps the image out of the window before it deletes the texture.
        show(self.target.insert(gpu().layer(w, h, true)).image());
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
        self.effect.render(&match &self.target {
            Some(target) => Frame::new(&gpu, target, self.size, self.scale).cleared().straight(),
            None => Frame::overlay(&gpu, saved, self.size, self.scale),
        });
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
) -> HostHandle {
    let pacer = Rc::new(Pacer::default());
    let over = picture.borrow().show.is_none();
    let adapter = crate::platform::adapter_of(window).map(|a| Rc::downgrade(&a)).unwrap_or_default();
    let ask = move || adapter.upgrade().is_some_and(|a| a.ask_frame(over));
    hosted(window).pictures.borrow_mut().push(picture.clone());
    let weak = Rc::downgrade(&pacer);
    crate::platform::add_frame_hook(window, move || {
        let Some(pacer) = weak.upgrade() else { return false };
        let rate = FRAME_RATE.get();
        let ticked = pacer.take_tick();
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
            } else if !over {
                ask();
            }
            active
        };
        // The timer's callback is made only when the timer starts, not every frame.
        pacer.update(animating, rate, || {
            let (ask, picture, weak) = (ask.clone(), picture.clone(), weak.clone());
            move || {
                if ask() {
                    true
                } else {
                    picture.borrow_mut().pause();
                    if let Some(p) = weak.upgrade() {
                        p.stop();
                    }
                    false
                }
            }
        })
    });
    pacer
}
