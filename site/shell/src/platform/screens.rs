//! The page's screens: elements the shell calls outputs. What the shell shows on one is stacked in it, in the
//! layers of a compositor, with the page's own app windows between the bottom ones and the top.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use slint::{
    LogicalPosition, SharedString, Window,
    platform::{Key, PointerEventButton, WindowEvent},
};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{CanvasRenderingContext2d, Document, Element, HtmlCanvasElement, HtmlElement, HtmlImageElement, KeyboardEvent, PointerEvent, WheelEvent};

use super::{
    LayerWindow, Paint, WindowKind, adapters, clipboard,
    events::{Dim, emit_dim_clicked, emit_wallpaper_shown, set_caps_lock},
    mark_sync, pictures, resize, wake,
};
use crate::themes::wallpaper::Source;

#[wasm_bindgen]
extern "C" {
    /// The page, as the desktop's apps, windows and workspaces.
    #[derive(Clone)]
    pub type Host;

    /// Starts an app, or anything else the shell would run.
    #[wasm_bindgen(method)]
    pub fn run(this: &Host, output: &str, argv: Vec<String>);
    #[wasm_bindgen(method)]
    pub fn focus(this: &Host, window: &str);
    #[wasm_bindgen(method)]
    pub fn workspace(this: &Host, output: &str, id: i32);
    /// Text for the app that has the keyboard.
    #[wasm_bindgen(method)]
    pub fn paste(this: &Host, output: &str, text: &str);
    /// The theme worn, its version and its colors, for the page to wear too.
    #[wasm_bindgen(method)]
    pub fn worn(this: &Host, theme: &str, version: &str, colors: Vec<String>);
    /// The shell copied a text, for the browser's clipboard to have too.
    #[wasm_bindgen(method)]
    pub fn copied(this: &Host, text: &str);
    /// A file was written.
    #[wasm_bindgen(method)]
    pub fn changed(this: &Host, path: &str);
    /// Whether the shell takes the keyboard on a screen.
    #[wasm_bindgen(method)]
    pub fn keyboard(this: &Host, output: &str, taken: bool);
}

pub struct Screen {
    pub name: String,
    element: HtmlElement,
    wallpaper: HtmlElement,
    /// Its size in the shell's pixels.
    size: Cell<(i32, i32)>,
    scale: Cell<f64>,
    /// Whether it is in view: nothing is drawn on one that isn't.
    pub shown: Cell<bool>,
    /// What bars reserve: top, right, bottom, left.
    reserved: Cell<[i32; 4]>,
    /// The window with the keyboard.
    focus: RefCell<Option<Rc<LayerWindow>>>,
    dim: RefCell<Option<Element>>,
    night: HtmlElement,
    _listeners: Vec<Closure<dyn FnMut(KeyboardEvent)>>,
}

thread_local! {
    static SCREENS: RefCell<Vec<Rc<Screen>>> = const { RefCell::new(Vec::new()) };
    static CHANGED: Cell<bool> = const { Cell::new(false) };
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
    static STACK: Cell<u32> = const { Cell::new(0) };
    static WALLPAPER: RefCell<Option<Paint>> = const { RefCell::new(None) };
    static NIGHT: Cell<Option<u32>> = const { Cell::new(None) };
}

pub fn host() -> Host {
    HOST.with_borrow(|h| h.clone()).expect("started")
}

pub fn set_host(host: Host) {
    HOST.set(Some(host));
}

fn document() -> Document {
    super::window().document().expect("a page")
}

fn element(kind: &str, class: &str) -> HtmlElement {
    let made: HtmlElement = document().create_element(kind).expect("an element").unchecked_into();
    made.set_class_name(class);
    made
}

fn style(element: &HtmlElement, set: &[(&str, &str)]) {
    set.iter().for_each(|(name, value)| _ = element.style().set_property(name, value));
}

fn place(element: &HtmlElement, (x, y, w, h): (i32, i32, i32, i32)) {
    style(element, &[("left", &format!("{x}px")), ("top", &format!("{y}px")), ("width", &format!("{w}px")), ("height", &format!("{h}px"))]);
}

/// Where a layer is in a screen's stack; the page's windows go at 2000 and up.
fn depth(layer: Layer) -> u32 {
    let base = match layer {
        Layer::Background => 10,
        Layer::Bottom => 1000,
        Layer::Top => 4000,
        Layer::Overlay => 6000,
    };
    STACK.set(STACK.get() + 1);
    base + STACK.get()
}

