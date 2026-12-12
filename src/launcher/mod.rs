//! The launcher: apps, open windows and hidden tray apps, calculator, `!` commands and
//! configured bangs, and `?` web searches, on the focused screen or the one whose bar
//! opened it. With a theme's transition, the window is a fullscreen stage the effect draws
//! on, and the transition collapses or grows the panel from a snapshot of it.
pub mod apps;
mod bangs;
mod calc;
mod search;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use slint::{ComponentHandle, ModelRc, SharedString};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::LauncherWindow;
use crate::core::{hyprland, launch, paths, settings, windows};
use crate::platform::{self, LayerSpec, with_spec};
use crate::themes::{self, fx};

use search::{Action, Search};

type Picture = fx::Picture<Option<Box<dyn fx::LauncherEffect>>>;

struct Launcher {
    window: LauncherWindow,
    /// Whether it is open (it may still be closing).
    shown: Rc<Cell<bool>>,
    search: RefCell<Search>,
    /// Whether the theme worn has a transition, which the window is then a stage for.
    stage: Cell<bool>,
    /// The transition's picture, where effects can draw, and whether it needs the panel's
    /// picture again.
    fx: Option<(Rc<RefCell<Picture>>, Rc<slint::Timer>)>,
    need_capture: Rc<Cell<bool>>,
    /// Incremented on each open so stale async window refreshes are dropped.
    open_gen: Cell<u64>,
}

thread_local! {
    static LAUNCHER: RefCell<Option<Rc<Launcher>>> = const { RefCell::new(None) };
}

fn launcher() -> Option<Rc<Launcher>> {
    LAUNCHER.with(|l| l.borrow().clone())
}

/// The screen asked for, or Hyprland's focused one; None lets the compositor choose.
fn screen_or_focused(name: &str) -> Option<String> {
    let name = if name.is_empty() { hyprland::focused_monitor() } else { name.to_string() };
    (!name.is_empty()).then_some(name)
}

/// The launcher's top edge on a screen `height` px tall: a little above centre.
fn launcher_top(height: i32, full_height: i32) -> i32 {
    24.max((height - full_height) / 2 - height / 10)
}

/// Sizes the launcher's stage to its screen, the panel centred near the top.
fn place_stage(window: &LauncherWindow, width: f32, height: f32) {
    window.set_stage_width(width);
    window.set_stage_height(height);
    window.set_panel_x(((width - window.get_panel_width()) / 2.0).round());
    window.set_panel_y(launcher_top(height as i32, window.get_full_height() as i32) as f32);
}

/// Ends the transition where it is: the panel shows as itself, and the picture's texture
/// is freed.
fn end_transition(window: &LauncherWindow, p: &mut Picture) {
    p.effect = None;
    p.release();
    window.set_panel_hidden(false);
}

/// The panel on its stage, in logical px.
fn panel_rect(window: &LauncherWindow) -> fx::Rect {
    fx::Rect::new(window.get_panel_x(), window.get_panel_y(), window.get_panel_width(), window.get_panel_height())
}

/// Draws the panel alone, offscreen, and hands it to the transition, which draws it while
/// capturing. False if the window has no frame yet.
fn capture_panel(window: &LauncherWindow, t: &mut dyn fx::LauncherEffect) -> bool {
    window.set_capture(true);
    let shot = fx::host::without_effects(|| window.window().take_snapshot());
    window.set_capture(false);
    let Ok(shot) = shot else { return false };
    let scale = window.window().scale_factor();
    let px = |v: f32| (v * scale).round() as u32;
    let (x, y, w, h) = (px(window.get_panel_x()), px(window.get_panel_y()), px(window.get_panel_width()), px(window.get_panel_height()));
    let (sw, sh) = (shot.width(), shot.height());
    if w == 0 || h == 0 || x + w > sw || y + h > sh {
        return false;
    }
    let bytes = shot.as_bytes();
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for row in y..y + h {
        let start = ((row * sw + x) * 4) as usize;
        pixels.extend_from_slice(&bytes[start..start + (w * 4) as usize]);
    }
    t.set_panel_image(&pixels, w, h);
    true
}

impl Launcher {
    fn publish(&self, screen: Option<String>) {
        let open = self.shown.get();
        let screen: SharedString = screen.unwrap_or_default().into();
        windows::publish("launcher", move |w| {
            let g = w.global::<crate::Launcher>();
            g.set_open(open);
            g.set_screen(screen.clone());
        });
    }

