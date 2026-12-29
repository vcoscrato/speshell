//! What is behind the launcher, the panels and the notes. It is over the windows, and a click on it closes
//! them. The dashboard and the notes can be open together: they share it, and the last to come or to be clicked
//! has the keyboard.
use std::cell::RefCell;

use crate::platform::{self, Rect, Shade};

struct Open {
    name: &'static str,
    /// Its color over the windows, None for one that leaves them the clicks.
    shade: Option<[f32; 4]>,
    screen: Option<String>,
    /// Where it is, for clicks to reach it. None for one that covers all the others, and the bar.
    place: Option<Rect>,
}

thread_local! {
    /// The last has the keyboard.
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
}

/// `name` is open, or changed. It comes with the keyboard, unless it has no shade.
pub fn put(name: &'static str, shade: Option<[f32; 4]>, screen: Option<String>, place: Option<Rect>) {
    OPEN.with_borrow_mut(|open| {
        let now = Open { name, shade, screen, place };
        match open.iter_mut().find(|o| o.name == name) {
            Some(before) => *before = now,
            None if shade.is_none() => open.insert(0, now),
            None => open.push(now),
        }
    });
    show();
}

/// `name` closed.
pub fn remove(name: &'static str) {
    OPEN.with_borrow_mut(|open| open.retain(|o| o.name != name));
    show();
}

/// `name` was clicked. Whether that gives it the keyboard.
pub fn raise(name: &'static str) -> bool {
    OPEN.with_borrow_mut(|open| {
        let at = open.iter().position(|o| o.name == name).filter(|at| at + 1 < open.len());
        at.map(|at| open[at..].rotate_left(1)).is_some()
    })
}

/// Whether `name` has the keyboard, of those that are open.
pub fn is_last(name: &'static str) -> bool {
    OPEN.with_borrow(|open| open.last().is_some_and(|o| o.name == name))
}

/// Goes by where they are, and the bar.
pub fn show() {
    platform::set_dim(OPEN.with_borrow(|open| shade(open)));
}

/// It is on the screen of the last that has one, and lets clicks through to all that are open there.
fn shade(open: &[Open]) -> Option<Shade> {
    let last = open.iter().rfind(|o| o.shade.is_some())?;
    let mut holes = Vec::new();
    if last.place.is_some() {
        holes.extend(crate::bar::hole(last.screen.as_deref().unwrap_or_default()));
        holes.extend(open.iter().filter(|o| o.screen == last.screen).filter_map(|o| o.place));
    }
    Some((last.shade?, last.screen.clone(), holes))
}
