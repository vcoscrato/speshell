//! The gate: the screens of the session lock and of the greetd login, one `GateWindow` per
//! output. One of them holds the prompt; what was typed moves with it, by click, by keyboard
//! focus or as its output goes. The gate draws the wallpaper (decoded off-thread), the themed
//! clock, Caps Lock and the fade on leaving, and its field rests after a while without input.
//! What the prompt asks and what an answer does belong to the lock and the greeter.

mod secret;

pub use secret::{Secret, append_line, clean_prompt};

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use chrono::Timelike;
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, SharedString};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::core::{compositor, windows};
use crate::platform::{self, IdleWatchId, LayerSpec};
use crate::themes::{self, fx};
use crate::{GateRole, GateWindow};

/// How long the gate waits without input before its field rests: it gives up the keyboard, so
/// no cursor blinks. The clock runs on, as the power mode lets it.
const REST_AFTER_MS: u32 = 30_000;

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
    rest: Option<IdleWatchId>,
}

thread_local! {
    static ROLE: Cell<Role> = const { Cell::new(Role::Lock) };
    static SHOWN: Cell<bool> = const { Cell::new(false) };
    static SCREENS: RefCell<Vec<Screen>> = const { RefCell::new(Vec::new()) };
    static PICTURES: RefCell<Vec<Picture>> = const { RefCell::new(Vec::new()) };
    static GENERATION: Cell<u64> = const { Cell::new(0) };
    static RESTING: Cell<bool> = const { Cell::new(false) };
    static TIMERS: RefCell<Timers> = RefCell::default();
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
        p.effect = None;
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
    windows::publish("gate.role", move |w| {
        if let windows::Win::Gate(w) = w {
            w.global::<crate::GateState>().set_role(shown_role);
        }
    });
    windows::publish("gate.actions", |w| {
        if let windows::Win::Gate(w) = w {
            // Called from the window's key handling, so the windows change after it returns.
            w.global::<crate::GateState>().on_claim(|o, t| {
                let _ = slint::invoke_from_event_loop(move || claim(&o, &t));
            });
        }
    });
    publish_leaving(false);
    let caps = |on: bool| {
        windows::publish("gate.caps", move |w| {
            if let windows::Win::Gate(w) = w {
                w.global::<crate::GateState>().set_caps_lock(on);
            }
        })
    };
    caps(platform::caps_lock());
    platform::on_caps_lock(caps);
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

/// Covers every output, newly attached ones too, until `release_all`.
pub fn show() {
    SHOWN.set(true);
    for (name, _) in platform::outputs() {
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
    drop(screens(std::mem::take));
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
    publish_leaving(false);
}

/// Fades the prompt and clock out (at once without effects), then runs `then`.
pub fn leave(then: impl FnOnce() + 'static) {
    publish_leaving(true);
    let fade = if fx::host::frame_rate().is_some() { Duration::from_millis(320) } else { Duration::ZERO };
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
    publish_leaving(false);
    focus_prompt();
}

fn publish_leaving(leaving: bool) {
    windows::publish("gate.leaving", move |w| {
        if let windows::Win::Gate(w) = w {
            w.global::<crate::GateState>().set_leaving(leaving);
        }
    });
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
    let names: Vec<String> = platform::outputs().into_iter().map(|o| o.0).collect();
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

/// A screen for `output`: a session lock surface for the lock, an overlay over the private
/// host for the login.
fn make(output: &str) -> Screen {
    let (prefix, window) = match ROLE.get() {
        Role::Lock => ("lock", platform::with_lock(output, || GateWindow::new().expect("lock window"))),
        Role::Login => (
            "greeter",
            platform::with_spec(
                LayerSpec {
                    namespace: "speshell-greeter".into(),
                    layer: Layer::Overlay,
                    anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                    exclusive_zone: -1,
                    output: Some(output.into()),
                    ..Default::default()
                },
                || GateWindow::new().expect("login window"),
            ),
        ),
    };
    window.set_output(output.into());
    window.set_resting(RESTING.get());
    windows::add(format!("{prefix}:{output}"), windows::Win::Gate(window.clone_strong()));
    let face = themes::effects_can_draw().then(|| attach_face(&window));
    window.set_has_face(face.is_some() && themes::active().effects.is_some());
    show_wallpaper(output, &window);
    Screen { output: output.to_string(), window, face }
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
    let minutes = now.minute() as f32;
    let hour_turn = ((now.hour() % 12) as f32 + minutes / 60.0) / 12.0;
    let ms_into_min = (now.second() as u64) * 1000 + (now.timestamp_subsec_millis() as u64);
    let next = Duration::from_millis(60_000u64.saturating_sub(ms_into_min % 60_000) + 20);
    let date: SharedString = now.format("%A, %-d %B").to_string().into();
    windows::publish("gate.time", move |w| {
        if let windows::Win::Gate(w) = w {
            crate::slint_set!(w.global::<crate::GateState>(), set_hour_turn => hour_turn, set_minute_turn => minutes / 60.0, set_date => date.clone());
        }
    });
    // Slint doesn't see the themed face's hands, which only move as it's drawn.
    screens(|s| s.iter().filter(|s| s.window.get_gate()).for_each(|s| s.window.window().request_redraw()));
    timers(|t| t.minute.start(slint::TimerMode::SingleShot, next, tick));
}

fn show_wallpaper(output: &str, window: &GateWindow) {
    let Some(path) = themes::active().wallpaper.clone() else {
        return window.set_wallpaper(Image::default());
    };
    let (pw, ph) = physical_size(output);
    let key = (path, pw, ph);
    match pictures(|p| p.iter().find(|p| p.key == key).map(|p| p.image.clone())) {
        Some(Some(image)) => window.set_wallpaper(image),
        Some(None) => {}
        None => {
            pictures(|p| p.push(Picture { key: key.clone(), image: None }));
            let generation = GENERATION.get();
            std::thread::spawn(move || {
                let pixels = themes::wallpaper::decode_cover(&key.0, key.1, key.2).map(|p| SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&p, key.1, key.2));
                let _ = slint::invoke_from_event_loop(move || {
                    if GENERATION.get() != generation {
                        return;
                    }
                    let Some(pixels) = pixels else { return pictures(|p| p.retain(|p| p.key != key)) };
                    let image = Image::from_rgba8(pixels);
                    pictures(|p| {
                        if let Some(p) = p.iter_mut().find(|p| p.key == key) {
                            p.image = Some(image.clone());
                        }
                    });
                    screens(|s| {
                        for screen in s.iter().filter(|s| physical_size(&s.output) == (key.1, key.2)) {
                            screen.window.set_wallpaper(image.clone());
                        }
                    });
                });
            });
        }
    }
}

fn attach_face(window: &GateWindow) -> (Rc<RefCell<fx::host::ClockFace>>, fx::host::HostHandle) {
    fx::host::attach_clock_face(
        window,
        |w, img| w.set_face(img),
        |w| {
            let a = themes::active();
            Some((a.effects?, a.fx_palette, w.get_face_size()))
        },
        |w| w.get_gate(),
    )
}
