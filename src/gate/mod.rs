//! The gate: the screens of the session lock and of the greetd login, one `GateWindow` per
//! output. One of them holds the prompt; what was typed moves with it, by click, by keyboard
//! focus or as its output goes. The gate draws the wallpaper (decoded off-thread), the themed
//! clock, Caps Lock and the fades: in from what the screen showed, once the wallpaper is there,
//! and out to the desktop. Its field rests after a while without input.
//! What the prompt asks and what an answer does belong to the lock and the greeter.

mod secret;

pub use secret::{Secret, append_line, clean_prompt};

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use slint::{ComponentHandle, Image, SharedString};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::clock;
use crate::core::{compositor, pictures, windows};
use crate::platform::{self, IdleWatchId, LayerSpec};
use crate::themes::{self, fx};
use crate::{Gate, GateRole, GateState, GateWindow, VeilWindow};

/// How long the gate waits without input before its field rests: it gives up the keyboard, so
/// no cursor blinks. The clock runs on, as the power mode lets it.
const REST_AFTER_MS: u32 = 30_000;

/// How long the prompt and clock take to fade out, a little over the views' own time.
const LEAVE: Duration = Duration::from_millis(260);

/// How long the lock's wallpaper takes to clear from over the desktop.
const LIFT: Duration = Duration::from_millis(250);

/// How long the gate waits for a wallpaper that is slow to read before it shows without.
const PATIENCE: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Over the session, on `ext-session-lock-v1` surfaces.
    Lock,
    /// The greetd login, on overlay layer surfaces of its private host.
    Login,
}

struct Screen {
    output: String,
    window: GateWindow,
    face: Option<(Rc<RefCell<fx::host::ClockFace>>, fx::host::HostHandle)>,
    /// What covers the desktop as the lock goes, made ahead for it to show at once.
    veil: Option<Veil>,
}

/// The lock's wallpaper over the desktop. The compositor shows nothing under a lock, so this is
/// what fades once it is gone.
struct Veil(VeilWindow);

impl Veil {
    fn new(output: &str) -> Self {
        let spec = LayerSpec { namespace: "speshell-veil".into(), input: false, ..over(output) };
        Self(platform::with_spec(spec, || VeilWindow::new().expect("veil window")))
    }

    /// Goes up under the lock, showing what that does.
    fn raise(&self, wallpaper: Image) {
        let ground = themes::active().palette.crust;
        crate::slint_set!(self.0, set_wallpaper => wallpaper, set_ground => ground, set_fade => LIFT.as_millis() as i64);
        let _ = self.0.show();
    }

    fn lift(self) {
        self.0.set_lifted(true);
        LIFTING.with_borrow_mut(|l| l.push(self));
        timers(|t| t.lift.start(slint::TimerMode::SingleShot, LIFT, || drop(LIFTING.take())));
    }
}

impl Drop for Veil {
    fn drop(&mut self) {
        let _ = self.0.hide();
        platform::release(self.0.window());
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.window.hide();
        windows::remove(self.window.window());
        platform::release(self.window.window());
    }
}

struct Picture {
    key: (PathBuf, u32, u32),
    image: Option<Image>,
}

#[derive(Default)]
struct Timers {
    minute: slint::Timer,
    leave: slint::Timer,
    lift: slint::Timer,
    rest: Option<IdleWatchId>,
}

thread_local! {
    static ROLE: Cell<Role> = const { Cell::new(Role::Lock) };
    static STATE: RefCell<GateState> = RefCell::new(GateState { user: -1, session: -1, ..Default::default() });
    static SHOWN: Cell<bool> = const { Cell::new(false) };
    static SCREENS: RefCell<Vec<Screen>> = const { RefCell::new(Vec::new()) };
    static PICTURES: RefCell<Vec<Picture>> = const { RefCell::new(Vec::new()) };
    /// What the outputs showed, for the screens about to cover them.
    static BEFORE: RefCell<Vec<(String, pictures::Pixels)>> = const { RefCell::new(Vec::new()) };
    /// What clears from over the desktop.
    static LIFTING: RefCell<Vec<Veil>> = const { RefCell::new(Vec::new()) };
    static GENERATION: Cell<u64> = const { Cell::new(0) };
    static RESTING: Cell<bool> = const { Cell::new(false) };
    static TIMERS: RefCell<Timers> = RefCell::default();
}

