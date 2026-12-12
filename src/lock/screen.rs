//! The gate's windows, for the lock and the login screen: one per output, the gate with the
//! password card on the screen with the keyboard and the wallpaper alone on the others. The
//! lock's are lock surfaces; the login screen's are layer surfaces over everything, the one
//! with the card taking the keyboard. Windows come and go with the outputs, and all go once
//! the lock is released. The wallpaper is decoded at each screen's size on a thread; the
//! theme's clock face draws into the gate's window, and rests (still, as in power saver)
//! while asked to.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use chrono::Timelike;
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, SharedString};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::core::{hyprland, windows};
use crate::platform::{self, LayerSpec};
use crate::themes::{self, fx};
use crate::{GreeterWindow, LockWindow};

type Face = fx::Picture<Option<Box<dyn fx::target::ClockEffect>>>;

/// What the screens are: the lock's, or the login screen's.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Lock,
    Login,
}

/// A screen's window, of either kind.
enum Surface {
    Lock(LockWindow),
    Login(GreeterWindow),
}

enum WeakSurface {
    Lock(slint::Weak<LockWindow>),
    Login(slint::Weak<GreeterWindow>),
}

/// Runs the same code on either kind of window, whose properties have the same names.
macro_rules! each {
    ($surface:expr, $w:ident => $body:expr) => {
        match $surface {
            Surface::Lock($w) => $body,
            Surface::Login($w) => $body,
        }
    };
}

impl Surface {
    fn window(&self) -> &slint::Window {
        each!(self, w => w.window())
    }
    fn gate(&self) -> bool {
        each!(self, w => w.get_gate())
    }
    fn set_gate(&self, gate: bool) {
        each!(self, w => w.set_gate(gate))
    }
    fn set_wallpaper(&self, image: Image) {
        each!(self, w => w.set_wallpaper(image))
    }
    fn set_has_face(&self, has: bool) {
        each!(self, w => w.set_has_face(has))
    }
    fn draft(&self) -> SharedString {
        each!(self, w => w.get_draft())
    }
    fn set_draft(&self, text: SharedString) {
        each!(self, w => w.set_draft(text))
    }
    fn take_keys(&self) {
        each!(self, w => w.invoke_take_keys())
    }
    fn show(&self) {
        let _ = each!(self, w => w.show());
    }
    fn hide(&self) {
        let _ = each!(self, w => w.hide());
    }
    fn weak(&self) -> WeakSurface {
        match self {
            Surface::Lock(w) => WeakSurface::Lock(w.as_weak()),
            Surface::Login(w) => WeakSurface::Login(w.as_weak()),
        }
    }
}

impl WeakSurface {
    fn upgrade(&self) -> Option<Surface> {
        match self {
            WeakSurface::Lock(w) => w.upgrade().map(Surface::Lock),
            WeakSurface::Login(w) => w.upgrade().map(Surface::Login),
        }
    }
}

struct Screen {
    output: String,
    window: Surface,
    face: Option<(Rc<RefCell<Face>>, Rc<slint::Timer>)>,
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.window.hide();
        windows::remove(self.window.window());
        platform::release(self.window.window());
    }
}

/// A wallpaper decoded for a size, or being decoded.
struct Picture {
    key: (PathBuf, u32, u32),
    image: Option<Image>,
}

thread_local! {
    static KIND: Cell<Kind> = const { Cell::new(Kind::Lock) };
    static SCREENS: RefCell<Vec<Screen>> = const { RefCell::new(Vec::new()) };
    static PICTURES: RefCell<Vec<Picture>> = const { RefCell::new(Vec::new()) };
    /// Lets late decodes know the screens they were for are gone.
    static GENERATION: Cell<u64> = const { Cell::new(0) };
    /// The face holds still: nobody has touched the login screen for a while.
    static RESTING: Cell<bool> = const { Cell::new(false) };
}

/// Makes the screens the login screen's from now on.
pub fn use_kind(kind: Kind) {
    KIND.set(kind);
}