pub fn screens() -> Vec<Rc<Screen>> {
    SCREENS.with_borrow(Clone::clone)
}

pub fn named(name: &str) -> Option<Rc<Screen>> {
    SCREENS.with_borrow(|s| s.iter().find(|s| s.name == name).cloned())
}

pub fn outputs() -> Vec<String> {
    screens().iter().map(|s| s.name.clone()).collect()
}

pub fn scale_of(name: &str) -> f64 {
    named(name).map_or(1.0, |s| s.scale.get())
}

pub fn screen_size(name: Option<&str>) -> (i32, i32) {
    name.and_then(named).or_else(|| screens().into_iter().next()).map_or((1920, 1080), |s| s.size.get())
}

pub(super) fn take_changed() -> bool {
    CHANGED.replace(false)
}

/// Makes an element of the page a screen, or takes its new size.
pub fn add_screen(name: &str, element: HtmlElement, width: i32, height: i32, scale: f64) {
    if let Some(screen) = named(name) {
        if screen.size.replace((width, height)) != (width, height) || screen.scale.replace(scale) != scale {
            for a in adapters() {
                a.spec_dirty.set(true);
            }
            CHANGED.set(true);
            mark_sync();
        }
        return;
    }
    let wallpaper = self::element("div", "speshell-wallpaper");
    let night = self::element("div", "speshell-night");
    let _ = element.append_child(&wallpaper);
    let _ = element.append_child(&night);
    let listener = |pressed: bool| {
        let name = name.to_string();
        Closure::<dyn FnMut(KeyboardEvent)>::new(move |event: KeyboardEvent| key(&name, &event, pressed))
    };
    let listeners = vec![listener(true), listener(false)];
    for (kind, listener) in ["keydown", "keyup"].into_iter().zip(&listeners) {
        let _ = element.add_event_listener_with_callback(kind, listener.as_ref().unchecked_ref());
    }
    let screen = Rc::new(Screen {
        name: name.into(),
        element,
        wallpaper,
        size: Cell::new((width, height)),
        scale: Cell::new(scale),
        shown: Cell::new(false),
        reserved: Cell::default(),
        focus: RefCell::default(),
        dim: RefCell::default(),
        night,
        _listeners: listeners,
    });
    SCREENS.with_borrow_mut(|s| s.push(screen.clone()));
    if let Some(paint) = WALLPAPER.with_borrow(Clone::clone) {
        paint_wallpaper(&screen, &paint);
    }
    warm(&screen);
    CHANGED.set(true);
    mark_sync();
}

#[allow(dead_code)]
pub fn remove_screen(name: &str) {
    SCREENS.with_borrow_mut(|s| s.retain(|s| s.name != name));
    CHANGED.set(true);
    mark_sync();
}

/// Whether the visitor sees the screen.
pub fn show_screen(name: &str, shown: bool) {
    if let Some(screen) = named(name)
        && screen.shown.replace(shown) != shown
    {
        wake();
    }
}

fn paint_wallpaper(screen: &Rc<Screen>, paint: &Paint) {
    let Source::File(path) = &paint.0 else {
        if let Source::Default(crust, ..) = &paint.0 {
            style(&screen.wallpaper, &[("background", &format!("rgb({} {} {})", crust[0], crust[1], crust[2]))]);
            screen.wallpaper.set_inner_html("");
        }
        emit_wallpaper_shown(&screen.name);
        return;
    };
    let (screen, path) = (screen.clone(), path.clone());
    let _ = slint::spawn_local(async move {
        let picture = pictures::load(pictures::address(&path, false)).await;
        let current = WALLPAPER.with_borrow(|w| matches!(w, Some(Paint(Source::File(p))) if *p == path));
        if let Some(picture) = picture.filter(|_| current) {
            let shown: HtmlImageElement = picture.clone_node().expect("a picture").unchecked_into();
            shown.set_alt("");
            shown.set_draggable(false);
            // Decoded already, as the first is.
            let _ = wasm_bindgen_futures::JsFuture::from(shown.decode()).await;
            screen.wallpaper.replace_children_with_node_1(&shown);
        }
        emit_wallpaper_shown(&screen.name);
    });
}

pub(super) fn set_wallpaper(paint: Option<Paint>) {
    WALLPAPER.set(paint.clone());
    for screen in screens() {
        match &paint {
            Some(paint) => paint_wallpaper(&screen, paint),
            None => screen.wallpaper.set_inner_html(""),
        }
    }
}

