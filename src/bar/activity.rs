//! Without the bar, what is under way shows in a small pill at the bar's edge of the screen: a
//! recording, a shared screen, and the event about to begin. It stays on the screen where it came, and goes where it
//! is dragged. A recording doesn't have it in the picture. Put away, it leaves what it showed to the dashboard, and is
//! back for what begins next.
use std::{cell::RefCell, rc::Rc};

use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::Layer;

use super::floating::{Dock, Floating, Here};
use crate::core::{compositor, settings, windows};
use crate::platform::{self, LayerSpec, with_spec};
use crate::{ActivityWindow, Bar};

thread_local! {
    static WINDOW: RefCell<Option<ActivityWindow>> = const { RefCell::new(None) };
    static PILL: Rc<Floating> = Floating::new("activity", Dock::Center, here, settle);
}

fn window() -> Option<ActivityWindow> {
    WINDOW.with(|w| w.borrow().as_ref().map(|w| w.clone_strong()))
}

fn here() -> Here {
    window().map_or_else(Default::default, |w| (w.global::<Bar>().get_monitor().into(), (w.get_pill_width().ceil() as i32, w.get_pill_height().ceil() as i32)))
}

fn settle() {
    let Some(window) = window() else { return };
    let (place, carried) = PILL.with(|pill| (pill.place(), pill.carried()));
    platform::update_spec(window.window(), |s| (s.anchor, s.margin) = place);
    window.set_carried(carried);
    if carried {
        super::tooltip::hide_for(window.window());
    }
}

/// Its screen, its window's top left there, and whether it is in the upper half.
pub fn placed() -> Option<(String, (f32, f32), bool)> {
    let window = window().filter(|w| w.window().is_visible())?;
    let ((left, top), high) = PILL.with(|pill| (pill.corner(), pill.is_high()));
    let room = window.global::<crate::Shadow>().get_room();
    Some((window.global::<Bar>().get_monitor().into(), (left as f32 - room, top as f32 - room), high))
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
    let wanted = asked && window.get_wanted() && !crate::tools::pill_stays_out();
    if !wanted || super::panels::dashboard_open() {
        PILL.with(|pill| pill.let_go());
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
    platform::update_spec(window.window(), |s| s.output = (!screen.is_empty()).then_some(screen));
    settle();
    let _ = window.show();
}

fn make() -> ActivityWindow {
    // As the bar does, it stays under a fullscreen app.
    let spec = LayerSpec { namespace: "speshell-activity".into(), layer: Layer::Top, ..Default::default() };
    let made = with_spec(spec, || ActivityWindow::new().expect("activity window"));
    let room = made.global::<crate::Shadow>().get_room() as i32;
    platform::update_spec(made.window(), |s| s.room = (room, room, room, room));
    crate::slint_set!(made,
        on_turned => follow, on_resized => settle, on_put_away => crate::tools::put_away,
        on_held => |held| match window() {
            Some(window) if held => PILL.with(|pill| pill.hold(window.window())),
            _ => PILL.with(|pill| pill.let_go()),
        },
    );
    windows::add("activity", windows::Win::Activity(made.clone_strong()));
    WINDOW.with(|w| w.replace(Some(made.clone_strong())));
    made
}
