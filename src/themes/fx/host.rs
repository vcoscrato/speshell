//! An effect drawn into a Slint image or directly over the finished window. Before each frame of its
//! window, outside Slint's drawing, the host brings it up to date with the window, it
//! steps, and the host updates the window from it, so what the window shows follows it in
//! the same frame. While it animates, frames come at the
//! display's rate, or at the power mode's frame rate from a timer whose ticks alone step it.
//! A window hosts any number of pictures, each stepped and drawn in the order attached.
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

/// The pictures a window draws as its frame begins, in the order attached.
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

/// The pictures `window` draws, its rendering notifier set as the first is attached.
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
    // None for an overlay drawn after Slint, with no intermediate image.
    show: Option<Box<dyn Fn(slint::Image)>>,
    target: Option<Texture>,
    straight: ShaderItem,
    /// Covers its window: what it draws needs no turning into straight alpha.
    opaque: bool,
    size: (f32, f32),
    scale: f32,
    last: Option<Instant>,
    pub frames: u32,
    pub draw_time: Duration,
    pub worst: Duration,
    // When the host last asked for the picture, until its first frame is drawn; then how
    // long that frame took to come and to draw.
    requested: Option<Instant>,
    first: Option<(Duration, Duration)>,
}

impl<E: Effect> Picture<E> {
    /// A picture that `show` puts in its window; its texture is made when the host first
    /// fits it to the window.
    pub fn new(effect: E, show: impl Fn(slint::Image) + 'static) -> Self {
        Self { show: Some(Box::new(show)), ..Self::overlay(effect) }
    }

    /// A full-window effect that blends directly over the UI. Both use premultiplied alpha.
    pub fn overlay(effect: E) -> Self {
        let mut straight = ShaderItem::new("unpremultiply.frag");
        straight.blending = false;
        Picture {
            effect,
            show: None,
            target: None,
            straight,
            opaque: false,
            size: (0.0, 0.0),
            scale: 1.0,
            last: None,
            frames: 0,
            draw_time: Duration::ZERO,
            worst: Duration::ZERO,
            requested: None,
            first: None,
        }
    }

    /// A picture whose effect covers it opaquely (a wallpaper), drawn without the pass that
    /// turns premultiplied colors into the straight ones Slint takes, as they are the same.
    pub fn opaque(mut self) -> Self {
        self.opaque = true;
        self
    }

    /// A copy of what it last drew, as a texture of its size; None before it is fitted.
    pub fn snapshot(&self) -> Option<Texture> {
        let target = self.target.as_ref()?;
        let gpu = gpu();
        let copy = gpu.layer(target.width, target.height, true);
        let saved = gpu.save();
        let mut blit = ShaderItem::new("copy.frag");
        blit.blending = false;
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
        // Half floats: the straight alpha `draw` leaves keeps light brighter than its alpha
        // above 1, and FemtoVG multiplies it back by the alpha unclamped.
        let t = self.target.insert(gpu().layer(w, h, true));
        // SAFETY: the texture is the shell's context's, and `free` swaps the image out of
        // the window before it deletes the texture.
        let image = unsafe { slint::BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(t.id.0, (t.width, t.height).into()) }
            .origin(slint::BorrowedOpenGLTextureOrigin::TopLeft)
            .build();
        show(image);
        true
    }

    /// Takes the image out of the window and deletes the texture.
    fn free(&mut self) {
        if let Some(show) = &self.show {
            show(slint::Image::default());
        }
        crate::platform::gl::make_current();
        self.target = None;
        gpu().collect();
    }

    /// Frees the texture, until the host fits the picture again; the next step starts anew.
    pub fn release(&mut self) {
        self.free();
        self.size = (0.0, 0.0);
        self.last = None;
    }

    /// The host asks for the picture: the report times its first frame from now.
    pub fn request(&mut self) {
        self.requested = Some(Instant::now());
    }

    /// Steps the effect by the real time since its last step, or by `first` for its first.
    pub fn step(&mut self, first: f64) {
        let now = Instant::now();
        let dt = self.last.map_or(first, |t| (now - t).as_secs_f64());
        self.last = Some(now);
        self.effect.advance(dt);
    }

