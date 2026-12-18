//! The config error window, on the focused screen while config.ini is invalid.

use std::cell::RefCell;

use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::ConfigErrorWindow;
use crate::core::settings::{self, Phase, Tone};
use crate::core::{compositor, windows};
use crate::platform::{self, LayerSpec, with_spec};

thread_local! {
    static WINDOW: RefCell<Option<ConfigErrorWindow>> = const { RefCell::new(None) };
}

fn place(spec: &mut LayerSpec, behind: bool) {
    spec.layer = if behind { Layer::Bottom } else { Layer::Overlay };
    spec.keyboard = if behind { KeyboardInteractivity::OnDemand } else { KeyboardInteractivity::Exclusive };
}

fn make() -> ConfigErrorWindow {
    let screen = compositor::focused_output();
    let mut spec = LayerSpec {
        namespace: "speshell-config-error".into(),
        anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
        exclusive_zone: -1,
        output: (!screen.is_empty()).then_some(screen),
        ..Default::default()
    };
    place(&mut spec, false);
    let window = with_spec(spec, || ConfigErrorWindow::new().expect("config error window"));
    let w_open = window.as_weak();
    crate::slint_set!(window,
        on_quit => || { let _ = slint::quit_event_loop(); },
        on_open_config => move || {
            if let Some(w) = w_open.upgrade() {
                w.set_behind(true);
                platform::update_spec(w.window(), |s| place(s, true));
            }
            settings::open_config();
        },
        on_copied => || settings::set_feedback("Error report copied.", Tone::Success),
        on_retry => settings::load,
    );
    windows::add("config-error", windows::Win::ConfigError(window.clone_strong()));
    window
}

fn drop_window() {
    if let Some(window) = WINDOW.with(|w| w.borrow_mut().take()) {
        let _ = window.hide();
        windows::remove(window.window());
        platform::release(window.window());
    }
}

fn follow() {
    let invalid = settings::phase() == Phase::Invalid;
    let shown = WINDOW.with(|w| w.borrow().as_ref().map(|w| w.clone_strong()));
    match (invalid, shown) {
        (true, shown) => {
            let window = shown.unwrap_or_else(|| {
                let window = make();
                WINDOW.set(Some(window.clone_strong()));
                window
            });
            let (feedback, tone) = settings::feedback();
            crate::slint_set!(window,
                set_path => settings::path().display().to_string().into(), set_report => settings::error_report().into(),
                set_feedback => feedback.into(), set_feedback_tone => tone as i32,
            );
            let _ = window.show();
        }
        (false, Some(_)) => drop_window(),
        (false, None) => {}
    }
}

pub fn start() {
    settings::on_phase(follow);
    platform::on_closed(|closed| {
        if WINDOW.with(|w| w.borrow().as_ref().is_some_and(|w| std::ptr::eq(w.window(), closed))) {
            drop_window();
            follow();
        }
    });
    follow();
}