/// Shows a window on every output, making those it lacks; the card goes to the focused
/// output unless a screen has it.
pub fn show() {
    let names: Vec<String> = platform::outputs().into_iter().map(|o| o.0).collect();
    for name in &names {
        if !SCREENS.with(|s| s.borrow().iter().any(|s| &s.output == name)) {
            let screen = make(name);
            SCREENS.with(|s| s.borrow_mut().push(screen));
        }
    }
    SCREENS.with(|s| {
        for screen in s.borrow().iter() {
            if !screen.window.window().is_visible() {
                screen.window.show();
            }
        }
    });
    place_gate();
}

/// Outputs came or went: new ones get a window (when `shown`), gone ones lose theirs.
pub fn follow_outputs(shown: bool) {
    let names: Vec<String> = platform::outputs().into_iter().map(|o| o.0).collect();
    SCREENS.with(|s| s.borrow_mut().retain(|screen| names.contains(&screen.output)));
    if shown {
        show();
    } else {
        place_gate();
    }
}

/// An output went: its window goes.
pub fn output_removed(name: &str) {
    drop_screens(|screen| screen.output == name);
}

/// The compositor closed a window's surface, as when its output went.
pub fn closed(window: &slint::Window) {
    drop_screens(|screen| std::ptr::eq(screen.window.window(), window));
}

/// Drops the screens `gone` picks; what was typed on the card goes with it to its new screen.
fn drop_screens(gone: impl Fn(&Screen) -> bool) {
    let draft = SCREENS.with(|s| {
        let mut s = s.borrow_mut();
        let draft = s.iter().find(|screen| gone(screen) && screen.window.gate()).map(|screen| screen.window.draft());
        s.retain(|screen| !gone(screen));
        draft
    });
    place_gate();
    if let Some(draft) = draft {
        SCREENS.with(|s| {
            if let Some(screen) = s.borrow().iter().find(|screen| screen.window.gate()) {
                screen.window.set_draft(draft);
            }
        });
    }
}

/// Lets every window go, with the pictures they showed.
pub fn release_all() {
    GENERATION.set(GENERATION.get() + 1);
    let gone = SCREENS.with(|s| std::mem::take(&mut *s.borrow_mut()));
    drop(gone);
    PICTURES.with(|p| p.borrow_mut().clear());
}

/// Whether any window exists.
pub fn any() -> bool {
    SCREENS.with(|s| !s.borrow().is_empty())
}

/// The outputs with a window, the one with the card marked.
pub fn describe() -> String {
    SCREENS.with(|s| {
        s.borrow()
            .iter()
            .map(|s| format!("{}{}{}", s.output, if s.window.gate() { "*" } else { "" }, if s.window.window().is_visible() { "" } else { " (hidden)" }))
            .collect::<Vec<_>>()
            .join(", ")
    })
}

/// Empties the password typed on `output`'s screen, or on every screen for "".
pub fn clear_draft(output: &str) {
    SCREENS.with(|s| {
        for screen in s.borrow().iter().filter(|s| output.is_empty() || s.output == output) {
            screen.window.set_draft("".into());
        }
    });
}

/// Puts the keys back in the card's field, as when the system asks something new.
pub fn focus_card() {
    SCREENS.with(|s| {
        if let Some(screen) = s.borrow().iter().find(|s| s.window.gate()) {
            screen.window.take_keys();
        }
    });
}

/// A screen without the card took the keyboard or a click: the card moves there, with what
/// was typed so far and `typed` after it.
pub fn claim(output: &str, typed: &str) {
    if !SCREENS.with(|s| s.borrow().iter().any(|s| s.output == output)) {
        return;
    }
    let draft = SCREENS.with(|s| {
        let s = s.borrow();
        let old = s.iter().find(|s| s.window.gate() && s.output != output)?;
        let draft = old.window.draft();
        old.window.set_draft("".into());
        Some(draft)
    });
    let printable = !typed.is_empty() && typed.chars().all(|c| !c.is_control() && !('\u{e000}'..='\u{f8ff}').contains(&c));
    SCREENS.with(|s| {
        let s = s.borrow();
        let Some(new) = s.iter().find(|s| s.output == output) else { return };
        let mut text = draft.map(|d| d.to_string()).unwrap_or_else(|| new.window.draft().to_string());
        if printable {
            text.push_str(typed);
        }
        new.window.set_draft(text.into());
    });
    set_gate(output);
}

