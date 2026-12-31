//! What floats over the windows: by the bar's edge of the screen, its dock, until it is dragged elsewhere. It stays
//! there the next times too, and docks again once dropped close to its dock.
use std::{
    cell::{Cell, RefCell},
    fs,
    rc::Rc,
};

use serde_json::Value;
use slint::Window;
use smithay_client_toolkit::shell::wlr_layer::Anchor;

use crate::core::{files, paths};
use crate::platform::{self, Follow};

/// The room between it and the bar, or the edge of the screen.
const MARGIN: i32 = 8;
/// How close to its dock it goes back there.
const SNAP: u32 = 24;
/// How far the pointer goes before it takes it along: a click may slip.
const SLIP: i32 = 4;

pub enum Dock {
    /// The middle of the screen.
    Center,
    /// The bar's right end.
    End,
}

/// A place among the windows: from their top, and from the side of the screen it is closer to, which it keeps to as
/// its width changes.
#[derive(Clone, Copy, PartialEq)]
struct Spot {
    from_right: bool,
    side: i32,
    top: i32,
}

struct Drag {
    /// Its left and top when it began.
    from: (i32, i32),
    carried: Cell<bool>,
    _follow: Follow,
}

/// The screen it is on, "" for any, and its width and height.
pub type Here = (String, (i32, i32));

pub struct Floating {
    /// The file that keeps where it was dragged to.
    name: &'static str,
    dock: Dock,
    here: fn() -> Here,
    /// Has its window go to its `place`.
    settle: fn(),
    spot: Cell<Option<Spot>>,
    drag: RefCell<Option<Drag>>,
}

/// What the bar keeps of the screen.
fn kept() -> i32 {
    if super::enabled() { super::keeps() } else { 0 }
}

fn screen_size(screen: &str) -> (i32, i32) {
    platform::screen_size((!screen.is_empty()).then_some(screen))
}

/// A left and top kept on the screen, and off the bar.
fn on_screen((left, top): (i32, i32), (screen, (width, height)): &Here) -> (i32, i32) {
    let (across, down) = screen_size(screen);
    (left.clamp(0, (across - width).max(0)), top.clamp(0, (down - kept() - height).max(0)))
}

impl Floating {
    pub fn new(name: &'static str, dock: Dock, here: fn() -> Here, settle: fn()) -> Rc<Self> {
        let floating = Self { name, dock, here, settle, spot: Cell::default(), drag: RefCell::default() };
        floating.spot.set(floating.load());
        Rc::new(floating)
    }

    fn load(&self) -> Option<Spot> {
        let kept: Value = serde_json::from_str(&fs::read_to_string(self.file()).ok()?).ok()?;
        let at = |key: &str| kept[key].as_f64().map(|v| v.round() as i32);
        let right = at("right");
        Some(Spot { from_right: right.is_some(), side: right.or_else(|| at("left"))?, top: at("top")? })
    }

    fn save(&self) {
        let json = self.spot.get().map_or_else(
            || "{}".into(),
            |Spot { from_right, side, top }| serde_json::json!({ (if from_right { "right" } else { "left" }): side, "top": top }).to_string(),
        );
        let path = self.file();
        if let Err(e) = files::write_atomic(&path, json) {
            eprintln!("speshell: could not save {}: {e}", path.display());
        }
    }

    fn file(&self) -> std::path::PathBuf {
        paths::data_dir().join(format!("{}.json", self.name))
    }

    /// The dock's room to the right end of the screen.
    fn dock_end(across: i32) -> i32 {
        ((across as f32 * (100 - super::width()) as f32 / 200.0).round() as i32).max(MARGIN)
    }

    fn docked(&self, here: &Here) -> (i32, i32) {
        let (across, width) = (screen_size(&here.0).0, here.1.0);
        let left = match self.dock {
            Dock::Center => (across - width) / 2,
            Dock::End => across - width - Self::dock_end(across),
        };
        let (left, lowest) = on_screen((left, i32::MAX), here);
        (left, if super::at_top() { MARGIN } else { (lowest - MARGIN).max(0) })
    }

    /// Its left and top among the windows.
    fn among(&self, here: &Here) -> (i32, i32) {
        self.spot.get().map_or_else(
            || self.docked(here),
            |spot| on_screen((if spot.from_right { screen_size(&here.0).0 - here.1.0 - spot.side } else { spot.side }, spot.top), here),
        )
    }

    /// Its left and top on its screen.
    pub fn corner(&self) -> (i32, i32) {
        let (left, top) = self.among(&(self.here)());
        (left, top + if super::at_top() { kept() } else { 0 })
    }

    /// Whether it is in the upper half of its screen.
    pub fn is_high(&self) -> bool {
        let (screen, (_, height)) = (self.here)();
        self.corner().1 + height / 2 < screen_size(&screen).1 / 2
    }

    /// The anchor and margin of its window.
    pub fn place(&self) -> (Anchor, (i32, i32, i32, i32)) {
        let here = (self.here)();
        let across = screen_size(&here.0).0;
        let Some(spot) = self.spot.get() else {
            // By the edge itself, it grows away from it.
            let (side, right) = if matches!(self.dock, Dock::End) { (Anchor::RIGHT, Self::dock_end(across)) } else { (Anchor::empty(), 0) };
            return if super::at_top() { (Anchor::TOP | side, (MARGIN, right, 0, 0)) } else { (Anchor::BOTTOM | side, (0, right, MARGIN, 0)) };
        };
        let (left, top) = self.among(&here);
        if spot.from_right { (Anchor::TOP | Anchor::RIGHT, (top, across - here.1.0 - left, 0, 0)) } else { (Anchor::TOP | Anchor::LEFT, (top, 0, 0, left)) }
    }

    /// Whether it goes along with the pointer, whose button being let go is then no click.
    pub fn carried(&self) -> bool {
        self.drag.borrow().as_ref().is_some_and(|drag| drag.carried.get())
    }

    /// The pointer is pressed in `window`, which is its own.
    pub fn hold(self: &Rc<Self>, window: &Window) {
        let from = self.among(&(self.here)());
        let floating = self.clone();
        let follow = platform::follow_pointer(window, self.corner(), move |by| floating.carry(by));
        self.drag.replace(follow.map(|follow| Drag { from, carried: Cell::default(), _follow: follow }));
    }

    /// Takes it along with the pointer, as far as the screen goes, and says how far that was.
    fn carry(&self, (dx, dy): (i32, i32)) -> (i32, i32) {
        let here = (self.here)();
        let from = {
            let drag = self.drag.borrow();
            let Some(drag) = drag.as_ref().filter(|drag| drag.carried.get() || dx.abs().max(dy.abs()) >= SLIP) else { return (0, 0) };
            drag.carried.set(true);
            drag.from
        };
        let (left, top) = on_screen((from.0 + dx, from.1 + dy), &here);
        let right = screen_size(&here.0).0 - here.1.0 - left;
        let spot = Spot { from_right: right < left, side: right.min(left), top };
        if self.spot.replace(Some(spot)) != Some(spot) {
            (self.settle)();
        }
        (left - from.0, top - from.1)
    }

    /// The pointer lets it go.
    pub fn let_go(&self) {
        let Some(drag) = self.drag.take() else { return };
        if !drag.carried.get() {
            return;
        }
        let here = (self.here)();
        let ((left, top), (dock_left, dock_top)) = (self.among(&here), self.docked(&here));
        if left.abs_diff(dock_left) < SNAP && top.abs_diff(dock_top) < SNAP {
            self.spot.set(None);
        }
        self.save();
        (self.settle)();
    }
}
