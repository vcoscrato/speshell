//! Theme effects on controls (components/fx.slint): slider/switch thumbs wear the theme's knob,
//! and picks, slides, releases, and toggles play interactions on a transient overlay surface.
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use slint::{ComponentHandle, Image};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, Layer};

use crate::core::{
    settings,
    windows::{self, Win},
};
use crate::platform::{self, LayerSpec, LayerWindow, gl};
use crate::themes::fx::{
    self, Frame, InteractionEffect, Look, Rect, Texture,
    clock::EffectClock,
    gpu,
    host::{HostHandle, Pacer},
    knob::{Hand, KnobEffect},
};
use crate::{FxWindow, KnobPicture, KnobState};

const STILLS: usize = 48;
/// How long the interactions wait for the next one: small slides add up to an effect.
const LINGER: Duration = Duration::from_millis(1000);

/// Key identifying a Slint window without raw-pointer ABA issues.
#[derive(Clone)]
struct WinKey(Weak<LayerWindow>);

impl WinKey {
    fn of(window: &slint::Window) -> Option<Self> {
        platform::adapter_of(window).map(|a| Self(Rc::downgrade(&a)))
    }
    fn matches(&self, other: &Self) -> bool {
        self.0.strong_count() > 0 && std::ptr::eq(self.0.as_ptr(), other.0.as_ptr())
    }
    fn alive(&self) -> bool {
        self.0.strong_count() > 0
    }
    fn find(&self) -> Option<Rc<Win>> {
        self.alive().then(|| windows::all().into_iter().find(|w| Self::of(w.window()).is_some_and(|k| k.matches(self)))).flatten()
    }
}

struct Live {
    window: WinKey,
    id: i32,
    knob: Box<dyn KnobEffect>,
    hand: Hand,
    texture: Option<Texture>,
    image: Image,
    scale: f32,
    at: (f32, f32),
    size: (f32, f32),
    drawn: bool,
    seen: i32,
    quiet: u32,
}

/// A knob at rest, kept as drawn. Its texture outlives its image in every window: dropped
/// stills are retired, and windows asked for their knobs again.
struct Still {
    generation: u64,
    hand: Hand,
    scale: f32,
    texture: Texture,
    image: Image,
    at: (f32, f32),
    size: (f32, f32),
}

struct Driver {
    window: WinKey,
    tick: i32,
    last: Option<Instant>,
    pacer: Pacer,
}

#[derive(Default)]
struct Knobs {
    generation: u64,
    next_id: i32,
    live: Vec<Live>,
    stills: Vec<Still>,
    last: HashMap<i32, Hand>,
    drivers: Vec<Driver>,
    retired: Vec<(Texture, Instant)>,
    retire_timer: slint::Timer,
    asked_again: Option<Instant>,
}

type Overlay = Rc<RefCell<fx::Picture<Option<Box<dyn InteractionEffect>>>>>;

struct Stage {
    window: FxWindow,
    picture: Overlay,
    screen: RefCell<String>,
    linger: Rc<slint::Timer>,
    _handle: HostHandle,
}

thread_local! {
    static KNOBS: RefCell<Knobs> = RefCell::default();
    static STAGE: RefCell<Option<Rc<Stage>>> = const { RefCell::new(None) };
}

fn effects() -> Option<Look> {
    super::active().look().filter(|_| super::effects_can_draw())
}