/// What white turns to at a color temperature, from 1000 to 6600 K.
fn warmth(kelvin: u32) -> [f64; 3] {
    let t = f64::from(kelvin) / 100.0;
    let green = (99.47 * t.ln() - 161.12).clamp(0.0, 255.0);
    let blue = if t <= 19.0 { 0.0 } else { (138.52 * (t - 10.0).ln() - 305.04).clamp(0.0, 255.0) };
    [255.0, green, blue]
}

fn warm(screen: &Screen) {
    let color = NIGHT.get().map_or("transparent".into(), |k| {
        let [r, g, b] = warmth(k);
        format!("rgb({r:.0} {g:.0} {b:.0})")
    });
    style(&screen.night, &[("background", &color)]);
}

pub(super) fn set_night_light(kelvin: Option<u32>) {
    NIGHT.set(kelvin);
    screens().iter().for_each(|s| warm(s));
}

pub(super) fn set_dim(dim: Option<Dim>) {
    let on = dim.as_ref().map(|(_, output, _)| output.clone().or_else(|| outputs().into_iter().next()).unwrap_or_default());
    for screen in screens() {
        if Some(&screen.name) != on.as_ref()
            && let Some(old) = screen.dim.take()
        {
            old.remove();
        }
    }
    let (Some(([r, g, b, a], _, hole)), Some(screen)) = (dim, on.and_then(|name| named(&name))) else { return };
    let made = screen.dim.borrow().clone();
    let shade: HtmlElement = made.map(JsCast::unchecked_into).unwrap_or_else(|| {
        let shade = element("div", "speshell-dim");
        style(&shade, &[("z-index", &depth(Layer::Overlay).to_string())]);
        shade.set_onpointerdown(Some(&Closure::<dyn FnMut()>::new(emit_dim_clicked).into_js_value().unchecked_into()));
        let _ = screen.element.append_child(&shade);
        screen.dim.replace(Some(shade.clone().into()));
        shade
    });
    // Slint's is premultiplied.
    let part = |c: f32| if a > 0.0 { c / a * 255.0 } else { 0.0 };
    let color = format!("rgb({} {} {} / {a})", part(r), part(g), part(b));
    let clip = hole.map_or("none".into(), |(x, y, w, h)| {
        let (right, bottom) = (x + w, y + h);
        format!("polygon(evenodd, 0 0, 100% 0, 100% 100%, 0 100%, 0 0, {x}px {y}px, {right}px {y}px, {right}px {bottom}px, {x}px {bottom}px, {x}px {y}px)")
    });
    style(&shade, &[("background", &color), ("clip-path", &clip)]);
}

/// A window's canvas on a screen, and the part of it that takes the pointer.
pub(super) struct Mapped {
    pub screen: Rc<Screen>,
    canvas: HtmlCanvasElement,
    pub picture: CanvasRenderingContext2d,
    pub hit: HtmlElement,
    _pointer: Vec<Closure<dyn FnMut(PointerEvent)>>,
    _wheel: Closure<dyn FnMut(WheelEvent)>,
}

impl LayerWindow {
    pub(super) fn map(self: &Rc<Self>, screen: Rc<Screen>) {
        let layer = match &self.kind {
            WindowKind::Layer(spec) => spec.borrow().layer,
            WindowKind::Lock(_) => Layer::Overlay,
        };
        let name = match &self.kind {
            WindowKind::Layer(spec) => spec.borrow().namespace.clone(),
            WindowKind::Lock(_) => "speshell-lock".into(),
        };
        let canvas: HtmlCanvasElement = element("canvas", &format!("speshell-window {name}")).unchecked_into();
        let _ = canvas.set_attribute("aria-hidden", "true");
        let picture: CanvasRenderingContext2d = canvas.get_context("2d").expect("a context").expect("a context").unchecked_into();
        let hit = element("div", "speshell-hit");
        let depth = depth(layer).to_string();
        style(&canvas, &[("z-index", &depth)]);
        style(&hit, &[("z-index", &depth), ("cursor", self.cursor.get())]);
        let _ = screen.element.append_child(&canvas);
        let _ = screen.element.append_child(&hit);
        let pointer = ["pointermove", "pointerdown", "pointerup", "pointerleave", "pointercancel"].map(|kind| {
            let weak = Rc::downgrade(self);
            let listener = Closure::<dyn FnMut(PointerEvent)>::new(move |event: PointerEvent| {
                if let Some(a) = weak.upgrade() {
                    a.pointer(kind, &event);
                }
            });
            let _ = hit.add_event_listener_with_callback(kind, listener.as_ref().unchecked_ref());
            listener
        });
        let weak = Rc::downgrade(self);
        let wheel = Closure::<dyn FnMut(WheelEvent)>::new(move |event: WheelEvent| {
            if let Some(a) = weak.upgrade() {
                a.wheel(&event);
            }
        });
        let options = web_sys::AddEventListenerOptions::new();
        options.set_passive(false);
        let _ = hit.add_event_listener_with_callback_and_add_event_listener_options("wheel", wheel.as_ref().unchecked_ref(), &options);
        self.mapped.replace(Some(Mapped { screen, canvas, picture, hit, _pointer: pointer.into(), _wheel: wheel }));
        self.request_draw();
    }