/// Changes what every gate window shows.
pub fn set(change: impl FnOnce(&mut GateState)) {
    let state = STATE.with(|s| {
        let mut s = s.borrow_mut();
        change(&mut s);
        s.clone()
    });
    windows::publish("gate", move |w| {
        if let windows::Win::Gate(w) = w {
            w.global::<Gate>().set_state(state.clone());
        }
    });
}

fn screens<T>(f: impl FnOnce(&mut Vec<Screen>) -> T) -> T {
    SCREENS.with(|s| f(&mut s.borrow_mut()))
}
fn pictures<T>(f: impl FnOnce(&mut Vec<Picture>) -> T) -> T {
    PICTURES.with(|p| f(&mut p.borrow_mut()))
}
fn timers<T>(f: impl FnOnce(&mut Timers) -> T) -> T {
    TIMERS.with(|t| f(&mut t.borrow_mut()))
}
fn clear_face(screen: &Screen) {
    if let Some((face, _)) = &screen.face {
        let mut p = face.borrow_mut();
        p.effect.clear();
        p.release();
    }
}
fn physical_size(output: &str) -> (u32, u32) {
    let ((w, h), scale) = (platform::screen_size(Some(output)), platform::scale_of(output));
    ((w as f64 * scale).round().max(1.0) as u32, (h as f64 * scale).round().max(1.0) as u32)
}

/// Sets the gate up for `role`: the lock's or the login's surfaces, Caps Lock, and following
/// outputs, keyboard focus and the theme.
pub fn start(role: Role) {
    ROLE.set(role);
    let shown_role = if role == Role::Login { GateRole::Login } else { GateRole::Lock };
    set(|s| {
        s.role = shown_role;
        s.leaving = false;
        s.caps_lock = platform::caps_lock();
    });
    windows::publish("gate.actions", |w| {
        if let windows::Win::Gate(w) = w {
            // Called from the window's key handling, so the windows change after it returns.
            w.global::<Gate>().on_claim(|o, t| {
                let _ = slint::invoke_from_event_loop(move || claim(&o, &t));
            });
        }
    });
    platform::on_caps_lock(|on| set(|s| s.caps_lock = on));
    platform::on_outputs_changed(follow_outputs);
    platform::on_closed(|window| drop_screens(|screen| std::ptr::eq(screen.window.window(), window)));
    compositor::on_focus_changed(|| claim(&compositor::focused_output(), ""));
    themes::on_change(retheme);
    themes::on_worn(follow_wallpaper);
    // The minute timer doesn't count the time asleep.
    crate::power::session::on_resume(|| {
        if SHOWN.get() {
            tick();
        }
    });
}

/// Reads the wallpaper for every output ahead of `show`, and stops what still clears from the last
/// time, for the screens to look the same until they are covered.
pub fn prepare() {
    LIFTING.with_borrow(|l| {
        if !l.is_empty() {
            l.iter().for_each(|veil| veil.0.invoke_hold());
            timers(|t| t.lift.start(slint::TimerMode::SingleShot, PATIENCE, || drop(LIFTING.take())));
        }
    });
    for output in platform::outputs() {
        read_wallpaper(&output);
    }
}

/// Covers every output, coming in over what each showed.
pub fn show_over(before: Vec<(String, pictures::Pixels)>) {
    BEFORE.set(before);
    show();
    BEFORE.take();
}