fn moving() -> Option<Look> {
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

fn at_rest(hand: &Hand) -> Hand {
    Hand { hovered: false, pressed: false, pointer: (0.0, 0.0), ..*hand }
}

fn place(image: &Image, at: (f32, f32), size: (f32, f32), origin: (f32, f32), scale: f32) -> KnobPicture {
    let snap = |o: f32, a: f32| ((o - a) * scale).round() / scale - o;
    KnobPicture { image: image.clone(), x: snap(origin.0, at.0), y: snap(origin.1, at.1), width: size.0, height: size.1 }
}

pub(super) fn frame_for(bounds: Rect, scale: f32) -> ((f32, f32), (u32, u32)) {
    let (left, top) = ((bounds.x * scale).floor(), (bounds.y * scale).floor());
    let (right, bottom) = (((bounds.x + bounds.w) * scale).ceil(), ((bounds.y + bounds.h) * scale).ceil());
    ((-left / scale, -top / scale), ((right - left).max(1.0) as u32, (bottom - top).max(1.0) as u32))
}

/// Draws `knob` into `target` for Slint, in straight alpha: a knob is one draw.
pub(super) fn render_knob(look: &Look, knob: &mut dyn KnobEffect, target: &Texture, size: (f32, f32), scale: f32, at: (f32, f32)) {
    let gpu = gpu();
    gpu.collect();
    let saved = gpu.save();
    let frame = Frame::new(&gpu, target, size, scale).cleared().straight();
    frame.scene(look, knob.time(), Rect::default(), 0.0);
    knob.render(&frame, at);
    gpu.restore(saved);
}

impl Knobs {
    fn schedule_retire(&mut self) {
        if !self.retired.is_empty() && !self.retire_timer.running() {
            self.retire_timer.start(slint::TimerMode::SingleShot, Duration::from_millis(120), || {
                KNOBS.with(|k| {
                    let mut k = k.borrow_mut();
                    if !k.retired.is_empty() && super::effects_can_draw() {
                        gl::make_current();
                        k.free_retired();
                    }
                });
            });
        }
    }

    fn retire(&mut self, tex: Texture) {
        self.retired.push((tex, Instant::now()));
        self.schedule_retire();
    }

    fn free_retired(&mut self) {
        let before = self.retired.len();
        self.retired.retain(|(_, at)| at.elapsed() < Duration::from_millis(100));
        if self.retired.len() != before {
            gpu().collect();
        }
        self.schedule_retire();
    }

    fn drain_live(&mut self, mut drop_if: impl FnMut(&mut Live) -> bool) {
        let mut to_retire = Vec::new();
        self.live.retain_mut(|l| {
            if drop_if(l) {
                to_retire.extend(l.texture.take());
                false
            } else {
                true
            }
        });
        for t in to_retire {
            self.retire(t);
        }
    }

    fn retire_window(&mut self, window: &WinKey) {
        self.drain_live(|l| l.window.matches(window));
        if let Some(d) = self.drivers.iter_mut().find(|d| d.window.matches(window)) {
            d.pacer.stop();
            d.last = None;
        }
    }

    fn picture(&mut self, look: &Look, win: &Win, key: &WinKey, state: &KnobState, tick: i32) -> KnobPicture {
        let (id, hand, origin) = (state.id, hand_of(state), (state.x, state.y));
        self.free_retired();
        let scale = win.window().scale_factor();
        let prev = self.last.insert(id, hand);
        if self.last.len() > 512 {
            self.last.clear();
        }
        if let Some(i) = self.live.iter().position(|l| l.window.matches(key) && l.id == id) {
            let mut l = self.live.swap_remove(i);
            l.seen = tick;
            if l.hand != hand {
                l.knob.set(&hand);
                (l.hand, l.quiet, l.drawn) = (hand, 0, false);
            }
            if !l.drawn || l.scale != scale {
                self.draw_live(look, &mut l, scale);
            }
            let picture = place(&l.image, l.at, l.size, origin, scale);
            self.live.push(l);
            return picture;
        }
        let rest = at_rest(&hand);
        if id > 0 && (hand.hovered || hand.pressed || prev.is_some_and(|p| at_rest(&p) != rest)) {
            let mut knob = look.theme.knob(&prev.map_or(rest, |p| at_rest(&p)));
            knob.set_frame_rate(fx::host::frame_rate().unwrap_or(0));
            knob.set(&hand);
            let mut l = Live {
                window: key.clone(),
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
            self.draw_live(look, &mut l, scale);
            let picture = place(&l.image, l.at, l.size, origin, scale);
            self.live.push(l);
            win.window().request_redraw();
            return picture;
        }
        let generation = self.generation;
        let still = match self.stills.iter().position(|s| s.generation == generation && s.hand == rest && s.scale == scale) {
            Some(i) => self.stills.remove(i),
            None => draw_still(look, &mut *look.theme.knob(&rest), rest, generation, scale),
        };
        let picture = place(&still.image, still.at, still.size, origin, scale);
        self.stills.push(still);
        if self.stills.len() > STILLS {
            let old = self.stills.remove(0);
            self.retire(old.texture);
            self.ask_again_soon();
        }
        picture
    }

    /// A window may still show a retired still: after this frame, have every window ask for
    /// its knobs again, before the texture goes. At most once a second, should more knobs at
    /// rest show at once than are kept.
    fn ask_again_soon(&mut self) {
        if self.asked_again.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return;
        }
        self.asked_again = Some(Instant::now());
        slint::Timer::single_shot(Duration::ZERO, || KNOBS.with(|k| k.borrow_mut().ask_again()));
    }

    /// Has every window ask for its knobs again; live ones carry on.
    fn ask_again(&mut self) {
        for win in windows::all() {
            let Some(key) = WinKey::of(win.window()) else { continue };
            let d = self.driver(&key);
            d.tick += 1;
            let tick = d.tick;
            self.live.iter_mut().filter(|l| l.window.matches(&key)).for_each(|l| l.seen = tick);
            win.global::<crate::Fx>().set_tick(tick);
        }
    }

    fn draw_live(&mut self, look: &Look, l: &mut Live, scale: f32) {
        let (at, (w, h)) = frame_for(l.knob.bounds(), scale);
        if !(l.scale == scale && l.texture.as_ref().is_some_and(|t| t.width >= w && t.height >= h)) {
            if let Some(old) = l.texture.take() {
                self.retire(old);
            }
            // Half floats keep a knob's glow brighter than its coverage; retired after the window swaps.
            let t = gpu().layer(w.next_multiple_of(16), h.next_multiple_of(16), true);
            (l.image, l.texture, l.scale) = (t.image(), Some(t), scale);
        }
        let Some(t) = &l.texture else { return };
        (l.at, l.size) = (at, (t.width as f32 / scale, t.height as f32 / scale));
        render_knob(look, &mut *l.knob, t, l.size, scale, l.at);
        l.drawn = true;
    }

    fn step(&mut self, key: &WinKey, rate: Option<u32>) -> (bool, Option<i32>) {
        self.drivers.retain(|d| d.window.alive());
        self.drain_live(|l| !l.window.alive());
        self.free_retired();
        if !self.live.iter().any(|l| l.window.matches(key)) {
            if let Some(d) = self.drivers.iter_mut().find(|d| d.window.matches(key)) {
                d.pacer.stop();
                d.last = None;
            }
            return (false, None);
        }
        let d = self.driver(key);
        let now = Instant::now();
        let dt = match rate {
            None => None,
            Some(0) => Some(d.last.map_or(0.0, |t| (now - t).as_secs_f64())),
            Some(fps) => Some(if d.pacer.take_tick() { 1.0 / fps as f64 } else { -1.0 }),
        };
        d.last = Some(now);
        let tick = d.tick;
        self.drain_live(|l| {
            if !l.window.matches(key) {
                return false;
            }
            let gone = l.seen != tick || dt.is_none();
            if let Some(dt) = dt.filter(|dt| *dt >= 0.0 && !gone) {
                l.knob.set_frame_rate(rate.unwrap_or(0));
                l.knob.advance(dt);
                l.drawn = false;
                l.quiet += 1;
            }
            gone || (!l.knob.animating() && !l.hand.hovered && !l.hand.pressed && l.quiet >= 2)
        });
        let any = self.live.iter().any(|l| l.window.matches(key));
        let d = self.driver(key);
        d.tick += 1;
        let tick_out = d.tick;
        let want_frame = d.pacer.update(any, rate, || {
            let key = key.clone();
            move || match key.find() {
                Some(w) if w.window().is_visible() => {
                    w.window().request_redraw();
                    true
                }
                _ => {
                    KNOBS.with(|k| k.borrow_mut().retire_window(&key));
                    false
                }
            }
        });
        (want_frame, Some(tick_out))
    }

    fn driver(&mut self, key: &WinKey) -> &mut Driver {
        match self.drivers.iter().position(|d| d.window.matches(key)) {
            Some(i) => &mut self.drivers[i],
            None => {
                self.drivers.push(Driver { window: key.clone(), tick: 0, last: None, pacer: Pacer::default() });
                self.drivers.last_mut().expect("pushed")
            }
        }
    }

    fn reset(&mut self) {
        self.generation += 1;
        for still in std::mem::take(&mut self.stills) {
            self.retire(still.texture);
        }
        self.last.clear();
        self.drain_live(|_| true);
    }
}

/// A knob at rest, drawn once into a texture Slint shows as is.
fn draw_still(look: &Look, knob: &mut dyn KnobEffect, hand: Hand, generation: u64, scale: f32) -> Still {
    let (at, (w, h)) = frame_for(knob.bounds(), scale);
    let size = (w as f32 / scale, h as f32 / scale);
    let texture = gpu().layer(w, h, false);
    render_knob(look, knob, &texture, size, scale, at);
    Still { generation, hand, scale, image: texture.image(), texture, at, size }
}

fn knob(key: &WinKey, state: KnobState, tick: i32) -> KnobPicture {
    let (Some(look), Some(win)) = (moving(), key.find()) else { return KnobPicture::default() };
    gl::make_current();
    KNOBS.with(|k| k.borrow_mut().picture(&look, &win, key, &state, tick))
}

fn frame(key: &WinKey) -> bool {
    let (animating, tick) = KNOBS.with(|k| {
        let mut k = k.borrow_mut();
        if k.live.is_empty() && k.retired.is_empty() {
            return (false, None);
        }
        gl::make_current();
        k.step(key, fx::host::frame_rate())
    });
    if let Some(tick) = tick
        && let Some(win) = key.find()
    {
        win.global::<crate::Fx>().set_tick(tick);
    }
    animating
}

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
    let (fits, ends) = (window.as_weak(), window.as_weak());
    let linger = Rc::new(slint::Timer::default());
    let lingers = linger.clone();
    let picture: Overlay = Rc::new(RefCell::new(fx::Picture::overlay(None)));
    let handle = fx::host::attach(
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
        move |p| {
            if !lingers.running() && p.effect.as_ref().is_some_and(|e| !e.animating()) {
                p.effect = None;
                p.release();
                if let Some(w) = ends.upgrade() {
                    let _ = w.hide();
                }
            }
        },
    );
    let stage = Rc::new(Stage { window, picture, screen: RefCell::default(), linger, _handle: handle });
    STAGE.with(|s| s.replace(Some(stage.clone())));
    stage
}

