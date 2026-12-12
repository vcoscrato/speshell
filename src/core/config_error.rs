//! The config error window, on the focused screen while config.ini is invalid. Speshell's
//! parts wait for config.ini to read valid; this window and the services that act on their
//! own don't.

use std::cell::RefCell;

use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::ConfigErrorWindow;
use crate::core::settings::{self, Phase, Tone};
use crate::core::{hyprland, windows};
use crate::platform::{self, LayerSpec, with_spec};

thread_local! {
    static WINDOW: RefCell<Option<ConfigErrorWindow>> = const { RefCell::new(None) };
}

/// In front, taking the keyboard; or behind the windows once the file is open in an editor.
fn place(spec: &mut LayerSpec, behind: bool) {
    spec.layer = if behind { Layer::Bottom } else { Layer::Overlay };
    spec.keyboard = if behind { KeyboardInteractivity::OnDemand } else { KeyboardInteractivity::Exclusive };
}

fn make() -> ConfigErrorWindow {
    let screen = hyprland::focused_monitor();
    let mut spec = LayerSpec {
        namespace: "speshell-config-error".into(),
        anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
        exclusive_zone: -1,
        output: (!screen.is_empty()).then_some(screen),
        ..Default::default()
    };
    place(&mut spec, false);
    let window = with_spec(spec, || ConfigErrorWindow::new().expect("config error window"));
    window.on_quit(|| {
        let _ = slint::quit_event_loop();
    });
    window.on_open_config({
        let window = window.as_weak();
        move || {
            if let Some(w) = window.upgrade() {
                w.set_behind(true);
                if let Some(adapter) = platform::adapter_of(w.window()) {
                    adapter.update_spec(|s| place(s, true));
                }
            }
            settings::open_config();
        }
    });
    window.on_copied(|| settings::set_feedback("Error report copied.", Tone::Success));
    window.on_retry(settings::load);
    windows::add("config-error", windows::Win::ConfigError(window.clone_strong()));
    window
}

/// Shows the window while config.ini is invalid, with what is wrong; hides it for good once
/// it reads valid.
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
            window.set_path(settings::path().display().to_string().into());
            window.set_report(settings::error_report().into());
            window.set_feedback(feedback.into());
            window.set_feedback_tone(match tone {
                Tone::Neutral => 0,
                Tone::Success => 1,
                Tone::Error => 2,
            });
            let _ = window.show();
        }
        (false, Some(window)) => {
            let _ = window.hide();
            windows::remove(window.window());
            platform::release(window.window());
            WINDOW.set(None);
        }
        (false, None) => {}
    }
}

pub fn start() {
    settings::on_phase(follow);
    follow();
}
