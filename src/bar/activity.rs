//! Without the bar, what is under way shows in a small pill at the bar's edge of the screen: a
//! recording, a shared screen, and the event about to begin. It stays on the screen where it came.
use std::cell::RefCell;

use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, Layer};

use crate::core::{compositor, settings, windows};
use crate::platform::{self, LayerSpec, with_spec};
use crate::{ActivityWindow, Bar};

/// The room between it and the edge of the screen.
const MARGIN: i32 = 8;

thread_local! {
    static WINDOW: RefCell<Option<ActivityWindow>> = const { RefCell::new(None) };
}

fn window() -> Option<ActivityWindow> {
    WINDOW.with(|w| w.borrow().as_ref().map(|w| w.clone_strong()))
}

/// Its screen, and its window's top left there.
pub fn placed() -> Option<(String, (f32, f32))> {
    let window = window().filter(|w| w.window().is_visible())?;
    let screen = window.global::<Bar>().get_monitor().to_string();
    let (width, height) = platform::screen_size(Some(&screen));
    let size = window.window().size().to_logical(window.window().scale_factor());
    let off = MARGIN as f32 - window.global::<crate::Shadow>().get_room();
    let top = if super::at_top() { off } else { height as f32 - off - size.height };
    Some((screen, ((width as f32 - size.width) / 2.0, top)))
}

/// Shows it or takes it away, as things begin and end, the bar and the dashboard come and go,
/// and the screens change.
pub fn follow() {
    let asked = !super::enabled() && settings::get().bar.activity_pill;
    let window = match window() {
        Some(window) => window,
        None if asked => make(),
        None => return,
    };
    let bar = window.global::<Bar>();
    let wanted = asked && window.get_wanted();
    if !wanted || super::panels::dashboard_open() {
        super::tooltip::hide_for(window.window());
        let _ = window.hide();
        if !wanted {
            // The next time, it comes on the screen in use then.
            bar.set_monitor(slint::SharedString::new());
        }
        return;
    }
    let there = |screen: &str| platform::outputs().iter().any(|o| o == screen);
    if !there(&bar.get_monitor()) {
        // The compositor can still name the screen that just went.
        let focused = Some(compositor::focused_output()).filter(|screen| there(screen));
        bar.set_monitor(focused.or_else(|| platform::outputs().into_iter().next()).unwrap_or_default().into());
    }
    let screen = bar.get_monitor().to_string();
    platform::update_spec(window.window(), |s| {
        s.output = (!screen.is_empty()).then_some(screen);
        s.anchor = if super::at_top() { Anchor::TOP } else { Anchor::BOTTOM };
        s.margin = if super::at_top() { (MARGIN, 0, 0, 0) } else { (0, 0, MARGIN, 0) };
    });
    let _ = window.show();
}

fn make() -> ActivityWindow {
    // As the bar does, it stays under a fullscreen app.
    let spec = LayerSpec { namespace: "speshell-activity".into(), layer: Layer::Top, ..Default::default() };
    let made = with_spec(spec, || ActivityWindow::new().expect("activity window"));
    let room = made.global::<crate::Shadow>().get_room() as i32;
    platform::update_spec(made.window(), |s| s.room = (room, room, room, room));
    made.on_turned(follow);
    windows::add("activity", windows::Win::Activity(made.clone_strong()));
    WINDOW.with(|w| w.replace(Some(made.clone_strong())));
    made
}