/// Gives the card to `output`'s screen alone, and its field the keys. A lock screen that
/// loses the card takes keys itself again, so what is typed there claims the card back
/// rather than going to a hidden field; a login screen without the card takes no keys, and
/// a click claims it.
fn set_gate(output: &str) {
    SCREENS.with(|s| {
        for screen in s.borrow().iter() {
            let gate = screen.output == output;
            let changed = screen.window.gate() != gate;
            if changed {
                screen.window.set_gate(gate);
                if let Surface::Login(w) = &screen.window
                    && let Some(adapter) = platform::adapter_of(w.window())
                {
                    adapter.update_spec(|spec| spec.keyboard = if gate { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None });
                }
                if !gate && let Some((face, _)) = &screen.face {
                    let mut p = face.borrow_mut();
                    p.effect = None;
                    p.release();
                }
            }
            if gate || changed {
                screen.window.take_keys();
            }
        }
    });
}

/// Keeps the card on a screen: where it is, else the focused output, else the first.
fn place_gate() {
    let outputs: Vec<String> = SCREENS.with(|s| s.borrow().iter().map(|s| s.output.clone()).collect());
    if SCREENS.with(|s| s.borrow().iter().any(|s| s.window.gate())) || outputs.is_empty() {
        return;
    }
    let focused = hyprland::focused_monitor();
    let output = if outputs.contains(&focused) { focused } else { outputs[0].clone() };
    set_gate(&output);
}

fn make(output: &str) -> Screen {
    let window = match KIND.get() {
        Kind::Lock => Surface::Lock(platform::with_lock(output, || LockWindow::new().expect("lock window"))),
        Kind::Login => Surface::Login(platform::with_spec(
            LayerSpec {
                namespace: "speshell-greeter".into(),
                layer: Layer::Overlay,
                anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                exclusive_zone: -1,
                output: Some(output.into()),
                ..Default::default()
            },
            || GreeterWindow::new().expect("login window"),
        )),
    };
    match &window {
        Surface::Lock(w) => {
            w.set_output(output.into());
            windows::add(format!("lock:{output}"), windows::Win::Lock(w.clone_strong()));
        }
        Surface::Login(w) => {
            w.set_output(output.into());
            windows::add(format!("greeter:{output}"), windows::Win::Greeter(w.clone_strong()));
        }
    }
    let face = themes::effects_can_draw().then(|| attach_face(&window));
    window.set_has_face(face.is_some() && themes::active().effects.is_some());
    show_wallpaper(output, &window);
    Screen { output: output.to_string(), window, face }
}

/// The theme changed: the faces go, to be made anew, and the wallpaper follows.
pub fn retheme() {
    PICTURES.with(|p| p.borrow_mut().clear());
    SCREENS.with(|s| {
        for screen in s.borrow().iter() {
            if let Some((face, _)) = &screen.face {
                let mut p = face.borrow_mut();
                p.effect = None;
                p.release();
            }
            screen.window.set_has_face(screen.face.is_some() && themes::active().effects.is_some());
            show_wallpaper(&screen.output, &screen.window);
        }
    });
}

/// Another wallpaper while locked: each screen shows it, and the old one's pictures go.
pub fn follow_wallpaper() {
    let wallpaper = themes::active().wallpaper.clone();
    PICTURES.with(|p| p.borrow_mut().retain(|p| Some(&p.key.0) == wallpaper.as_ref()));
    SCREENS.with(|s| s.borrow().iter().for_each(|screen| show_wallpaper(&screen.output, &screen.window)));
}

/// Lets the face hold still, or move again; a login screen's field lets go of the keys too, so
/// its cursor stops blinking.
pub fn rest(resting: bool) {
    if RESTING.replace(resting) != resting {
        SCREENS.with(|s| {
            for screen in s.borrow().iter() {
                if let Surface::Login(w) = &screen.window {
                    w.set_resting(resting);
                }
                if screen.window.gate() {
                    screen.window.window().request_redraw();
                }
            }
        });
    }
}