    fn request_draw(&self) {
        use slint::platform::WindowAdapter;
        self.request_redraw();
    }

    pub(super) fn unmap(&self) {
        let Some(m) = self.mapped.take() else { return };
        let taken = m.screen.focus.borrow().as_ref().is_some_and(|f| std::ptr::eq(&**f, self));
        if taken {
            m.screen.focus.take();
            self.window.dispatch_event(WindowEvent::WindowActiveChanged(false));
        }
        self.window.dispatch_event(WindowEvent::PointerExited);
        m.canvas.remove();
        m.hit.remove();
    }

    /// Puts the window where its spec has it, at the size it asks for.
    pub(super) fn place(&self) {
        let mapped = self.mapped.borrow();
        let Some(m) = &*mapped else { return };
        let (sw, sh) = m.screen.size.get();
        let WindowKind::Layer(spec) = &self.kind else {
            let all = (0, 0, sw, sh);
            place(&m.canvas, all);
            place(&m.hit, all);
            let _ = m.hit.style().set_property("pointer-events", "auto");
            let (scale, picture) = (m.screen.scale.get(), m.canvas.clone());
            drop(mapped);
            return self.fit(&picture, (sw, sh), scale);
        };
        let spec = spec.borrow().clone();
        let (rt, rr, rb, rl) = spec.room;
        let [top, right, bottom, left] = if spec.exclusive_zone == 0 { m.screen.reserved.get() } else { [0; 4] };
        let (pw, ph) = self.preferred.get();
        let margin = (spec.margin.0 - rt, spec.margin.1 - rr, spec.margin.2 - rb, spec.margin.3 - rl);
        // Along each axis: where the space starts, its length, the margins, what is asked for, and the ends held.
        let along = |start: i32, space: i32, before: i32, after: i32, asked: u32, rims: i32, preferred: f32, low: bool, high: bool| {
            let length = match asked {
                0 if low && high => space - before - after,
                0 => (preferred.ceil() as i32).max(1),
                asked => asked as i32 + rims,
            };
            let at = match (low, high) {
                (true, false) => start + before,
                (false, true) => start + space - after - length,
                _ => start + (space + before - after - length) / 2,
            };
            (at, length)
        };
        let held = |edge| spec.anchor.contains(edge);
        let (x, w) = along(left, sw - left - right, margin.3, margin.1, spec.size.0, rl + rr, pw, held(Anchor::LEFT), held(Anchor::RIGHT));
        let (y, h) = along(top, sh - top - bottom, margin.0, margin.2, spec.size.1, rt + rb, ph, held(Anchor::TOP), held(Anchor::BOTTOM));
        place(&m.canvas, (x, y, w, h));
        place(&m.hit, (x + rl, y + rt, w - rl - rr, h - rt - rb));
        let touch = if spec.keyboard == KeyboardInteractivity::None { "pan-y" } else { "none" };
        style(&m.hit, &[("pointer-events", if spec.input { "auto" } else { "none" }), ("touch-action", touch)]);
        let (scale, picture) = (m.screen.scale.get(), m.canvas.clone());
        drop(mapped);
        self.fit(&picture, (w, h), scale);
    }

    fn fit(&self, canvas: &HtmlCanvasElement, (w, h): (i32, i32), scale: f64) {
        resize(self, (w as f32, h as f32), scale as f32);
        let size = self.size.get();
        if (canvas.width(), canvas.height()) != (size.width, size.height) {
            canvas.set_width(size.width);
            canvas.set_height(size.height);
            self.request_draw();
        }
    }