    /// Opens on a screen ("" for the focused one), or closes.
    fn set_open(&self, open: bool, screen: &str) {
        let window = &self.window;
        if open == self.shown.get() {
            return;
        }
        self.shown.set(open);
        let screen = if open { screen_or_focused(screen) } else { None };
        self.publish(screen.clone());
        if open {
            self.search.borrow_mut().open(window);
            let epoch = self.open_gen.get().wrapping_add(1);
            self.open_gen.set(epoch);
            if hyprland::running() {
                let _ = slint::spawn_local(async move {
                    let (monitors, clients) = futures_lite::future::zip(hyprland::json("monitors"), hyprland::json("clients")).await;
                    let Some(l) = launcher() else { return };
                    if !l.shown.get() || l.open_gen.get() != epoch {
                        return;
                    }
                    let windows = hyprland::parse_open_windows(&monitors, &clients);
                    l.search.borrow_mut().update_windows(windows, &clients, &l.window);
                    l.need_capture.set(true);
                });
            }
            let (width, height) = platform::screen_size(screen.as_deref());
            // Placed by its height with every row, so typing doesn't move it.
            let top = launcher_top(height, window.get_full_height() as i32);
            let mut moved = false;
            let stage = self.stage.get();
            if let Some(adapter) = platform::adapter_of(window.window()) {
                adapter.update_spec(|s| {
                    moved = s.output != screen;
                    s.output = screen.clone();
                    // On the stage the panel sits at the top margin itself.
                    s.margin.0 = if stage { 0 } else { top };
                    s.keyboard = KeyboardInteractivity::Exclusive;
                    s.input = true;
                });
            }
            window.invoke_reset();
            window.set_dimmed(true);
            if let (true, Some((picture, _)), Some(theme)) = (stage, &self.fx, themes::active().effects) {
                // Until the compositor sizes the window, the screen's size as Hyprland says.
                place_stage(window, width as f32, height as f32);
                let mut p = picture.borrow_mut();
                // An exit still running on another screen ends there; this one starts anew.
                if moved && p.effect.is_some() {
                    end_transition(window, &mut p);
                }
                if fx::host::frame_rate().is_none() || settings::get().appearance.launcher_transition_speed <= 0.0 {
                    // Power saver, or the transition off: the panel at once.
                    end_transition(window, &mut p);
                } else {
                    let radius = window.global::<crate::Theme>().get_surface_radius();
                    // A reopen during the exit turns the same transition around.
                    let rect = panel_rect(window);
                    let fx_palette = themes::active().fx_palette;
                    p.effect
                        .get_or_insert_with(|| {
                            theme.launcher_transition(
                                &fx_palette,
                                rect,
                                radius,
                                fx::clock::EffectClock::new(fx::host::frame_rate().unwrap_or(0), settings::get().appearance.launcher_transition_speed as f32),
                            )
                        })
                        .set_active(true);
                    self.need_capture.set(true);
                    p.request();
                    window.set_panel_hidden(true);
                    window.window().request_redraw();
                }
            }
            let _ = window.show();
            // The stage dims the screen itself.
            if !stage {
                let c = themes::palette::alpha(themes::active().palette.get("crust"), 0.30);
                let a = c.alpha() as f32 / 255.0;
                let dim = [c.red() as f32 / 255.0 * a, c.green() as f32 / 255.0 * a, c.blue() as f32 / 255.0 * a, a];
                platform::set_dim(Some((dim, screen, None)));
            }
        } else {
            window.set_dimmed(false);
            match self.fx.as_ref().map(|(p, ..)| p.borrow_mut()) {
                Some(mut p) if p.effect.is_some() => {
                    let t = p.effect.as_mut().unwrap();
                    // The exit collapses the panel as it is now, or as the next frame can take
                    // it if the window can't yet; the frame hook hides the window after it.
                    self.need_capture.set(!capture_panel(window, t.as_mut()));
                    t.set_active(false);
                    window.set_panel_hidden(true);
                    window.window().request_redraw();
                    // The keyboard and the pointer go back to the apps while the exit runs.
                    if let Some(adapter) = platform::adapter_of(window.window()) {
                        adapter.update_spec(|s| {
                            s.keyboard = KeyboardInteractivity::None;
                            s.input = false;
                        });
                    }
                }
                _ => {
                    let _ = window.hide();
                }
            }
            platform::set_dim(None);
        }
    }
}

impl Launcher {
    /// The theme changed: the launcher shuts, its transition dropped, and it is a stage
    /// for the new theme's transition, or a plain panel without one.
    fn wear_theme(&self) {
        if self.shown.get() {
            self.set_open(false, "");
        }
        if let Some((picture, _)) = &self.fx {
            end_transition(&self.window, &mut picture.borrow_mut());
        }
        let _ = self.window.hide();
        let stage = self.fx.is_some() && themes::active().effects.is_some();
        self.stage.set(stage);
        self.window.set_stage(stage);
        if let Some(adapter) = platform::adapter_of(self.window.window()) {
            adapter.update_spec(|s| s.anchor = anchor(stage));
        }
    }
}