/// Covers every output, newly attached ones too, until `release_all`.
pub fn show() {
    SHOWN.set(true);
    for name in platform::outputs() {
        if !screens(|s| s.iter().any(|s| s.output == name)) {
            let screen = make(&name);
            screens(|s| s.push(screen));
        }
    }
    screens(|s| s.iter().filter(|s| !s.window.window().is_visible()).for_each(|s| drop(s.window.show())));
    place_gate(None);
    if timers(|t| !t.minute.running()) {
        tick();
    }
    if timers(|t| t.rest.is_none()) {
        let watch = platform::watch_idle(REST_AFTER_MS, |idle| {
            let _ = slint::invoke_from_event_loop(move || rest(idle));
        });
        timers(|t| t.rest = watch);
    }
}

/// Drops every screen, what was typed with them, and the clock.
pub fn release_all() {
    SHOWN.set(false);
    GENERATION.set(GENERATION.get() + 1);
    for mut screen in screens(std::mem::take) {
        if let Some(veil) = screen.veil.take().filter(|v| v.0.window().is_visible()) {
            veil.lift();
        }
    }
    pictures(Vec::clear);
    let watch = timers(|t| {
        t.minute.stop();
        t.leave.stop();
        t.rest.take()
    });
    if let Some(watch) = watch {
        platform::unwatch_idle(watch);
    }
    RESTING.set(false);
    set(|s| s.leaving = false);
}

/// Fades the prompt and clock out (at once without effects), then runs `then`.
pub fn leave(then: impl FnOnce() + 'static) {
    set(|s| s.leaving = true);
    let fades = fx::host::frame_rate().is_some();
    let fade = if fades { LEAVE } else { Duration::ZERO };
    if fades {
        screens(|s| s.iter().for_each(|s| s.veil.iter().for_each(|veil| veil.raise(s.window.get_wallpaper()))));
    }
    let then = Cell::new(Some(then));
    timers(|t| {
        t.leave.start(slint::TimerMode::SingleShot, fade, move || {
            if let Some(then) = then.take() {
                then();
            }
        })
    });
}

/// Brings the prompt back after `leave`, as when the session lock is asked for again.
pub fn stay() {
    timers(|t| t.leave.stop());
    screens(|s| s.iter().flat_map(|s| &s.veil).for_each(|veil| drop(veil.0.hide())));
    set(|s| s.leaving = false);
    focus_prompt();
}

pub fn describe() -> String {
    screens(|s| {
        s.iter()
            .map(|s| format!("{}{}{}", s.output, if s.window.get_gate() { "*" } else { "" }, if s.window.window().is_visible() { "" } else { " (hidden)" }))
            .collect::<Vec<_>>()
            .join(", ")
    })
}

/// Clears what was typed on `output`'s screen.
pub fn clear_draft(output: &str) {
    screens(|s| s.iter().filter(|s| s.output == output).for_each(|s| s.window.set_draft("".into())));
}

/// Clears what was typed on every screen.
pub fn clear_drafts() {
    screens(|s| s.iter().for_each(|s| s.window.set_draft("".into())));
}

/// Gives the keyboard back to the prompt, as after an error or a question.
pub fn focus_prompt() {
    screens(|s| {
        if let Some(screen) = s.iter().find(|s| s.window.get_gate()) {
            screen.window.invoke_take_keys();
        }
    });
}

/// Moves the prompt to `output`, with what was typed and `typed` after it (a backspace
/// takes a character away). A click, keyboard focus or a key on a resting gate claims it.
fn claim(output: &str, typed: &str) {
    if !screens(|s| s.iter().any(|s| s.output == output)) {
        return;
    }
    if RESTING.get() {
        rest(false);
    }
    let printable = !typed.is_empty() && typed.chars().all(|c| !c.is_control() && !('\u{e000}'..='\u{f8ff}').contains(&c));
    let draft = take_draft(|screen| screen.output != output);
    screens(|s| {
        let Some(new) = s.iter().find(|s| s.output == output) else { return };
        let mut text = draft.map(|d| d.to_string()).unwrap_or_else(|| new.window.get_draft().to_string());
        if typed == "\u{8}" {
            text.pop();
        } else if printable {
            text.push_str(typed);
        }
        new.window.set_draft(text.into());
    });
    set_gate(output);
}

