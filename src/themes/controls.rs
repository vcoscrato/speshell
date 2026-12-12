//! The theme's effects on Speshell's controls, through the one hook they share
//! (components/fx.slint): every slider's and switch's thumb wears the theme's knob, and a
//! pick, a slide, a let-go or a flip in the bar or the dropdown plays its interactions.
//!
//! A knob at rest shows a still, drawn once and read back into an image Slint keeps, so a
//! panel of sliders costs nothing at rest. Under the hand, or moved, it goes live: it draws
//! into a texture of its own each time Slint asks for its picture, its window's frame hook
//! steps it and asks again, and once it settles it shows a still again. The interactions
//! play on a surface over the screen of the window they come from, mapped only while they
//! play, so they spill past the bar and the dropdown as the QML's did.
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use glow::HasContext;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

use crate::core::{
    settings,
    windows::{self, Win},
};
use crate::platform::{self, LayerSpec, gl};
use crate::themes::fx::{
    self, Frame, InteractionEffect, Rect, Texture,
    clock::EffectClock,
    gpu,
    item::ShaderItem,
    knob::{Hand, KnobEffect},
    palette::Palette,
};
use crate::{FxWindow, KnobPicture, KnobState};
use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, Layer};

/// Stills kept, the least lately shown going first.
const STILLS: usize = 48;

/// A knob drawing live, into a texture of its own.
struct Live {
    window: usize,
    id: i32,
    knob: Box<dyn KnobEffect>,
    hand: Hand,
    texture: Option<Texture>,
    image: Image,
    scale: f32,
    /// The square's top-left on the texture, and the texture's size, logical px.
    at: (f32, f32),
    size: (f32, f32),
    /// Drawn since it last stepped or changed.
    drawn: bool,
    /// Its window's tick when Slint last asked for its picture.
    seen: i32,
    /// Frames since the hand last moved it.
    quiet: u32,
}

/// A knob's picture at rest, for one state.
struct Still {
    generation: u64,
    hand: Hand,
    scale: f32,
    image: Image,
    at: (f32, f32),
    size: (f32, f32),
}

/// A window's frames for its live knobs: its tick, and the timer that ticks them at a
/// power mode's frame rate.
struct Driver {
    window: usize,
    tick: i32,
    last: Option<Instant>,
    ticked: Rc<Cell<bool>>,
    timer: slint::Timer,
}

#[derive(Default)]
struct Knobs {
    /// Bumped as the effects worn change, which ends every still and live knob.
    generation: u64,
    next_id: i32,
    live: Vec<Live>,
    stills: Vec<Still>,
    /// Each knob's last state, so one that moves at rest plays from where it was.
    last: HashMap<i32, Hand>,
    drivers: Vec<Driver>,
    /// Textures live knobs let go, kept a moment, until their windows show the stills.
    retired: Vec<(Texture, Instant)>,
    /// Turns the effects' premultiplied colors into the straight ones Slint takes.
    straight: Option<ShaderItem>,
}

/// The interactions, while they play.
type Overlay = Rc<RefCell<fx::Picture<Option<Box<dyn InteractionEffect>>>>>;

/// The surface the interactions play on: a whole screen's, over everything and letting the
/// pointer through, on the screen of the window they come from. Made at the first event,
/// unmapped as they end.
struct Stage {
    window: FxWindow,
    picture: Overlay,
    screen: RefCell<String>,
    _timer: Rc<slint::Timer>,
}

thread_local! {
    static KNOBS: RefCell<Knobs> = RefCell::default();
    static STAGE: RefCell<Option<Rc<Stage>>> = const { RefCell::new(None) };
    /// The effects the gallery previews, worn by the controls while it shows them.
    static PREVIEW: RefCell<Option<Option<(fx::Theme, Palette)>>> = const { RefCell::new(None) };
}

fn addr(window: &slint::Window) -> usize {
    window as *const slint::Window as usize
}

fn find(window: usize) -> Option<Rc<Win>> {
    windows::all().into_iter().find(|w| addr(w.window()) == window)
}

/// The effects the controls wear, with their palette: the theme's, or the gallery's preview.
fn effects() -> Option<(fx::Theme, Palette)> {
    if !super::effects_can_draw() {
        return None;
    }
    PREVIEW.with(|p| *p.borrow()).unwrap_or_else(|| {
        let active = super::active();
        active.effects.map(|t| (t, active.fx_palette))
    })
}

/// The effects, while they move: power saver keeps the plain thumbs and no interactions.
fn moving() -> Option<(fx::Theme, Palette)> {
    effects().filter(|_| fx::host::frame_rate().is_some())
}