/// A stage covers the screen; the plain panel hangs from the top.
fn anchor(stage: bool) -> Anchor {
    if stage { Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT } else { Anchor::TOP }
}

/// Opens the launcher on a screen ("" for the focused one), closing the panel, as one
/// dropdown shows at a time.
pub fn open(screen: &str) {
    if let Some(l) = launcher() {
        crate::bar::panels::close();
        l.set_open(true, screen);
    }
}

pub fn close() {
    if let Some(l) = launcher() {
        l.set_open(false, "");
    }
}

pub fn toggle(screen: &str) {
    if launcher().is_some_and(|l| l.shown.get()) {
        close();
    } else {
        open(screen);
    }
}

/// The theme's transition, drawn on the stage: before each frame the host fits the
/// picture to the stage, the transition steps, and the panel follows it.
fn attach_transition(window: &LauncherWindow, shown: Rc<Cell<bool>>, need_capture: Rc<Cell<bool>>) -> (Rc<RefCell<Picture>>, Rc<slint::Timer>) {
    let picture = Rc::new(RefCell::new(Picture::new(None, {
        let window = window.as_weak();
        move |image| {
            if let Some(w) = window.upgrade() {
                w.set_fx_image(image);
            }
        }
    })));
    let timer = fx::host::attach(
        window.window(),
        picture.clone(),
        {
            let window = window.as_weak();
            let need_capture = need_capture.clone();
            move |p| {
                let Some(window) = window.upgrade() else { return };
                if p.effect.is_none() {
                    return;
                }
                if fx::host::frame_rate().is_none() {
                    // Power saver came while it ran: the transition stops, and the panel
                    // shows as itself, or the launcher goes if it was closing.
                    end_transition(&window, p);
                    if !shown.get() {
                        let _ = window.hide();
                    }
                    return;
                }
                // The stage is the window as the compositor made it, at its screen's scale:
                // the one size the picture takes, its texture made as its first frame begins.
                let scale = window.window().scale_factor();
                let size = window.window().size().to_logical(scale);
                place_stage(&window, size.width, size.height);
                if p.fit(size.width, size.height, scale) {
                    need_capture.set(true);
                }
                // The panel as it now is (typing changes its height), before the step, as
                // QML's binding has it.
                if let Some(t) = p.effect.as_mut() {
                    t.set_panel_rect(panel_rect(&window));
                }
            }
        },
        {
            let window = window.as_weak();
            move |p| {
                let Some(window) = window.upgrade() else { return };
                let Some(t) = p.effect.as_mut() else { return };
                // Only while the transition draws the panel from its snapshot. A change
                // before that stays due: Sugar draws it only in its exit, and an exit may
                // not have begun by its first step.
                if need_capture.get() && t.capturing() && capture_panel(&window, t.as_mut()) {
                    need_capture.set(false);
                }
                window.set_panel_hidden(t.capturing());
                if t.closing_finished() {
                    end_transition(&window, p);
                    let _ = window.hide();
                }
            }
        },
        {
            let window = window.as_weak();
            move || {
                window.upgrade().is_some_and(|w| {
                    w.window().request_redraw();
                    w.window().is_visible()
                })
            }
        },
    );
    {
        let picture = picture.clone();
        themes::add_report(move || picture.borrow().report("launcher transition"));
    }
    (picture, timer)
}