    /// Where an event is in the window, whatever the page scales the screen by.
    fn position(&self, x: i32, y: i32) -> Option<LogicalPosition> {
        let mapped = self.mapped.borrow();
        let m = mapped.as_ref()?;
        let area = m.canvas.get_bounding_client_rect();
        let size = self.size.get().to_logical(self.window.scale_factor());
        let along = |at: i32, start: f64, length: f64, own: f32| ((f64::from(at) - start) / length.max(1.0)) as f32 * own;
        Some(LogicalPosition::new(along(x, area.left(), area.width(), size.width), along(y, area.top(), area.height(), size.height)))
    }

    fn pointer(self: &Rc<Self>, kind: &str, event: &PointerEvent) {
        let Some(position) = self.position(event.client_x(), event.client_y()) else { return };
        let button = match event.button() {
            0 => PointerEventButton::Left,
            1 => PointerEventButton::Middle,
            2 => PointerEventButton::Right,
            _ => PointerEventButton::Other,
        };
        let touch = event.pointer_type() == "touch";
        let send = |e| self.window.dispatch_event(e);
        match kind {
            "pointermove" => send(WindowEvent::PointerMoved { position }),
            "pointerdown" => {
                if let Some(m) = &*self.mapped.borrow() {
                    let _ = m.hit.set_pointer_capture(event.pointer_id());
                }
                self.take_keyboard();
                if touch {
                    send(WindowEvent::PointerMoved { position });
                }
                send(WindowEvent::PointerPressed { position, button });
            }
            "pointerup" => {
                send(WindowEvent::PointerReleased { position, button });
                if touch {
                    send(WindowEvent::PointerExited);
                }
            }
            _ => send(WindowEvent::PointerExited),
        }
        wake();
    }

    /// A wheel over the shell moves the page, unless the visitor is using the screen or is at the
    /// bar, too thin to be in anyone's way.
    fn wheel(&self, event: &WheelEvent) {
        let bar = matches!(&self.kind, WindowKind::Layer(spec) if spec.borrow().namespace == "speshell-bar");
        let using = self.mapped.borrow().as_ref().is_some_and(|m| {
            let has = document().active_element();
            has.is_some_and(|has| m.screen.element.contains(Some(&has)))
        });
        let Some(position) = self.position(event.client_x(), event.client_y()).filter(|_| bar || using) else { return };
        event.prevent_default();
        let lines = if event.delta_mode() == WheelEvent::DOM_DELTA_LINE { 20.0 } else { 1.0 };
        let delta = |v: f64| -(v * lines) as f32;
        self.window.dispatch_event(WindowEvent::PointerScrolled { position, delta_x: delta(event.delta_x()), delta_y: delta(event.delta_y()) });
        wake();
    }

    /// Whether the keyboard may come to the window, and whether it does on its own.
    fn wants_keyboard(&self) -> (bool, bool) {
        match &self.kind {
            WindowKind::Lock(_) => (true, true),
            WindowKind::Layer(spec) => match spec.borrow().keyboard {
                KeyboardInteractivity::None => (false, false),
                KeyboardInteractivity::OnDemand => (true, false),
                KeyboardInteractivity::Exclusive => (true, true),
            },
        }
    }

    fn take_keyboard(self: &Rc<Self>) {
        let screen = self.mapped.borrow().as_ref().map(|m| m.screen.clone());
        if let Some(screen) = screen.filter(|_| self.wants_keyboard().0) {
            give_keyboard(&screen, Some(self.clone()));
        }
    }
}

fn give_keyboard(screen: &Screen, to: Option<Rc<LayerWindow>>) {
    let same = match (&*screen.focus.borrow(), &to) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    };
    if same {
        return;
    }
    let taken = to.is_some();
    if let Some(was) = screen.focus.replace(to.clone()) {
        was.window.dispatch_event(WindowEvent::WindowActiveChanged(false));
    }
    if let Some(now) = to {
        now.window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    }
    host().keyboard(&screen.name, taken);
}

/// Gives each screen's keyboard to the window on it that wants it, the last mapped of several.
pub(super) fn focus() {
    let all = adapters();
    for screen in screens() {
        let here = |a: &&Rc<LayerWindow>| a.mapped.borrow().as_ref().is_some_and(|m| Rc::ptr_eq(&m.screen, &screen));
        let depth = |a: &&Rc<LayerWindow>| {
            a.mapped.borrow().as_ref().and_then(|m| m.canvas.style().get_property_value("z-index").ok()?.parse::<u32>().ok()).unwrap_or(0)
        };
        let held = screen.focus.borrow().clone();
        let next = all.iter().filter(here).filter(|a| a.wants_keyboard().1).max_by_key(depth).cloned();
        let next = next.or_else(|| held.filter(|h| all.iter().filter(here).any(|a| Rc::ptr_eq(a, h)) && h.wants_keyboard().0));
        give_keyboard(&screen, next);
    }
}

