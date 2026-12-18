//! Gate windows shared by the session lock and the greetd login screen: one `GateWindow`
//! per output, wallpaper decoded off-thread, themed clock face drawn on the active gate.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use chrono::Timelike;
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, SharedString};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::GateWindow;
use crate::core::{compositor, windows};
use crate::platform::{self, LayerSpec};
use crate::themes::{self, fx};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Lock,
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

thread_local! {
    static KIND: Cell<Kind> = const { Cell::new(Kind::Lock) };
    static SCREENS: RefCell<Vec<Screen>> = const { RefCell::new(Vec::new()) };
    static PICTURES: RefCell<Vec<Picture>> = const { RefCell::new(Vec::new()) };
    static GENERATION: Cell<u64> = const { Cell::new(0) };
    static RESTING: Cell<bool> = const { Cell::new(false) };
}
fn screens<T>(f: impl FnOnce(&mut Vec<Screen>) -> T) -> T {
    SCREENS.with(|s| f(&mut s.borrow_mut()))
}
fn pictures<T>(f: impl FnOnce(&mut Vec<Picture>) -> T) -> T {
    PICTURES.with(|p| f(&mut p.borrow_mut()))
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

pub fn use_kind(kind: Kind) {
    KIND.set(kind);
}

pub fn show() {
    for (name, _) in platform::outputs() {
        if !screens(|s| s.iter().any(|s| s.output == name)) {
            let screen = make(&name);
            screens(|s| s.push(screen));
        }
    }
    screens(|s| s.iter().filter(|s| !s.window.window().is_visible()).for_each(|s| drop(s.window.show())));
    place_gate();
}

pub fn follow_outputs(shown: bool) {
    let names: Vec<String> = platform::outputs().into_iter().map(|o| o.0).collect();
    drop_screens(|screen| !names.contains(&screen.output));
    if shown {
        show();
    }
}

pub fn output_removed(name: &str) {
    drop_screens(|screen| screen.output == name);
}

pub fn closed(window: &slint::Window) {
    drop_screens(|screen| std::ptr::eq(screen.window.window(), window));
}

fn drop_screens(gone: impl Fn(&Screen) -> bool) {
    let draft = screens(|s| {
        let draft = s.iter().find(|screen| gone(screen) && screen.window.get_gate()).map(|screen| screen.window.get_draft());
        s.retain(|screen| !gone(screen));
        draft
    });
    place_gate();
    if let Some(draft) = draft {
        screens(|s| {
            if let Some(screen) = s.iter().find(|screen| screen.window.get_gate()) {
                screen.window.set_draft(draft);
            }
        });
    }
}

pub fn release_all() {
    GENERATION.set(GENERATION.get() + 1);
    drop(screens(std::mem::take));
    pictures(Vec::clear);
}

pub fn any() -> bool {
    screens(|s| !s.is_empty())
}

pub fn describe() -> String {
    screens(|s| {
        s.iter()
            .map(|s| format!("{}{}{}", s.output, if s.window.get_gate() { "*" } else { "" }, if s.window.window().is_visible() { "" } else { " (hidden)" }))
            .collect::<Vec<_>>()
            .join(", ")
    })
}

pub fn clear_draft(output: &str) {
    screens(|s| s.iter().filter(|s| output.is_empty() || s.output == output).for_each(|s| s.window.set_draft("".into())));
}

pub fn focus_card() {
    screens(|s| {
        if let Some(screen) = s.iter().find(|s| s.window.get_gate()) {
            screen.window.invoke_take_keys();
        }
    });
}

pub fn claim(output: &str, typed: &str) {
    if !screens(|s| s.iter().any(|s| s.output == output)) {
        return;
    }
    if RESTING.get() {
        rest(false);
    }
    let printable = !typed.is_empty() && typed.chars().all(|c| !c.is_control() && !('\u{e000}'..='\u{f8ff}').contains(&c));
    screens(|s| {
        let draft = s.iter().find(|s| s.window.get_gate() && s.output != output).map(|old| {
            let d = old.window.get_draft();
            old.window.set_draft("".into());
            d
        });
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

fn set_gate(output: &str) {
    let login = KIND.get() == Kind::Login;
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

fn place_gate() {
    let outputs = screens(|s| (!s.iter().any(|s| s.window.get_gate())).then(|| s.iter().map(|s| s.output.clone()).collect::<Vec<_>>()));
    let Some(outputs) = outputs.filter(|o| !o.is_empty()) else { return };
    let focused = compositor::focused_output();
    set_gate(if outputs.contains(&focused) { &focused } else { &outputs[0] });
}

fn make(output: &str) -> Screen {
    let (prefix, window) = match KIND.get() {
        Kind::Lock => ("lock", platform::with_lock(output, || GateWindow::new().expect("lock window"))),
        Kind::Login => (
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
    windows::add(format!("{prefix}:{output}"), windows::Win::Gate(window.clone_strong()));
    let face = themes::effects_can_draw().then(|| attach_face(&window));
    window.set_has_face(face.is_some() && themes::active().effects.is_some());
    show_wallpaper(output, &window);
    Screen { output: output.to_string(), window, face }
}

pub fn retheme() {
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

pub fn follow_wallpaper() {
    GENERATION.set(GENERATION.get() + 1);
    let wallpaper = themes::active().wallpaper.clone();
    pictures(|p| p.retain(|p| Some(&p.key.0) == wallpaper.as_ref()));
    screens(|s| s.iter().for_each(|screen| show_wallpaper(&screen.output, &screen.window)));
}

pub fn rest(resting: bool) {
    if RESTING.replace(resting) != resting {
        let login = KIND.get() == Kind::Login;
        screens(|s| {
            for screen in s.iter() {
                if login {
                    screen.window.set_resting(resting);
                }
                if screen.window.get_gate() {
                    screen.window.window().request_redraw();
                }
            }
        });
    }
}

pub fn clock() -> (f32, f32, SharedString, Duration) {
    let now = chrono::Local::now();
    let minutes = now.minute() as f32;
    let hour_turn = ((now.hour() % 12) as f32 + minutes / 60.0) / 12.0;
    let ms_into_min = (now.second() as u64) * 1000 + (now.timestamp_subsec_millis() as u64);
    let next = Duration::from_millis(60_000u64.saturating_sub(ms_into_min % 60_000) + 20);
    (hour_turn, minutes / 60.0, now.format("%A, %-d %B").to_string().into(), next)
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
            Some((a.effects?, a.fx_palette, w.get_face_size(), !RESTING.get()))
        },
        |w| w.get_gate(),
    )
}