pub fn start() {
    let stage = themes::effects_can_draw() && themes::active().effects.is_some();
    let window = with_spec(
        LayerSpec {
            namespace: "speshell-launcher".into(),
            layer: Layer::Overlay,
            anchor: anchor(stage),
            exclusive_zone: -1,
            keyboard: KeyboardInteractivity::Exclusive,
            ..Default::default()
        },
        || LauncherWindow::new().expect("launcher"),
    );
    windows::add("launcher", windows::Win::Launcher(window.clone_strong()));
    let size = |window: &LauncherWindow, s: &settings::Settings| {
        window.set_panel_width(s.launcher.width as f32);
        window.set_visible_rows(s.launcher.visible_rows as i32);
    };
    size(&window, &settings::get());
    settings::on_change({
        let window = window.as_weak();
        move |s| {
            if let Some(w) = window.upgrade() {
                size(&w, s);
            }
        }
    });
    window.set_stage(stage);
    let shown = Rc::new(Cell::new(false));
    let need_capture = Rc::new(Cell::new(false));
    let search = Search::default();
    window.set_results(ModelRc::from(search.model.clone()));
    // Where effects can draw, the transition's host stays attached, idle while the theme
    // has none.
    let fx = themes::effects_can_draw().then(|| attach_transition(&window, shown.clone(), need_capture.clone()));
    let part = Rc::new(Launcher {
        window: window.clone_strong(),
        shown,
        search: RefCell::new(search),
        stage: Cell::new(stage),
        fx,
        need_capture: need_capture.clone(),
        open_gen: Cell::new(0),
    });
    window.on_edited({
        let need_capture = need_capture.clone();
        move |text| {
            if let Some(l) = launcher() {
                l.search.borrow_mut().run(&text, &l.window);
            }
            // Typed during the entrance: the transition draws the panel as it now is.
            need_capture.set(true);
        }
    });
    // A snapshot takes 7 ms (24 ms the first), too much for every frame of a transition,
    // so the panel is taken again when it changes.
    window.on_panel_changed({
        let need_capture = need_capture.clone();
        move || need_capture.set(true)
    });
    window.on_complete({
        let need_capture = need_capture.clone();
        move |i| {
            let Some(l) = launcher() else { return };
            let completion = l.search.borrow().shown.get(i as usize).and_then(|e| e.completion.clone());
            if let Some(text) = completion {
                l.window.invoke_set_query(text.as_str().into());
                l.search.borrow_mut().run(&text, &l.window);
                need_capture.set(true);
            }
        }
    });
    window.on_activate({
        let need_capture = need_capture.clone();
        move |i| {
            let Some(l) = launcher() else { return };
            let should_close = {
                let mut s = l.search.borrow_mut();
                let Some(entry) = s.shown.get(i as usize) else { return };
                match &entry.action {
                    Action::NonActivatable => false,
                    Action::Complete(text) => {
                        let text = text.clone();
                        l.window.invoke_set_query(text.as_str().into());
                        s.run(&text, &l.window);
                        need_capture.set(true);
                        false
                    }
                    Action::App(index) => {
                        let id = s.apps[*index].id.clone();
                        s.apps[*index].launch();
                        s.usage = apps::record_launch(&id);
                        true
                    }
                    Action::Hidden(index) => {
                        s.apps[*index].launch();
                        true
                    }
                    Action::Window(index) => {
                        hyprland::focus_window(&s.windows[*index]);
                        true
                    }
                    Action::CalcCopy(text) => {
                        crate::clipboard::copy_text(text);
                        true
                    }
                    Action::Command(cmd @ ("apply" | "update")) => {
                        let terminal = paths::shell_dir().join("core/terminal.sh").to_string_lossy().into_owned();
                        let engine = paths::shell_dir().join("system/speshell-system").to_string_lossy().into_owned();
                        launch::run("speshell-system", &[terminal, engine, (*cmd).into(), "--hold".into()], None);
                        true
                    }
                    Action::Command("theme") => {
                        themes::gallery::open(themes::gallery::Step::Themes);
                        true
                    }
                    Action::Command("wallpaper") => {
                        themes::gallery::open(themes::gallery::Step::Wallpapers);
                        true
                    }
                    Action::Command("mirror") => {
                        crate::display::monitors::toggle_mirror();
                        true
                    }
                    Action::Command(_) => false,
                    Action::Web(url) => {
                        launch::run("xdg-open", &["xdg-open".into(), url.clone()], None);
                        true
                    }
                }
            };
            if should_close {
                close();
            }
        }
    });
    window.on_dismiss(close);
    windows::publish("launcher.actions", |w| w.global::<crate::Launcher>().on_toggle(|screen| toggle(&screen)));
    // The launcher's screen went, and its surface with it: its transition, open or closing,
    // ends there, and it shuts, so it opens anew.
    platform::on_closed(|closed| {
        let Some(l) = launcher().filter(|l| std::ptr::eq(l.window.window(), closed)) else { return };
        if let Some((picture, ..)) = &l.fx {
            let mut p = picture.borrow_mut();
            if p.effect.is_some() {
                end_transition(&l.window, &mut p);
            }
        }
        l.set_open(false, "");
    });
    platform::on_dim_clicked(close);
    crate::core::ipc::register("launcher", "[open|close|toggle]", |args| {
        match args {
            "" | "toggle" => toggle(""),
            "open" => open(""),
            "close" => close(),
            _ => return "launcher [open|close|toggle]".to_string(),
        }
        "ok".to_string()
    });
    settings::on_change(|_| {
        if let Some(l) = launcher().filter(|l| l.shown.get()) {
            l.search.borrow_mut().refresh(&l.window);
        }
    });
    themes::on_change(|| {
        if let Some(l) = launcher() {
            l.wear_theme();
        }
    });
    LAUNCHER.set(Some(part));
}