fn hand_of(s: &KnobState) -> Hand {
    Hand {
        size: s.size,
        travel: s.travel,
        checked: s.checked,
        hovered: s.hovered,
        pressed: s.pressed,
        pointer: (s.pointer_x, s.pointer_y),
        switch_area: (s.area_width > 0.0).then(|| Rect::new(s.area_x, s.area_y, s.area_width, s.area_height)),
    }
}

/// The hand off the knob: what a still shows.
fn at_rest(hand: &Hand) -> Hand {
    Hand { hovered: false, pressed: false, pointer: (0.0, 0.0), ..*hand }
}

/// Where a picture goes from its square at `origin` in the window: on a whole pixel, the
/// square's top-left `at` on it.
fn place(image: &Image, at: (f32, f32), size: (f32, f32), origin: (f32, f32), scale: f32) -> KnobPicture {
    let snap = |o: f32, a: f32| ((o - a) * scale).round() / scale - o;
    KnobPicture { image: image.clone(), x: snap(origin.0, at.0), y: snap(origin.1, at.1), width: size.0, height: size.1 }
}

/// The square's top-left on a texture holding `bounds` (whole pixels at `scale`), and the
/// texture's size in pixels.
pub(crate) fn frame_for(bounds: Rect, scale: f32) -> ((f32, f32), (u32, u32)) {
    let (left, top) = ((bounds.x * scale).floor(), (bounds.y * scale).floor());
    let (right, bottom) = (((bounds.x + bounds.w) * scale).ceil(), ((bounds.y + bounds.h) * scale).ceil());
    ((-left / scale, -top / scale), ((right - left).max(1.0) as u32, (bottom - top).max(1.0) as u32))
}

/// Draws `knob` into `target` (`size` logical px), its square's top-left at `at`; with
/// `straight`, then turns it into straight alpha in place.
pub(crate) fn render(knob: &mut dyn KnobEffect, target: &Texture, size: (f32, f32), scale: f32, at: (f32, f32), straight: Option<&mut ShaderItem>) {
    let gpu = gpu();
    gpu.collect();
    let saved = gpu.save();
    let mut frame = Frame::new(&gpu, target, size, scale);
    knob.render(&mut frame, at);
    if !frame.cleared {
        frame.draw(&mut []);
    }
    if let Some(item) = straight {
        gpu.texture_barrier();
        item.set_rect(0.0, 0.0, size.0, size.1).set_texture("source", target, false);
        frame.draw(&mut [item]);
    }
    gpu.restore(saved);
}

impl Knobs {
    fn next_id(&mut self) -> i32 {
        self.next_id += 1;
        self.next_id
    }

    fn free_retired(&mut self) {
        let before = self.retired.len();
        self.retired.retain(|(_, at)| at.elapsed() < Duration::from_millis(100));
        if self.retired.len() != before {
            gpu().collect();
        }
    }

    /// The picture of knob `state.id` in its state, its square at `state`'s place in `window`.
    fn picture(&mut self, effects: (fx::Theme, Palette), win: &Win, window: usize, state: &KnobState, tick: i32) -> KnobPicture {
        let (id, hand, origin) = (state.id, hand_of(state), (state.x, state.y));
        self.free_retired();
        let scale = win.window().scale_factor();
        let prev = self.last.insert(id, hand);
        if self.last.len() > 512 {
            self.last.clear();
        }
        if let Some(i) = self.live.iter().position(|l| l.window == window && l.id == id) {
            let mut l = self.live.swap_remove(i);
            l.seen = tick;
            if l.hand != hand {
                l.knob.set(&hand);
                l.hand = hand;
                l.quiet = 0;
                l.drawn = false;
            }
            if !l.drawn || l.scale != scale {
                self.draw_live(&mut l, scale);
            }
            let picture = place(&l.image, l.at, l.size, origin, scale);
            self.live.push(l);
            return picture;
        }
        let (theme, palette) = effects;
        let rest = at_rest(&hand);
        let moved = prev.is_some_and(|p| at_rest(&p) != rest);
        if id > 0 && (hand.hovered || hand.pressed || moved) {
            let mut knob = theme.knob(&palette, &prev.map_or(rest, |p| at_rest(&p)));
            knob.set_frame_rate(fx::host::frame_rate().unwrap_or(0));
            knob.set(&hand);
            let mut l = Live {
                window,
                id,
                knob,
                hand,
                texture: None,
                image: Image::default(),
                scale,
                at: (0.0, 0.0),
                size: (0.0, 0.0),
                drawn: false,
                seen: tick,
                quiet: 0,
            };
            self.draw_live(&mut l, scale);
            let picture = place(&l.image, l.at, l.size, origin, scale);
            self.live.push(l);
            // Its window's frame hook steps it from the next frame.
            win.window().request_redraw();
            return picture;
        }
        let generation = self.generation;
        if let Some(i) = self.stills.iter().position(|s| s.generation == generation && s.hand == rest && s.scale == scale) {
            let still = self.stills.remove(i);
            let picture = place(&still.image, still.at, still.size, origin, scale);
            self.stills.push(still);
            return picture;
        }
        let still = draw_still(&mut *theme.knob(&palette, &rest), rest, generation, scale);
        let picture = place(&still.image, still.at, still.size, origin, scale);
        self.stills.push(still);
        if self.stills.len() > STILLS {
            self.stills.remove(0);
        }
        picture
    }