/// Has the screen's page element take the room its bars reserve; true where that changed.
pub(super) fn reserve() -> bool {
    let mut changed = false;
    for screen in screens() {
        let mut reserved = [0; 4];
        for a in adapters() {
            let WindowKind::Layer(spec) = &a.kind else { continue };
            if !a.mapped.borrow().as_ref().is_some_and(|m| Rc::ptr_eq(&m.screen, &screen)) {
                continue;
            }
            let spec = spec.borrow();
            if spec.exclusive_zone > 0 {
                let edge = if spec.anchor.contains(Anchor::TOP) { 0 } else { 2 };
                let margin = if edge == 0 { spec.margin.0 } else { spec.margin.2 };
                reserved[edge] = reserved[edge].max(spec.exclusive_zone + margin);
            }
        }
        if screen.reserved.replace(reserved) != reserved {
            changed = true;
            style(&screen.element, &[("--reserved-top", &format!("{}px", reserved[0])), ("--reserved-bottom", &format!("{}px", reserved[2]))]);
        }
    }
    changed
}

fn key_text(key: &str) -> Option<SharedString> {
    Some(match key {
        "F2" => Key::F2.into(),
        "Escape" => Key::Escape.into(),
        "Enter" => Key::Return.into(),
        "Backspace" => Key::Backspace.into(),
        "Delete" => Key::Delete.into(),
        "Tab" => Key::Tab.into(),
        "ArrowLeft" => Key::LeftArrow.into(),
        "ArrowRight" => Key::RightArrow.into(),
        "ArrowUp" => Key::UpArrow.into(),
        "ArrowDown" => Key::DownArrow.into(),
        "Home" => Key::Home.into(),
        "End" => Key::End.into(),
        "PageUp" => Key::PageUp.into(),
        "PageDown" => Key::PageDown.into(),
        "Control" => Key::Control.into(),
        "Shift" => Key::Shift.into(),
        "Alt" => Key::Alt.into(),
        "Meta" => Key::Meta.into(),
        text if text.chars().count() == 1 => text.into(),
        _ => return None,
    })
}

/// A key pressed on a screen, for the window that has its keyboard.
fn key(name: &str, event: &KeyboardEvent, pressed: bool) {
    set_caps_lock(event.get_modifier_state("CapsLock"));
    let Some(window) = named(name).and_then(|s| s.focus.borrow().clone()) else { return };
    let key = event.key();
    let command = event.ctrl_key() || event.meta_key();
    // The browser's own, and pasting, which it tells of apart (`paste`).
    if command && matches!(key.as_str(), "v" | "V" | "r" | "R" | "t" | "w" | "l" | "n") {
        return;
    }
    let shifted_tab = key == "Tab" && event.shift_key();
    let Some(text) = (if shifted_tab { Some(Key::Backtab.into()) } else { key_text(&key) }) else { return };
    event.prevent_default();
    event.stop_propagation();
    press(&window.window, text, pressed, event.repeat());
}

fn press(window: &Window, text: SharedString, pressed: bool, repeated: bool) {
    window.dispatch_event(match (pressed, repeated) {
        (true, false) => WindowEvent::KeyPressed { text },
        (true, true) => WindowEvent::KeyPressRepeated { text },
        (false, _) => WindowEvent::KeyReleased { text },
    });
    wake();
}

/// Presses keys for the visitor: a named key, or each of a text's characters.
pub fn type_text(name: &str, text: &str) {
    let Some(window) = named(name).and_then(|s| s.focus.borrow().clone()) else { return };
    let keys: Vec<SharedString> = key_text(text).map_or_else(|| text.chars().map(|c| c.to_string().into()).collect(), |key| vec![key]);
    for key in keys {
        press(&window.window, key.clone(), true, false);
        press(&window.window, key, false, false);
    }
}

/// Pastes what the browser's clipboard holds into the window with the keyboard; false when none has it.
pub fn paste(name: &str, text: &str) -> bool {
    let Some(window) = named(name).and_then(|s| s.focus.borrow().clone()) else { return false };
    if clipboard::text().as_deref() != Some(text) {
        clipboard::copied(text);
    }
    let control: SharedString = Key::Control.into();
    press(&window.window, control.clone(), true, false);
    press(&window.window, "v".into(), true, false);
    press(&window.window, "v".into(), false, false);
    press(&window.window, control, false, false);
    true
}
