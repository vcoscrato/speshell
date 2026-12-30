//! The page's screen: an element the shell calls an output. What the shell shows is stacked in it, in the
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
    LayerWindow, WindowKind, adapters, clipboard,
    events::set_caps_lock,
    follow,
    listeners::{Shade, emit_dim_clicked, emit_clicked, emit_wallpaper_shown},
    mark_sync, resize, wake,
};
use crate::{core::pictures, themes::wallpaper::Source};

#[wasm_bindgen]
extern "C" {
    /// The page, as the desktop's apps, windows and workspaces.
    #[derive(Clone)]
    pub type Host;

    /// Starts an app, or anything else the shell would run.
    #[wasm_bindgen(method)]
    pub fn run(this: &Host, argv: Vec<String>);
    #[wasm_bindgen(method)]
    pub fn focus(this: &Host, window: &str);
    #[wasm_bindgen(method)]
    pub fn workspace(this: &Host, id: i32);
    /// The one workspace whose windows leave room at the left, 0 for none.
    #[wasm_bindgen(method)]
    pub fn room(this: &Host, workspace: i32, room: i32);
    /// Text for the app that has the keyboard.
    #[wasm_bindgen(method)]
    pub fn paste(this: &Host, text: &str);
    /// The theme worn, its version and its colors, for the page to wear too.
    #[wasm_bindgen(method)]
    pub fn worn(this: &Host, theme: &str, version: &str, colors: Vec<String>);
    /// The shell copied a text, for the browser's clipboard to have too.
    #[wasm_bindgen(method)]
    pub fn copied(this: &Host, text: &str);
    /// A file was written.
    #[wasm_bindgen(method)]
    pub fn changed(this: &Host, path: &str);
    /// How bright the screens are, in percent.
    #[wasm_bindgen(method)]
    pub fn brightness(this: &Host, percent: i32);
    /// Whether the shell takes the keyboard.
    #[wasm_bindgen(method)]
    pub fn keyboard(this: &Host, taken: bool);
}

/// What the shell calls the screen.
pub const OUTPUT: &str = "DP-1";

pub struct Screen {
    element: HtmlElement,
    wallpaper: HtmlElement,
    /// Its size in the shell's pixels.
    size: Cell<(i32, i32)>,
    scale: Cell<f64>,
    /// What bars reserve: top, right, bottom, left.
    reserved: Cell<[i32; 4]>,
    /// The window with the keyboard.
    focus: RefCell<Option<Rc<LayerWindow>>>,
    dim: RefCell<Option<Element>>,
    night: HtmlElement,
    _listeners: Vec<Closure<dyn FnMut(KeyboardEvent)>>,
    _press: Closure<dyn FnMut(PointerEvent)>,
}