    /// Draws a live knob, into a texture that grows as its picture does.
    fn draw_live(&mut self, l: &mut Live, scale: f32) {
        let (at, (w, h)) = frame_for(l.knob.bounds(), scale);
        let fits = l.scale == scale && l.texture.as_ref().is_some_and(|t| t.width >= w && t.height >= h);
        if !fits {
            if let Some(old) = l.texture.take() {
                self.retired.push((old, Instant::now()));
            }
            let t = gpu().layer(w.next_multiple_of(16), h.next_multiple_of(16), true);
            // SAFETY: the texture is the shell's context's, and it is retired, not deleted,
            // until its window shows another picture.
            l.image = unsafe { slint::BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(t.id.0, (t.width, t.height).into()) }
                .origin(slint::BorrowedOpenGLTextureOrigin::TopLeft)
                .build();
            l.texture = Some(t);
            l.scale = scale;
        }
        let Some(t) = &l.texture else { return };
        l.at = at;
        l.size = (t.width as f32 / scale, t.height as f32 / scale);
        let straight = self.straight.get_or_insert_with(|| {
            let mut item = ShaderItem::new("unpremultiply.frag");
            item.blending = false;
            item
        });
        render(&mut *l.knob, t, l.size, scale, l.at, Some(straight));
        l.drawn = true;
    }

    /// Steps `window`'s live knobs, before its frame; settled or gone, they let go of their
    /// textures. The window's next tick, when it has knobs to ask again, and whether they
    /// want the next display frame.
    fn step(&mut self, window: usize, rate: Option<u32>) -> (bool, Option<i32>) {
        self.free_retired();
        if !self.live.iter().any(|l| l.window == window) {
            if let Some(d) = self.drivers.iter_mut().find(|d| d.window == window) {
                d.timer.stop();
                d.last = None;
            }
            return (false, None);
        }
        let d = self.driver(window);
        let now = Instant::now();
        // Every display frame, by its time; at a frame rate, by the timer's ticks alone.
        let dt = match rate {
            None => None,
            Some(0) => Some(d.last.map_or(0.0, |t| (now - t).as_secs_f64())),
            Some(fps) => Some(if d.ticked.replace(false) { 1.0 / fps as f64 } else { -1.0 }),
        };
        d.last = Some(now);
        let tick = d.tick;
        let Knobs { live, retired, .. } = self;
        live.retain_mut(|l| {
            if l.window != window {
                return true;
            }
            let gone = l.seen != tick || dt.is_none();
            if let Some(dt) = dt.filter(|dt| *dt >= 0.0 && !gone) {
                l.knob.set_frame_rate(rate.unwrap_or(0));
                l.knob.advance(dt);
                l.drawn = false;
                l.quiet += 1;
            }
            let settled = !l.knob.animating() && !l.hand.hovered && !l.hand.pressed && l.quiet >= 2;
            if gone || settled {
                if let Some(t) = l.texture.take() {
                    retired.push((t, Instant::now()));
                }
                return false;
            }
            true
        });
        let any = self.live.iter().any(|l| l.window == window);
        let d = self.driver(window);
        d.tick += 1;
        match rate.filter(|fps| *fps > 0 && any) {
            Some(fps) => {
                let interval = Duration::from_secs_f64(1.0 / fps as f64);
                if !(d.timer.running() && d.timer.interval() == interval) {
                    let ticked = d.ticked.clone();
                    d.timer.start(slint::TimerMode::Repeated, interval, move || match find(window) {
                        Some(w) if w.window().is_visible() => {
                            ticked.set(true);
                            w.window().request_redraw();
                        }
                        _ => KNOBS.with(|k| {
                            if let Some(d) = k.borrow().drivers.iter().find(|d| d.window == window) {
                                d.timer.stop();
                            }
                        }),
                    });
                }
            }
            None => d.timer.stop(),
        }
        (any && rate == Some(0), Some(d.tick))
    }