/// The hands' turns, the date the gate shows, and how long until the next minute.
pub fn clock() -> (f32, f32, SharedString, Duration) {
    let now = chrono::Local::now();
    let minutes = now.minute() as f32;
    let hour_turn = ((now.hour() % 12) as f32 + minutes / 60.0) / 12.0;
    let next = Duration::from_millis((60 - now.timestamp() % 60) as u64 * 1000 + 20);
    (hour_turn, minutes / 60.0, now.format("%A, %-d %B").to_string().into(), next)
}

/// Sets the theme's wallpaper on `window`, decoded at its screen's size on a thread unless a
/// screen of that size has it already.
fn show_wallpaper(output: &str, window: &Surface) {
    let Some(path) = themes::active().wallpaper.clone() else {
        window.set_wallpaper(Image::default());
        return;
    };
    let (w, h) = platform::screen_size(Some(output));
    let scale = platform::scale_of(output);
    let key = (path, (w as f64 * scale).round().max(1.0) as u32, (h as f64 * scale).round().max(1.0) as u32);
    let have = PICTURES.with(|p| p.borrow().iter().find(|p| p.key == key).map(|p| p.image.clone()));
    match have {
        Some(Some(image)) => window.set_wallpaper(image),
        // Being decoded: it is set on every screen of its size when it comes.
        Some(None) => {}
        None => {
            PICTURES.with(|p| p.borrow_mut().push(Picture { key: key.clone(), image: None }));
            let generation = GENERATION.get();
            std::thread::spawn(move || {
                let pixels = themes::wallpaper::decode_cover(&key.0, key.1, key.2).map(|p| SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&p, key.1, key.2));
                let _ = slint::invoke_from_event_loop(move || {
                    if GENERATION.get() != generation {
                        return;
                    }
                    let Some(pixels) = pixels else { return };
                    let image = Image::from_rgba8(pixels);
                    PICTURES.with(|p| {
                        if let Some(p) = p.borrow_mut().iter_mut().find(|p| p.key == key) {
                            p.image = Some(image.clone());
                        }
                    });
                    SCREENS.with(|s| {
                        for screen in s.borrow().iter() {
                            let (w, h) = platform::screen_size(Some(&screen.output));
                            let scale = platform::scale_of(&screen.output);
                            if ((w as f64 * scale).round() as u32, (h as f64 * scale).round() as u32) == (key.1, key.2) {
                                screen.window.set_wallpaper(image.clone());
                            }
                        }
                    });
                });
            });
        }
    }
}

/// The theme's clock face, drawn into `window` before each of its frames while it shows the
/// card.
fn attach_face(window: &Surface) -> (Rc<RefCell<Face>>, Rc<slint::Timer>) {
    let size = Rc::new(Cell::new(0.0));
    let picture = Rc::new(RefCell::new(fx::Picture::new(None, {
        let window = window.weak();
        move |image| {
            if let Some(w) = window.upgrade() {
                each!(&w, w => w.set_face(image));
            }
        }
    })));
    let timer = fx::host::attach(
        window.window(),
        picture.clone(),
        {
            let window = window.weak();
            move |p| {
                let Some(window) = window.upgrade().filter(|w| w.gate()) else { return };
                let want = each!(&window, w => w.get_face_size());
                let active = themes::active();
                let Some(effects) = active.effects.filter(|_| want > 0.0) else { return };
                if p.effect.is_none() || size.get() != want {
                    size.set(want);
                    p.effect = Some(effects.clock_face(&active.fx_palette, 0.0, 0.0, want));
                }
                let now = chrono::Local::now();
                if let Some(face) = p.effect.as_mut() {
                    face.set_time(now.hour() as i32, now.minute() as i32, now.second() as i32);
                    face.set_running(fx::host::frame_rate().is_some() && !RESTING.get());
                }
                p.fit(want, want, window.window().scale_factor());
            }
        },
        |_| {},
        {
            let window = window.weak();
            move || {
                window.upgrade().is_some_and(|w| {
                    let showing = w.window().is_visible() && w.gate();
                    if showing {
                        w.window().request_redraw();
                    }
                    showing
                })
            }
        },
    );
    (picture, timer)
}
