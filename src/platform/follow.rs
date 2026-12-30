//! A window that goes along with the pointer, as one being dragged. The pointer's place in it can't say how
//! far that is: it changes as the window moves too, a while after the window asked to.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use slint::{LogicalPosition, Window};

use super::{adapter_of, screen_origin, settled, spec::WindowKind};

type Point = (f64, f64);
/// How far something went: right and down.
type Way = (i32, i32);

thread_local! {
    static FOLLOWED: RefCell<Option<Rc<Followed>>> = const { RefCell::new(None) };
    /// Where in its window the pointer was last pressed.
    static PRESSED: Cell<Point> = const { Cell::new((0.0, 0.0)) };
}

struct Followed {
    pressed: Point,
    /// Where on the screens the pointer was pressed, and where it is.
    from: Point,
    at: Cell<Point>,
    /// Whether the pointer tells how far it goes. One that is put in places, as a virtual machine's, may not.
    travels: Cell<bool>,
    /// How far the window is known to have gone.
    along: Cell<Way>,
    moved: Box<dyn Fn(Way) -> Way>,
}

impl Followed {
    fn tell(self: Rc<Self>, at: Point) {
        self.at.set(at);
        let along = (self.moved)(((at.0 - self.from.0).round() as i32, (at.1 - self.from.1).round() as i32));
        if !self.travels.get() {
            let _ = slint::spawn_local(async move {
                settled().await;
                self.along.set(along);
            });
        }
    }
}

/// Follows the pointer until dropped.
pub struct Follow(Rc<Followed>);

impl Drop for Follow {
    fn drop(&mut self) {
        FOLLOWED.with_borrow_mut(|f| _ = f.take_if(|f| Rc::ptr_eq(f, &self.0)));
    }
}

/// Tells `moved` how far the pointer went since it was pressed in `window`, which has its `corner` there on
/// its screen, and hears from it how far the window went along.
pub fn follow_pointer(window: &Window, corner: (i32, i32), moved: impl Fn(Way) -> Way + 'static) -> Option<Follow> {
    let adapter = adapter_of(window)?;
    let WindowKind::Layer(spec) = &adapter.kind else { return None };
    let spec = spec.borrow();
    let (pressed, origin, (top, _, _, left)) = (PRESSED.get(), screen_origin(spec.output.as_deref()), spec.room);
    let from = (f64::from(origin.0 + corner.0 - left) + pressed.0, f64::from(origin.1 + corner.1 - top) + pressed.1);
    let followed = Rc::new(Followed { pressed, from, at: Cell::new(from), travels: Cell::default(), along: Cell::default(), moved: Box::new(moved) });
    FOLLOWED.set(Some(followed.clone()));
    Some(Follow(followed))
}

fn followed() -> Option<Rc<Followed>> {
    FOLLOWED.with_borrow(Clone::clone)
}

pub(super) fn pressed(position: LogicalPosition) {
    PRESSED.set((position.x.into(), position.y.into()));
}

/// The pointer is now where `to` has it go from where it was on the screens.
pub(super) fn travel(to: impl FnOnce(Point) -> Point) {
    if let Some(f) = followed() {
        f.travels.set(true);
        let at = to(f.at.get());
        f.tell(at);
    }
}

/// The pointer is at `position` in its window, which is all that some tell.
pub(super) fn seen(position: LogicalPosition) {
    if let Some(f) = followed().filter(|f| !f.travels.get()) {
        let along = f.along.get();
        let went = |along: i32, now: f32, pressed: f64| f64::from(along) + f64::from(now) - pressed;
        let at = (f.from.0 + went(along.0, position.x, f.pressed.0), f.from.1 + went(along.1, position.y, f.pressed.1));
        f.tell(at);
    }
}