    fn driver(&mut self, window: usize) -> &mut Driver {
        match self.drivers.iter().position(|d| d.window == window) {
            Some(i) => &mut self.drivers[i],
            None => {
                self.drivers.push(Driver { window, tick: 0, last: None, ticked: Rc::default(), timer: slint::Timer::default() });
                self.drivers.last_mut().expect("pushed")
            }
        }
    }

    /// Other effects worn: every picture goes, and each window asks again.
    fn reset(&mut self) {
        self.generation += 1;
        self.stills.clear();
        self.last.clear();
        for l in self.live.drain(..) {
            if let Some(t) = l.texture {
                self.retired.push((t, Instant::now()));
            }
        }
    }
}

/// Draws a knob at rest and reads it back, an image Slint keeps.
fn draw_still(knob: &mut dyn KnobEffect, hand: Hand, generation: u64, scale: f32) -> Still {
    let (at, (w, h)) = frame_for(knob.bounds(), scale);
    let size = (w as f32 / scale, h as f32 / scale);
    let gpu = gpu();
    let target = gpu.layer(w, h, false);
    render(knob, &target, size, scale, at, None);
    let mut pixels = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    let saved = gpu.save();
    unsafe {
        gpu.gl.bind_framebuffer(glow::FRAMEBUFFER, target.fbo);
        gpu.gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
        gpu.gl.read_pixels(0, 0, w as i32, h as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(pixels.make_mut_bytes())));
    }
    gpu.restore(saved);
    drop(target);
    gpu.collect();
    Still { generation, hand, scale, image: Image::from_rgba8_premultiplied(pixels), at, size }
}

/// Fx.knob: knob `state.id`'s picture in `window`.
fn knob(window: usize, state: KnobState, tick: i32) -> KnobPicture {
    let Some(effects) = moving() else { return KnobPicture::default() };
    let Some(win) = find(window) else { return KnobPicture::default() };
    gl::make_current();
    KNOBS.with(|k| k.borrow_mut().picture(effects, &win, window, &state, tick))
}

/// `window`'s frame hook: steps its live knobs and asks for their pictures again.
fn frame(window: usize) -> bool {
    let (animating, tick) = KNOBS.with(|k| {
        let mut k = k.borrow_mut();
        if k.live.is_empty() && k.retired.is_empty() {
            return (false, None);
        }
        gl::make_current();
        k.step(window, fx::host::frame_rate())
    });
    if let Some(tick) = tick
        && let Some(win) = find(window)
    {
        win.global::<crate::Fx>().set_tick(tick);
    }
    animating
}

/// The stage, made as the first event comes.
fn stage() -> Rc<Stage> {
    if let Some(s) = STAGE.with(|s| s.borrow().clone()) {
        return s;
    }
    let spec = LayerSpec {
        namespace: "speshell-fx".into(),
        layer: Layer::Overlay,
        anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
        exclusive_zone: -1,
        input: false,
        ..Default::default()
    };
    let window = platform::with_spec(spec, || FxWindow::new().expect("fx window"));
    let shows = window.as_weak();
    let picture: Overlay = Rc::new(RefCell::new(fx::Picture::new(None, move |image| {
        if let Some(w) = shows.upgrade() {
            w.set_picture(image);
        }
    })));
    let (fits, ends, redraws) = (window.as_weak(), window.as_weak(), window.as_weak());
    let timer = fx::host::attach(
        window.window(),
        picture.clone(),
        move |p| {
            if p.effect.is_some()
                && let Some(w) = fits.upgrade()
            {
                let scale = w.window().scale_factor();
                let size = w.window().size().to_logical(scale);
                if size.width > 0.0 && size.height > 0.0 {
                    p.fit(size.width, size.height, scale);
                }
            }
        },
        // Ended: it goes, its texture with it, and the surface unmaps.
        move |p| {
            if p.effect.as_ref().is_some_and(|e| !e.animating()) {
                p.effect = None;
                p.release();
                if let Some(w) = ends.upgrade() {
                    let _ = w.hide();
                }
            }
        },
        move || {
            redraws.upgrade().is_some_and(|w| {
                let shown = w.window().is_visible();
                if shown {
                    w.window().request_redraw();
                }
                shown
            })
        },
    );
    let stage = Rc::new(Stage { window, picture, screen: RefCell::default(), _timer: timer });
    STAGE.with(|s| s.replace(Some(stage.clone())));
    stage
}

