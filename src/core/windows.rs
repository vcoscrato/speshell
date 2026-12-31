//! The window registry. Slint gives every window its own copy of each global, so a part
//! publishes its state here once: the registry applies it to every open window, and to
//! each window made later. A part's lists are shared `Rc<VecModel>`s, set once per window
//! and changed in place.

use std::{cell::RefCell, rc::Rc};

use slint::ComponentHandle;

use crate::platform;

/// Calls multiple setter/handler methods on a Slint global or component handle.
#[macro_export]
macro_rules! slint_set {
    ($g:expr, $($m:ident => $v:expr),+ $(,)?) => {{
        let __g = &$g;
        $(__g.$m($v);)+
    }};
}

// Slint implements Global separately for each exported window type. Keep the
// exhaustive dispatch here so every caller can use the same typed accessors.
macro_rules! windows {
    ($($variant:ident($component:ident)),+ $(,)?) => {
        pub enum Win {
            $($variant(crate::$component)),+
        }

        impl Win {
            pub fn window(&self) -> &slint::Window {
                match self {
                    $(Self::$variant(w) => w.window()),+
                }
            }

            pub fn global<'a, G>(&'a self) -> G
            where
                $(G: slint::Global<'a, crate::$component>,)+
            {
                match self {
                    $(Self::$variant(w) => w.global::<G>()),+
                }
            }
        }
    };
}

windows! {
    Bar(BarWindow),
    Pill(PillWindow),
    Launcher(LauncherWindow),
    Panel(PanelWindow),
    Notes(NotesWindow),
    ConfigError(ConfigErrorWindow),
    Toasts(ToastWindow),
    Osd(OsdWindow),
    Gate(GateWindow),
    Polkit(PolkitWindow),
    Dictation(DictationWindow),
    Tooltip(TooltipWindow),
    Select(SelectWindow),
    Annotate(AnnotateWindow),
}

type Apply = Rc<dyn Fn(&Win)>;

thread_local! {
    static WINDOWS: RefCell<Vec<(String, Rc<Win>)>> = const { RefCell::new(Vec::new()) };
    static STATES: RefCell<Vec<(&'static str, Apply)>> = const { RefCell::new(Vec::new()) };
}

/// Keeps `win` by `name` and gives it every part's state.
pub fn add(name: impl Into<String>, win: Win) {
    let win = Rc::new(win);
    for apply in STATES.with_borrow(|s| s.iter().map(|(_, a)| a.clone()).collect::<Vec<_>>()) {
        apply(&win);
    }
    WINDOWS.with_borrow_mut(|w| w.push((name.into(), win)));
}

/// Keeps `win` by `name`, with room around it for its shadow.
pub fn add_with_room(name: impl Into<String>, win: Win) {
    let room = win.global::<crate::Shadow>().get_room() as i32;
    platform::update_spec(win.window(), |spec| spec.room = (room, room, room, room));
    add(name, win);
}

/// Closes a window for good, as its part drops it.
pub fn close(window: &slint::Window) {
    let _ = window.hide();
    WINDOWS.with_borrow_mut(|w| w.retain(|(_, win)| !std::ptr::eq(win.window(), window)));
    platform::release(window);
}

/// Calls `gone` when the compositor closes the window kept by `name`, or one of those kept by `name:output`.
pub fn on_closed(name: &'static str, gone: impl Fn() + 'static) {
    platform::on_closed(move |closed| {
        let ours = |n: &str| n.split(':').next() == Some(name);
        if WINDOWS.with_borrow(|w| w.iter().any(|(n, win)| ours(n) && std::ptr::eq(win.window(), closed))) {
            gone();
        }
    });
}

/// Publishes a part's state as `apply`, which sets it on a window: on every window now,
/// and on each made later. A key's state replaces what it last published.
pub fn publish(key: &'static str, apply: impl Fn(&Win) + 'static) {
    let apply: Apply = Rc::new(apply);
    STATES.with(|s| {
        let mut s = s.borrow_mut();
        match s.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) => entry.1 = apply.clone(),
            None => s.push((key, apply.clone())),
        }
    });
    for win in all() {
        apply(&win);
    }
}

/// Every window, in the order they came.
pub fn all() -> Vec<Rc<Win>> {
    WINDOWS.with_borrow(|w| w.iter().map(|(_, win)| win.clone()).collect())
}

/// The window kept by `name`.
pub fn named(name: &str) -> Option<Rc<Win>> {
    WINDOWS.with_borrow(|w| w.iter().find(|(n, _)| n == name).map(|(_, win)| win.clone()))
}

/// The names windows are kept by.
pub fn names() -> Vec<String> {
    WINDOWS.with_borrow(|w| w.iter().map(|(n, _)| n.clone()).collect())
}

/// Asks every shown window for a frame (an effect's rate changed, say).
pub fn redraw_all() {
    for win in all() {
        win.window().request_redraw();
    }
}

/// Saves what a window shows, over its theme's base colour, as a PNG (to check effects
/// without capturing the screen).
pub fn snap(win: &Win, path: &str) -> String {
    let shot = match win.window().take_snapshot() {
        Ok(s) => s,
        Err(e) => return e.to_string(),
    };
    let bg = win.global::<crate::Theme>().get_bg();
    let bg = [bg.red() as u32, bg.green() as u32, bg.blue() as u32];
    // The software renderer's snapshot is straight alpha; GL's premultiplied.
    let premultiplied = crate::platform::gl::enabled();
    let mut straight_alpha = 0;
    let mut out = Vec::with_capacity(shot.as_bytes().len());
    for p in shot.as_bytes().as_chunks::<4>().0 {
        let a = p[3] as u32;
        if p[..3].iter().any(|&c| c as u32 > a) {
            straight_alpha += 1;
        }
        for k in 0..3 {
            let c = if premultiplied { p[k] as u32 } else { p[k] as u32 * a / 255 };
            out.push((c + bg[k] * (255 - a) / 255).min(255) as u8);
        }
        out.push(255);
    }
    match image::save_buffer(path, &out, shot.width(), shot.height(), image::ExtendedColorType::Rgba8) {
        Ok(()) => format!("{}x{} saved; {straight_alpha} pixels brighter than their alpha", shot.width(), shot.height()),
        Err(e) => e.to_string(),
    }
}