fn stop(stage: &Stage) {
    let mut p = stage.picture.borrow_mut();
    if p.effect.take().is_some() {
        p.release();
    }
    let _ = stage.window.hide();
}

fn interact(key: &WinKey, event: impl FnOnce(&mut dyn InteractionEffect, (f32, f32))) {
    let speed = settings::get().appearance.control_effects_speed as f32;
    let (Some(look), Some(win)) = (moving().filter(|_| speed > 0.0), key.find()) else { return };
    let (screen, origin) = match &*win {
        Win::Bar(bar) => {
            let monitor = bar.get_monitor().to_string();
            let origin = crate::bar::origin(&monitor);
            (monitor, origin)
        }
        Win::Activity(_) => match crate::bar::activity::placed() {
            Some(placed) => placed,
            None => return,
        },
        Win::Notes(_) => match crate::notes::placed() {
            Some(placed) => placed,
            None => return,
        },
        Win::Panel(_) => match crate::bar::panels::placed() {
            Some(placed) => placed,
            None => return,
        },
        Win::Osd(_) => match crate::notifications::osd::placed() {
            Some(placed) => placed,
            None => return,
        },
        _ => return,
    };
    gl::make_current();
    let stage = stage();
    if *stage.screen.borrow() != screen {
        stop(&stage);
        platform::update_spec(stage.window.window(), |s| s.output = Some(screen.clone()));
        stage.screen.replace(screen);
    }
    {
        let mut p = stage.picture.borrow_mut();
        let eff = p.effect.get_or_insert_with(|| look.interactions(EffectClock::new(fx::host::frame_rate().unwrap_or(0), speed)));
        event(eff.as_mut(), origin);
    }
    if !stage.window.window().is_visible() {
        let _ = stage.window.show();
    }
    stage.window.window().request_redraw();
    // Its next frame ends it, if nothing moves by then.
    let window = stage.window.as_weak();
    stage.linger.start(slint::TimerMode::SingleShot, LINGER, move || {
        if let Some(w) = window.upgrade() {
            w.window().request_redraw();
        }
    });
}