/// Stops what plays, and the surface unmaps.
fn stop(stage: &Stage) {
    let mut p = stage.picture.borrow_mut();
    if p.effect.take().is_some() {
        p.release();
    }
    let _ = stage.window.hide();
}

/// Plays an event of the user's hand on a control in `window`, its coordinates moved onto
/// the screen by the offset it is given: from the bar and the dropdown, while the effects
/// move and `[Appearance] controlEffectsSpeed` is above 0.
fn interact(window: usize, event: impl FnOnce(&mut dyn InteractionEffect, (f32, f32))) {
    let speed = settings::get().appearance.control_effects_speed as f32;
    let Some((theme, palette)) = moving().filter(|_| speed > 0.0) else { return };
    let Some(win) = find(window) else { return };
    let (screen, origin) = match &*win {
        Win::Bar(bar) => {
            let monitor = bar.get_monitor().to_string();
            let rect = crate::bar::rect(&monitor);
            (monitor, (rect.0, rect.1))
        }
        Win::Panel(_) => match crate::bar::panels::placed() {
            Some(placed) => placed,
            None => return,
        },
        _ => return,
    };
    gl::make_current();
    let stage = stage();
    // On another screen, what plays stops and the surface moves there.
    if *stage.screen.borrow() != screen {
        stop(&stage);
        if let Some(adapter) = platform::adapter_of(stage.window.window()) {
            adapter.update_spec(|s| s.output = Some(screen.clone()));
        }
        stage.screen.replace(screen);
    }
    {
        let mut p = stage.picture.borrow_mut();
        if p.effect.is_none() {
            p.effect = Some(theme.interactions(&palette, EffectClock::new(fx::host::frame_rate().unwrap_or(0), speed)));
            p.request();
        }
        if let Some(e) = p.effect.as_mut() {
            event(e.as_mut(), origin);
        }
    }
    if !stage.window.window().is_visible() {
        let _ = stage.window.show();
    }
    stage.window.window().request_redraw();
}

fn publish() {
    let on = effects().is_some();
    windows::publish("fx.knobs", move |w| w.global::<crate::Fx>().set_knobs(on));
}

/// Other effects worn (another theme, or the gallery's preview): every knob draws anew, and
/// what plays goes.
fn changed() {
    KNOBS.with(|k| {
        let mut k = k.borrow_mut();
        k.reset();
        // Each window asks for its knobs' pictures again.
        for win in windows::all() {
            let tick = {
                let d = k.driver(addr(win.window()));
                d.tick += 1;
                d.tick
            };
            win.global::<crate::Fx>().set_tick(tick);
        }
    });
    if let Some(stage) = STAGE.with(|s| s.borrow().clone()) {
        stop(&stage);
    }
    publish();
}

/// The gallery previews a theme with these effects (Some(None): one without), and the
/// controls wear them meanwhile; None: it stopped.
pub fn preview(effects: Option<Option<(fx::Theme, Palette)>>) {
    let was = PREVIEW.with(|p| p.replace(effects));
    if was != effects {
        changed();
    }
}

fn report() -> String {
    let (live, stills) = KNOBS.with(|k| (k.borrow().live.len(), k.borrow().stills.len()));
    let stage = STAGE.with(|s| s.borrow().clone());
    let playing = match &stage {
        Some(s) if s.picture.borrow().effect.is_some() => format!("playing on {}", s.screen.borrow()),
        _ => "still".into(),
    };
    let frames = stage.map(|s| s.picture.borrow().report("interactions")).unwrap_or_default();
    format!("controls: {live} knobs live, {stills} stills kept; interactions {playing}\n{frames}")
}

pub fn start() {
    windows::publish("fx.controls", |w| {
        let window = addr(w.window());
        let g = w.global::<crate::Fx>();
        g.on_next_id(|| KNOBS.with(|k| k.borrow_mut().next_id()));
        g.on_knob(move |state, tick| knob(window, state, tick));
        g.on_slide(move |x, y, dx| interact(window, |e, (ox, oy)| e.slide((x + ox, y + oy), dx)));
        g.on_release(move |x, y| interact(window, |e, (ox, oy)| e.release((x + ox, y + oy))));
        g.on_pick(move |x, y, w, h, at_x, at_y| interact(window, |e, (ox, oy)| e.pick(Rect::new(x + ox, y + oy, w, h), (at_x + ox, at_y + oy))));
        g.on_toggle(move |x, y, w, h, on| interact(window, |e, (ox, oy)| e.toggle(Rect::new(x + ox, y + oy, w, h), on)));
        crate::platform::add_frame_hook(w.window(), move || frame(window));
    });
    publish();
    super::on_change(changed);
    super::add_report(report);
}