    /// Not shown for a while: the next step starts from then, not from before.
    pub fn pause(&mut self) {
        self.last = None;
    }

    fn draw(&mut self) {
        if self.size.0 <= 0.0 || self.size.1 <= 0.0 {
            return;
        }
        let t = Instant::now();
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
        // Effects draw premultiplied; Slint takes a borrowed texture as straight alpha.
        if !self.opaque
            && let Some(target) = &self.target
        {
            gpu.texture_barrier();
            self.straight.set_rect(0.0, 0.0, self.size.0, self.size.1).set_texture("source", target, false);
            frame.draw(&mut [&mut self.straight]);
        }
        gpu.restore(saved);
        let spent = t.elapsed();
        if let Some(asked) = self.requested.take() {
            self.first = Some((asked.elapsed(), spent));
        }
        self.frames += 1;
        self.draw_time += spent;
        self.worst = self.worst.max(spent);
    }

    pub fn report(&self, name: &str) -> String {
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let first = self
            .first
            .map_or(String::new(), |(came, drew)| format!("; the last first frame {:.1} ms after the request, drawn in {:.3} ms", ms(came), ms(drew)));
        format!(
            "{name}: {} frames, mean {:.3} ms, worst {:.3} ms on the CPU{first}",
            self.frames,
            ms(self.draw_time) / self.frames.max(1) as f64,
            ms(self.worst)
        )
    }
}

/// Shows `picture` in `window`, after any it shows already. Before each of the window's frames `prepare` brings the
/// effect up to date with the window, the effect steps, and `follow` updates the window from
/// it; the frame then draws it. While it animates, frames come at the display's rate, or at
/// the power mode's frame rate until `redraw` (which redraws the window) says it is hidden.
/// With effects off it stays as it is, and asks for no frames.
pub fn attach<E: Effect + 'static>(
    window: &slint::Window,
    picture: Rc<RefCell<Picture<E>>>,
    mut prepare: impl FnMut(&mut Picture<E>) + 'static,
    mut follow: impl FnMut(&mut Picture<E>) + 'static,
    redraw: impl Fn() -> bool + 'static,
) -> Rc<slint::Timer> {
    let timer = Rc::new(slint::Timer::default());
    hosted(window).borrow_mut().push(picture.clone());
    let redraw = Rc::new(redraw);
    // The timer ticked since the effect last stepped.
    let ticked = Rc::new(Cell::new(false));
    let weak = Rc::downgrade(&timer);
    crate::platform::add_frame_hook(window, move || {
        let rate = FRAME_RATE.get();
        let animating = {
            let mut p = picture.borrow_mut();
            if let Some(fps) = rate {
                p.effect.set_frame_rate(fps);
            }
            prepare(&mut p);
            match rate {
                // With every display frame, by the frame's time.
                Some(0) => p.step(0.0),
                // At a frame rate, on the timer's ticks alone, as EffectClock's Timer ticks
                // it, the first by a whole step; frames between them draw it as it is.
                Some(fps) if ticked.replace(false) => p.step(1.0 / fps as f64),
                _ => {}
            }
            follow(&mut p);
            rate.is_some() && p.effect.animating()
        };
        let fps = rate.unwrap_or(0);
        if let Some(timer) = weak.upgrade() {
            let interval = Duration::from_secs_f64(1.0 / fps.max(1) as f64);
            if animating && fps > 0 && !(timer.running() && timer.interval() == interval) {
                let (redraw, picture, weak, ticked) = (redraw.clone(), picture.clone(), weak.clone(), ticked.clone());
                timer.start(slint::TimerMode::Repeated, interval, move || {
                    if redraw() {
                        ticked.set(true);
                    } else {
                        picture.borrow_mut().pause();
                        if let Some(t) = weak.upgrade() {
                            t.stop();
                        }
                    }
                });
            } else if !animating || fps == 0 {
                timer.stop();
            }
        }
        animating && fps == 0
    });
    timer
}