thread_local! {
    static SCREEN: RefCell<Option<Rc<Screen>>> = const { RefCell::new(None) };
    static CHANGED: Cell<bool> = const { Cell::new(false) };
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
    static STACK: Cell<u32> = const { Cell::new(0) };
    static WALLPAPER: RefCell<Option<Source>> = const { RefCell::new(None) };
    static DIM_CLICK: Closure<dyn FnMut()> = Closure::new(emit_dim_clicked);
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

/// The screen, once the page has made it.
pub(super) fn the() -> Option<Rc<Screen>> {
    SCREEN.with_borrow(Clone::clone)
}

pub fn outputs() -> Vec<String> {
    vec![OUTPUT.into()]
}

pub fn scale_of(_: &str) -> f64 {
    the().map_or(1.0, |s| s.scale.get())
}

pub fn screen_size(_: Option<&str>) -> (i32, i32) {
    the().map_or((1920, 1080), |s| s.size.get())
}

pub(super) fn screen_origin(_: Option<&str>) -> (i32, i32) {
    (0, 0)
}

pub(super) fn take_changed() -> bool {
    CHANGED.replace(false)
}

/// Makes an element of the page the screen, or takes its new size.
pub fn screen(element: HtmlElement, width: i32, height: i32, scale: f64) {
    if let Some(screen) = the() {
        let old_size = screen.size.replace((width, height));
        let old_scale = screen.scale.replace(scale);
        if old_size != (width, height) || old_scale != scale {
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
    let listener = |pressed: bool| Closure::<dyn FnMut(KeyboardEvent)>::new(move |event: KeyboardEvent| key(&event, pressed));
    let listeners = vec![listener(true), listener(false)];
    for (kind, listener) in ["keydown", "keyup"].into_iter().zip(&listeners) {
        let _ = element.add_event_listener_with_callback(kind, listener.as_ref().unchecked_ref());
    }
    // Pressed, one of the page's windows has the keyboard, unless one of the shell's keeps it.
    let press = Closure::<dyn FnMut(PointerEvent)>::new(|event: PointerEvent| {
        let own = event.target().and_then(|t| t.dyn_into::<HtmlElement>().ok()).is_some_and(|t| t.class_name().starts_with("speshell-"));
        if let Some(screen) = the().filter(|_| !own) {
            let held = screen.focus.borrow().as_ref().is_some_and(|held| held.wants_keyboard().1);
            if !held {
                give_keyboard(&screen, None);
            }
        }
    });
    let _ = element.add_event_listener_with_callback("pointerdown", press.as_ref().unchecked_ref());
    SCREEN.set(Some(Rc::new(Screen {
        element,
        wallpaper,
        size: Cell::new((width, height)),
        scale: Cell::new(scale),
        reserved: Cell::default(),
        focus: RefCell::default(),
        dim: RefCell::default(),
        night,
        _listeners: listeners,
        _press: press,
    })));
    CHANGED.set(true);
    mark_sync();
}

pub(super) fn set_wallpaper(source: Option<Source>) {
    WALLPAPER.set(source.clone());
    let Some(screen) = the() else { return };
    let path = match source {
        None => return screen.wallpaper.set_inner_html(""),
        Some(Source::Default([r, g, b], ..)) => {
            style(&screen.wallpaper, &[("background", &format!("rgb({r} {g} {b})"))]);
            screen.wallpaper.set_inner_html("");
            return emit_wallpaper_shown(OUTPUT);
        }
        Some(Source::File(path)) => path,
    };
    let _ = slint::spawn_local(async move {
        let picture = pictures::load(pictures::address(&path, false)).await;
        let current = WALLPAPER.with_borrow(|w| *w == Some(Source::File(path)));
        if let Some(picture) = picture.filter(|_| current) {
            let shown: HtmlImageElement = picture.clone_node().expect("a picture").unchecked_into();
            shown.set_alt("");
            shown.set_draggable(false);
            // Decoded already, as the first is.
            let _ = wasm_bindgen_futures::JsFuture::from(shown.decode()).await;
            screen.wallpaper.replace_children_with_node_1(&shown);
        }
        emit_wallpaper_shown(OUTPUT);
    });
}

/// What white turns to at a color temperature, from 1000 to 6600 K.
fn warmth(kelvin: u32) -> [f64; 3] {
    let t = f64::from(kelvin) / 100.0;
    let green = (99.47 * t.ln() - 161.12).clamp(0.0, 255.0);
    let blue = if t <= 19.0 { 0.0 } else { (138.52 * (t - 10.0).ln() - 305.04).clamp(0.0, 255.0) };
    [255.0, green, blue]
}

pub(super) fn set_night_light(kelvin: Option<u32>) {
    let Some(screen) = the() else { return };
    let color = kelvin.map_or("transparent".into(), |k| {
        let [r, g, b] = warmth(k);
        format!("rgb({r:.0} {g:.0} {b:.0})")
    });
    style(&screen.night, &[("background", &color)]);
}

pub(super) fn set_dim(dim: Option<Shade>) {
    let Some(screen) = the() else { return };
    let Some(([r, g, b, a], _, holes)) = dim else {
        return screen.dim.take().iter().for_each(Element::remove);
    };
    let made = screen.dim.borrow().clone();
    let shade: HtmlElement = made.map(JsCast::unchecked_into).unwrap_or_else(|| {
        let shade = element("div", "speshell-dim");
        style(&shade, &[("z-index", &depth(Layer::Overlay).to_string())]);
        DIM_CLICK.with(|cb| shade.set_onpointerdown(Some(cb.as_ref().unchecked_ref())));
        let _ = screen.element.append_child(&shade);
        screen.dim.replace(Some(shade.clone().into()));
        shade
    });
    // Slint's is premultiplied.
    let part = |c: f32| if a > 0.0 { c / a * 255.0 } else { 0.0 };
    let color = format!("rgb({} {} {} / {a})", part(r), part(g), part(b));
    let holes = holes.iter().map(|(x, y, w, h)| {
        let (right, bottom) = (x + w, y + h);
        format!(", {x}px {y}px, {right}px {y}px, {right}px {bottom}px, {x}px {bottom}px, {x}px {y}px, 0 0")
    });
    let clip = format!("polygon(evenodd, 0 0, 100% 0, 100% 100%, 0 100%, 0 0{})", holes.collect::<String>());
    style(&shade, &[("background", &color), ("clip-path", &clip)]);
}

/// A window's canvas on a screen, and the part of it that takes the pointer.
pub(super) struct Mapped {
    pub screen: Rc<Screen>,
    layer: Cell<Layer>,
    canvas: HtmlCanvasElement,
    pub picture: CanvasRenderingContext2d,
    pub hit: HtmlElement,
    _pointer: Vec<Closure<dyn FnMut(PointerEvent)>>,
    _wheel: Closure<dyn FnMut(WheelEvent)>,
}

/// Where an event is on the screen, whatever the page scales it by.
fn on_screen(event: &PointerEvent) -> Option<(f64, f64)> {
    let screen = the()?;
    let (area, (w, h)) = (screen.element.get_bounding_client_rect(), screen.size.get());
    let along = |at: i32, start: f64, length: f64, own: i32| (f64::from(at) - start) / length.max(1.0) * f64::from(own);
    Some((along(event.client_x(), area.left(), area.width(), w), along(event.client_y(), area.top(), area.height(), h)))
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
        self.mapped.replace(Some(Mapped { screen, layer: Cell::new(layer), canvas, picture, hit, _pointer: pointer.into(), _wheel: wheel }));
        self.request_draw();
    }

    fn request_draw(&self) {
        use slint::platform::WindowAdapter;
        self.request_redraw();
    }

    pub(super) fn unmap(self: &Rc<Self>) {
        let Some(m) = self.mapped.take() else { return };
        crate::themes::fx::host::let_go(self);
        let taken = m.screen.focus.borrow().as_ref().is_some_and(|f| Rc::ptr_eq(f, self));
        if taken {
            give_keyboard(&m.screen, None);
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
        if m.layer.replace(spec.layer) != spec.layer {
            let depth = depth(spec.layer).to_string();
            [m.canvas.unchecked_ref(), &m.hit].into_iter().for_each(|part: &HtmlElement| style(part, &[("z-index", &depth)]));
        }
        let (rt, rr, rb, rl) = spec.room;
        // One with a zone of its own at a side is between the bars.
        let [top, right, bottom, left] = match (spec.exclusive_zone, m.screen.reserved.get()) {
            (0, all) => all,
            (1.., [top, _, bottom, _]) if edge(&spec) % 2 == 1 => [top, 0, bottom, 0],
            _ => [0; 4],
        };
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
            "pointermove" => {
                follow::travel(|at| on_screen(event).unwrap_or(at));
                send(WindowEvent::PointerMoved { position });
            }
            "pointerdown" => {
                follow::pressed(position);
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
                emit_clicked(&self.window);
                if touch {
                    send(WindowEvent::PointerExited);
                }
            }
            _ => send(WindowEvent::PointerExited),
        }
        wake();
    }

    fn wheel(&self, event: &WheelEvent) {
        let Some(position) = self.position(event.client_x(), event.client_y()) else { return };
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
    host().keyboard(taken);
}

/// Gives the keyboard to the window that wants it, the last mapped of several.
pub(super) fn focus() {
    let Some(screen) = the() else { return };
    let all = adapters();
    let here = |a: &&Rc<LayerWindow>| a.mapped.borrow().is_some();
    let depth = |a: &&Rc<LayerWindow>| {
        a.mapped.borrow().as_ref().and_then(|m| m.canvas.style().get_property_value("z-index").ok()?.parse::<u32>().ok()).unwrap_or(0)
    };
    let held = screen.focus.borrow().clone();
    let next = all.iter().filter(here).filter(|a| a.wants_keyboard().1).max_by_key(depth).cloned();
    let next = next.or_else(|| held.filter(|h| h.mapped.borrow().is_some() && h.wants_keyboard().0));
    give_keyboard(&screen, next);
}

/// The edge a window keeps its zone at: top, right, bottom or left.
fn edge(spec: &super::LayerSpec) -> usize {
    let held = |edge| spec.anchor.contains(edge);
    match (held(Anchor::TOP), held(Anchor::BOTTOM)) {
        (true, true) if held(Anchor::LEFT) => 3,
        (true, true) => 1,
        (true, false) => 0,
        _ => 2,
    }
}

/// Has the screen's page element take the room its bars reserve; true where that changed.
pub(super) fn reserve() -> bool {
    let Some(screen) = the() else { return false };
    let mut reserved = [0; 4];
    for a in adapters() {
        let WindowKind::Layer(spec) = &a.kind else { continue };
        let spec = spec.borrow();
        if a.mapped.borrow().is_some() && spec.exclusive_zone > 0 {
            let edge = edge(&spec);
            let margin = [spec.margin.0, spec.margin.1, spec.margin.2, spec.margin.3][edge];
            reserved[edge] = reserved[edge].max(spec.exclusive_zone + margin);
        }
    }
    let changed = screen.reserved.replace(reserved) != reserved;
    if changed {
        for (name, room) in ["--reserved-top", "--reserved-right", "--reserved-bottom", "--reserved-left"].into_iter().zip(reserved) {
            style(&screen.element, &[(name, &format!("{room}px"))]);
        }
    }
    changed
}

fn key_text(key: &str) -> Option<SharedString> {
    Some(match key {
        "F2" => Key::F2.into(),
        "F10" => Key::F10.into(),
        "ContextMenu" => Key::Menu.into(),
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

/// A key pressed on the screen, for the window that has the keyboard.
fn key(event: &KeyboardEvent, pressed: bool) {
    set_caps_lock(event.get_modifier_state("CapsLock"));
    let Some(window) = the().and_then(|s| s.focus.borrow().clone()) else { return };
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
    window.find_focus();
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
pub fn type_text(text: &str) {
    let Some(window) = the().and_then(|s| s.focus.borrow().clone()) else { return };
    let keys: Vec<SharedString> = key_text(text).map_or_else(|| text.chars().map(|c| c.to_string().into()).collect(), |key| vec![key]);
    for key in keys {
        press(&window.window, key.clone(), true, false);
        press(&window.window, key, false, false);
    }
}

/// Pastes what the browser's clipboard holds into the window with the keyboard; false when none has it.
pub fn paste(text: &str) -> bool {
    let Some(window) = the().and_then(|s| s.focus.borrow().clone()) else { return false };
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