/// Empties the gate's field when `from` matches its screen, giving back what it held.
fn take_draft(from: impl Fn(&Screen) -> bool) -> Option<SharedString> {
    screens(|s| {
        s.iter().find(|screen| screen.window.get_gate() && from(screen)).map(|old| {
            let draft = old.window.get_draft();
            old.window.set_draft("".into());
            draft
        })
    })
}

fn follow_outputs() {
    let names: Vec<String> = platform::outputs();
    drop_screens(|screen| !names.contains(&screen.output));
    if SHOWN.get() {
        show();
    }
}

/// Drops the screens that went. The gate's draft moves to the replacement before it takes the
/// keys, so the cursor lands after it; with no screen left, the draft goes with the screens.
fn drop_screens(gone: impl Fn(&Screen) -> bool) {
    let draft = take_draft(&gone);
    screens(|s| s.retain(|screen| !gone(screen)));
    place_gate(draft);
}

fn set_gate(output: &str) {
    let login = ROLE.get() == Role::Login;
    screens(|s| {
        for screen in s.iter() {
            let gate = screen.output == output;
            let changed = screen.window.get_gate() != gate;
            if changed {
                screen.window.set_gate(gate);
                if login {
                    platform::update_spec(screen.window.window(), |spec| {
                        spec.keyboard = if gate { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None };
                    });
                }
                if !gate {
                    clear_face(screen);
                }
            }
            if gate || changed {
                screen.window.invoke_take_keys();
            }
        }
    });
}

/// Puts the prompt, with `draft` in it, on the focused output, or on the first while the
/// compositor doesn't say, unless a screen holds it already.
fn place_gate(draft: Option<SharedString>) {
    let outputs = screens(|s| (!s.iter().any(|s| s.window.get_gate())).then(|| s.iter().map(|s| s.output.clone()).collect::<Vec<_>>()));
    let Some(outputs) = outputs.filter(|o| !o.is_empty()) else { return };
    let focused = compositor::focused_output();
    let output = if outputs.contains(&focused) { focused } else { outputs[0].clone() };
    if let Some(draft) = draft {
        screens(|s| s.iter().filter(|s| s.output == output).for_each(|s| s.window.set_draft(draft.clone())));
    }
    set_gate(&output);
}

/// A layer over all of `output`.
fn over(output: &str) -> LayerSpec {
    LayerSpec {
        layer: Layer::Overlay,
        anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
        exclusive_zone: -1,
        output: Some(output.into()),
        ..Default::default()
    }
}

/// A screen for `output`: a session lock surface for the lock, an overlay over the private
/// host for the login.
fn make(output: &str) -> Screen {
    let (prefix, window) = match ROLE.get() {
        Role::Lock => ("lock", platform::with_lock(output, || GateWindow::new().expect("lock window"))),
        Role::Login => {
            ("greeter", platform::with_spec(LayerSpec { namespace: "speshell-greeter".into(), ..over(output) }, || GateWindow::new().expect("login window")))
        }
    };
    window.set_output(output.into());
    window.set_resting(RESTING.get());
    windows::add(format!("{prefix}:{output}"), windows::Win::Gate(window.clone_strong()));
    let face = themes::effects_can_draw().then(|| attach_face(&window));
    window.set_has_face(face.is_some() && themes::active().effects.is_some());
    if let Some((_, before)) = BEFORE.with_borrow_mut(|b| b.iter().position(|(name, _)| name == output).map(|i| b.swap_remove(i))) {
        window.set_before(Image::from_rgba8(before));
    }
    come_in(&window);
    show_wallpaper(output, &window);
    let veil = (ROLE.get() == Role::Lock).then(|| Veil::new(output));
    Screen { output: output.to_string(), window, face, veil }
}