fn publish() {
    let on = effects().is_some();
    windows::publish("fx.knobs", move |w| w.global::<crate::Fx>().set_knobs(on));
}

fn changed() {
    KNOBS.with(|k| {
        let mut k = k.borrow_mut();
        k.reset();
        k.ask_again();
    });
    if let Some(stage) = STAGE.with(|s| s.borrow().clone()) {
        stop(&stage);
    }
    publish();
}

pub fn start() {
    windows::publish("fx.controls", |w| {
        let Some(key) = WinKey::of(w.window()) else { return };
        let (k1, k2, k3, k4, k5) = (key.clone(), key.clone(), key.clone(), key.clone(), key.clone());
        crate::slint_set!(w.global::<crate::Fx>(),
            on_next_id => || KNOBS.with(|k| { let mut k = k.borrow_mut(); k.next_id += 1; k.next_id }),
            on_knob => move |state, tick| knob(&k1, state, tick),
            on_slide => move |x, y, dx| interact(&k2, |e, (ox, oy)| e.slide((x + ox, y + oy), dx)),
            on_release => move |x, y| interact(&k3, |e, (ox, oy)| e.release((x + ox, y + oy))),
            on_pick => move |x, y, w, h, ax, ay| interact(&k4, |e, (ox, oy)| e.pick(Rect::new(x + ox, y + oy, w, h), (ax + ox, ay + oy))),
            on_toggle => move |x, y, w, h, on| interact(&k5, |e, (ox, oy)| e.toggle(Rect::new(x + ox, y + oy, w, h), on)),
        );
        platform::add_frame_hook(w.window(), move || frame(&key));
    });
    publish();
    super::on_change(changed);
}