/// Has the gate come in once it covers its screen, with its wallpaper unless that takes long.
fn come_in(window: &GateWindow) {
    let _ = window.get_covering();
    let covering = window.as_weak();
    let mut asked = false;
    // Called as a frame is about to be drawn: the first one still shows what was there before.
    platform::add_frame_hook(window.window(), move || {
        if !std::mem::replace(&mut asked, true) {
            let _ = covering.upgrade_in_event_loop(|w| w.set_drawn(true));
        }
        false
    });
    let late = window.as_weak();
    slint::Timer::single_shot(PATIENCE, move || {
        if let Some(w) = late.upgrade() {
            w.set_has_wallpaper(true);
        }
    });
}

fn set_wallpaper(window: &GateWindow, wallpaper: Image) {
    window.set_wallpaper(wallpaper);
    window.set_has_wallpaper(true);
}

fn retheme() {
    GENERATION.set(GENERATION.get() + 1);
    pictures(Vec::clear);
    screens(|s| {
        for screen in s.iter() {
            clear_face(screen);
            screen.window.set_has_face(screen.face.is_some() && themes::active().effects.is_some());
            show_wallpaper(&screen.output, &screen.window);
        }
    });
}

fn follow_wallpaper() {
    GENERATION.set(GENERATION.get() + 1);
    let wallpaper = themes::active().wallpaper.clone();
    pictures(|p| p.retain(|p| Some(&p.key.0) == wallpaper.as_ref()));
    screens(|s| s.iter().for_each(|screen| show_wallpaper(&screen.output, &screen.window)));
}

fn rest(resting: bool) {
    if RESTING.replace(resting) != resting {
        screens(|s| {
            for screen in s.iter() {
                screen.window.set_resting(resting);
            }
        });
    }
}

fn tick() {
    let now = chrono::Local::now();
    set(|s| {
        (s.hour_turn, s.minute_turn) = clock::hands(&now);
        s.date = now.format("%A, %-d %B").to_string().into();
    });
    // Slint doesn't see the themed face's hands, which only move as it's drawn.
    screens(|s| s.iter().filter(|s| s.window.get_gate()).for_each(|s| s.window.window().request_redraw()));
    timers(|t| t.minute.start(slint::TimerMode::SingleShot, clock::until_next_minute(&now), tick));
}

/// Gives a screen its wallpaper, now or as soon as it is read.
fn show_wallpaper(output: &str, window: &GateWindow) {
    if themes::active().wallpaper.is_none() {
        set_wallpaper(window, Image::default());
    } else if let Some(image) = read_wallpaper(output) {
        set_wallpaper(window, image);
    }
}

/// The wallpaper as it covers `output`, or None while it is read, for the screens of that size.
fn read_wallpaper(output: &str) -> Option<Image> {
    let (pw, ph) = physical_size(output);
    let key = (themes::active().wallpaper.clone()?, pw, ph);
    if let Some(read) = pictures(|p| p.iter().find(|p| p.key == key).map(|p| p.image.clone())) {
        return read;
    }
    pictures(|p| p.push(Picture { key: key.clone(), image: None }));
    let generation = GENERATION.get();
    let _ = slint::spawn_local(async move {
        let pixels = pictures::cover(key.0.clone(), key.1, key.2).await;
        if GENERATION.get() != generation {
            return;
        }
        let image = pixels.map(Image::from_rgba8);
        pictures(|p| match &image {
            Some(_) => p.iter_mut().filter(|p| p.key == key).for_each(|p| p.image = image.clone()),
            None => p.retain(|p| p.key != key),
        });
        // One that can't be read leaves the plain background, not the picture from before.
        let image = image.unwrap_or_default();
        screens(|s| {
            for screen in s.iter().filter(|s| physical_size(&s.output) == (key.1, key.2)) {
                set_wallpaper(&screen.window, image.clone());
            }
        });
    });
    None
}

fn attach_face(window: &GateWindow) -> (Rc<RefCell<fx::host::ClockFace>>, fx::host::HostHandle) {
    let (face, handle) = fx::host::attach_dial(window, |w| w.get_gate());
    window.global::<crate::Fx>().on_dial(face.borrow().effect.reporter(window));
    (face, handle)
}
