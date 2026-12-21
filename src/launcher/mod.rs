//! The launcher: apps, open windows and hidden tray apps, calculator, `!` commands and
//! configured bangs, and `?` web searches, with optional themed transition stage.

mod actions;
pub mod apps;
mod calc;
mod preview;
mod search;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use slint::{ComponentHandle, ModelRc, SharedString};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::core::{compositor, icon_theme, launch, paths, settings, windows};
use crate::platform::{self, LayerSpec, with_spec};
use crate::themes::{self, fx};
use crate::{LauncherScope, LauncherWindow};

use preview::{Preview, preview_selected};
use search::{Action, Search};

type Picture = fx::Picture<Option<Box<dyn fx::LauncherEffect>>>;

struct Launcher {
    window: LauncherWindow,
    shown: Rc<Cell<bool>>,
    screen: RefCell<Option<String>>,
    search: RefCell<Search>,
    preview: RefCell<Preview>,
    _preview_face: Option<fx::host::HostHandle>,
    stage: Cell<bool>,
    fx: Option<(Rc<RefCell<Picture>>, fx::host::HostHandle)>,
    need_capture: Rc<Cell<bool>>,
    open_gen: Cell<u64>,
}

thread_local! {
    static LAUNCHER: RefCell<Option<Rc<Launcher>>> = const { RefCell::new(None) };
}

fn launcher() -> Option<Rc<Launcher>> {
    LAUNCHER.with(|l| l.borrow().clone())
}

fn screen_or_focused(name: &str) -> Option<String> {
    let name = if name.is_empty() { compositor::focused_output() } else { name.to_string() };
    (!name.is_empty()).then_some(name)
}

fn launcher_top(height: i32, full_height: i32) -> i32 {
    24.max((height - full_height) / 2 - height / 10)
}

fn place_stage(w: &LauncherWindow, width: f32, height: f32) {
    crate::slint_set!(w,
        set_stage_width => width, set_stage_height => height,
        set_panel_y => launcher_top(height as i32, w.get_full_height() as i32) as f32,
    );
}

fn end_transition(window: &LauncherWindow, p: &mut Picture) {
    p.effect = None;
    p.release();
    window.set_panel_hidden(false);
}

fn panel_rect(window: &LauncherWindow) -> fx::Rect {
    fx::Rect::new(window.get_panel_x(), window.get_panel_y(), window.get_panel_width(), window.get_panel_height())
}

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

fn browse(scope: LauncherScope) {
    let Some(l) = launcher() else { return };
    l.search.borrow_mut().navigate(&l.window, scope, None, "");
    l.need_capture.set(true);
}

/// Opens a section on the focused screen, or closes the launcher showing it (or, for Themes
/// and Wallpapers, either).
pub(crate) fn picker(scope: LauncherScope, verb: &str) -> String {
    let Some(l) = launcher() else { return String::new() };
    let current = l.shown.get().then(|| l.window.get_scope());
    let family = |s| if s == LauncherScope::Wallpapers { LauncherScope::Themes } else { s };
    if verb == "close" || (verb == "toggle" && current == Some(scope)) {
        if current.is_some_and(|c| family(c) == family(scope)) {
            close();
        }
    } else {
        open("");
        browse(scope);
    }
    String::new()
}

/// Where the launcher's surface is: its screen, and its top-left there.
pub(crate) fn placed() -> Option<(String, (f32, f32))> {
    let l = launcher().filter(|l| l.shown.get())?;
    let screen = l.screen.borrow().clone()?;
    if l.stage.get() {
        return Some((screen, (0.0, 0.0)));
    }
    let width = platform::screen_size(Some(&screen)).0 as f32;
    Some((screen, (((width - l.window.get_panel_width()) / 2.0).round(), l.window.get_panel_y())))
}

/// Searches, or opens the section a main search names, as `!theme ` does.
fn edited(l: &Launcher, text: &str) {
    let section = (l.window.get_scope() == LauncherScope::All).then(|| l.search.borrow().section(text)).flatten();
    if let Some((scope, filter)) = section {
        l.search.borrow_mut().navigate(&l.window, scope, None, &filter);
    } else {
        l.search.borrow_mut().run(text, &l.window);
    }
}

fn complete_to(l: &Launcher, text: &str) {
    l.window.set_scope(LauncherScope::All);
    l.window.invoke_set_query(text.into());
    l.search.borrow_mut().run(text, &l.window);
    l.need_capture.set(true);
}

pub(super) fn icons_ready(decoded: Vec<(String, Option<icon_theme::Decoded>)>) {
    if let Some(l) = launcher()
        && l.search.borrow_mut().finish_icons(decoded)
    {
        l.need_capture.set(true);
    }
}

impl Launcher {
    fn publish(&self) {
        let open = self.shown.get();
        let screen = SharedString::from(self.screen.borrow().clone().unwrap_or_default());
        windows::publish("launcher", move |w| {
            crate::slint_set!(w.global::<crate::Launcher>(), set_open => open, set_screen => screen.clone());
        });
    }

    fn set_open(&self, open: bool, screen: &str) {
        let window = &self.window;
        if open == self.shown.get() {
            return;
        }
        self.shown.set(open);
        let screen = if open { screen_or_focused(screen) } else { None };
        *self.screen.borrow_mut() = screen.clone();
        if open {
            window.set_scope(LauncherScope::All);
            self.search.borrow_mut().open(window);
            let epoch = self.open_gen.get().wrapping_add(1);
            self.open_gen.set(epoch);
            if compositor::available() {
                let _ = slint::spawn_local(async move {
                    let windows = compositor::open_windows().await;
                    let Some(l) = launcher().filter(|l| l.shown.get() && l.open_gen.get() == epoch) else { return };
                    l.search.borrow_mut().update_windows(windows, &l.window);
                    l.need_capture.set(true);
                });
            }
            let (width, height) = platform::screen_size(screen.as_deref());
            place_stage(window, width as f32, height as f32);
            let top = window.get_panel_y() as i32;
            let mut moved = false;
            let stage = self.stage.get();
            platform::update_spec(window.window(), |s| {
                moved = s.output != screen;
                s.output = screen.clone();
                s.margin.0 = if stage { 0 } else { top };
                s.keyboard = KeyboardInteractivity::Exclusive;
                s.input = true;
            });
            window.invoke_reset();
            window.set_dimmed(true);
            if let (true, Some((picture, _)), Some(theme)) = (stage, &self.fx, themes::active().effects) {
                let mut p = picture.borrow_mut();
                if moved && p.effect.is_some() {
                    end_transition(window, &mut p);
                }
                if fx::host::frame_rate().is_none() || settings::get().appearance.launcher_transition_speed <= 0.0 {
                    end_transition(window, &mut p);
                } else {
                    let radius = window.global::<crate::Theme>().get_surface_radius();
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
                    window.set_panel_hidden(true);
                    window.window().request_redraw();
                }
            }
            let _ = window.show();
            if !stage {
                let c = themes::palette::alpha(themes::active().palette.get("crust"), 0.30);
                let a = c.alpha() as f32 / 255.0;
                let dim = [c.red() as f32 / 255.0 * a, c.green() as f32 / 255.0 * a, c.blue() as f32 / 255.0 * a, a];
                platform::set_dim(Some((dim, screen, None)));
            }
        } else {
            crate::bar::tooltip::hide_for(window.window());
            window.set_dimmed(false);
            match self.fx.as_ref().map(|(p, ..)| p.borrow_mut()) {
                Some(mut p) if p.effect.is_some() => {
                    let t = p.effect.as_mut().unwrap();
                    self.need_capture.set(!capture_panel(window, t.as_mut()));
                    t.set_active(false);
                    window.set_panel_hidden(true);
                    window.window().request_redraw();
                    platform::update_spec(window.window(), |s| {
                        s.keyboard = KeyboardInteractivity::None;
                        s.input = false;
                    });
                }
                _ => {
                    let _ = window.hide();
                }
            }
            platform::set_dim(None);
            self.preview.borrow_mut().clear(self);
        }
        self.publish();
    }

    fn hide_immediately(&self) {
        if self.shown.get() {
            self.set_open(false, "");
        }
        if let Some((picture, _)) = &self.fx {
            end_transition(&self.window, &mut picture.borrow_mut());
        }
        let _ = self.window.hide();
    }

    fn wear_theme(&self) {
        self.hide_immediately();
        let stage = self.fx.is_some() && themes::active().effects.is_some();
        self.stage.set(stage);
        self.window.set_stage(stage);
        platform::update_spec(self.window.window(), |s| s.anchor = anchor(stage));
    }
}

fn anchor(stage: bool) -> Anchor {
    if stage { Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT } else { Anchor::TOP }
}

pub fn open(screen: &str) {
    if let Some(l) = launcher() {
        crate::bar::panels::close();
        crate::notes::close();
        l.set_open(true, screen);
    }
}

pub(crate) fn clipboard_changed() {
    if let Some(l) = launcher().filter(|l| l.shown.get()) {
        l.search.borrow_mut().refresh_clipboard(&l.window);
        l.need_capture.set(true);
    }
}

pub(crate) fn tools_changed() {
    if let Some(l) = launcher().filter(|l| l.shown.get()) {
        l.search.borrow_mut().refresh_tools(&l.window);
        l.need_capture.set(true);
    }
}

pub fn close() {
    if let Some(l) = launcher() {
        l.set_open(false, "");
    }
}

pub fn toggle(screen: &str) {
    let Some(l) = launcher() else { return };
    if l.shown.get() {
        let target = screen_or_focused(screen);
        if !screen.is_empty() && *l.screen.borrow() != target {
            l.set_open(false, "");
            open(screen);
        } else {
            close();
        }
    } else {
        open(screen);
    }
}

fn attach_transition(window: &LauncherWindow, shown: Rc<Cell<bool>>, need_capture: Rc<Cell<bool>>) -> (Rc<RefCell<Picture>>, fx::host::HostHandle) {
    let picture = Rc::new(RefCell::new(Picture::overlay(None)));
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
                    end_transition(&window, p);
                    if !shown.get() {
                        let _ = window.hide();
                    }
                    return;
                }
                let scale = window.window().scale_factor();
                let size = window.window().size().to_logical(scale);
                place_stage(&window, size.width, size.height);
                if p.fit(size.width, size.height, scale) {
                    need_capture.set(true);
                }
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
        fx::host::redraw_visible(window.as_weak()),
    );
    (picture, timer)
}

fn activate(i: i32, secondary: bool) {
    let Some(l) = launcher().filter(|l| l.shown.get()) else { return };
    // Activating a theme or opening another panel can synchronously close the launcher.
    let action = l.search.borrow().shown.get(i as usize).map(|e| e.action.clone());
    let Some(action) = action else { return };
    let screen = || l.screen.borrow().clone().unwrap_or_default();
    match action {
        Action::NonActivatable => return,
        Action::Complete(text) => return complete_to(&l, &text),
        Action::Command("theme") => return browse(LauncherScope::Themes),
        Action::Command("tools") => return browse(LauncherScope::Tools),
        Action::Command("clipboard") => return browse(LauncherScope::Clipboard),
        Action::Tool { id, mode, secondary: alternate, busy } => {
            if (secondary && alternate.is_empty()) || (!secondary && busy) {
                return;
            }
            let target = if secondary { alternate } else { mode };
            // Unmap the transition stage and let the compositor present a clean frame.
            l.hide_immediately();
            slint::Timer::single_shot(std::time::Duration::from_millis(180), move || {
                let _ = crate::tools::run(&id, &target, true);
            });
        }
        Action::Theme(id) => {
            if secondary {
                l.search.borrow_mut().navigate(&l.window, LauncherScope::Wallpapers, Some(id), "");
                l.need_capture.set(true);
                return;
            } else if let Err(error) = themes::set_theme(&id, false) {
                crate::notifications::toast("Couldn’t apply theme", &error, &[], None);
            }
        }
        Action::ShowTheme(id) => {
            l.search.borrow_mut().show_theme(&l.window, &id);
            l.need_capture.set(true);
            return;
        }
        Action::App(index) => {
            let mut s = l.search.borrow_mut();
            let app = &s.apps[index];
            app.launch();
            s.usage = apps::record_launch(&app.id);
        }
        Action::Hidden(index) => l.search.borrow().apps[index].launch(),
        Action::Clipboard(id) => {
            let paste = !secondary && crate::clipboard::can_paste();
            let terminal = l.search.borrow().focused_terminal();
            if !crate::clipboard::copy(id) {
                return;
            }
            if paste {
                // Let the app that had the focus take it back before its paste shortcut.
                l.hide_immediately();
                slint::Timer::single_shot(std::time::Duration::from_millis(180), move || crate::clipboard::paste_into_focused(terminal));
            }
        }
        Action::Window(index) => compositor::focus_window(&l.search.borrow().windows[index]),
        Action::CalcCopy(text) => {
            crate::clipboard::copy_text(&text);
        }
        Action::Command(cmd @ ("apply" | "update")) => {
            let engine = paths::system_manager().display().to_string();
            launch::in_terminal("speshell-system", &[engine, cmd.into(), "--hold".into()], None);
        }
        Action::Note(name) => crate::notes::open(&screen(), &name),
        Action::Command("timer") => crate::clock::timers::create_and_open(&screen()),
        Action::Panel(id) => crate::bar::panels::open_at(id, &screen(), None),
        Action::Command("wallpaper") => return browse(LauncherScope::Wallpapers),
        Action::Wallpaper(path) => {
            if let Err(error) = themes::set_wallpaper(&path, false) {
                crate::notifications::toast("Couldn’t apply wallpaper", &error, &[], None);
            }
        }
        Action::Terminal(command) => {
            if let Some(args) = shlex::split(&command) {
                launch::in_terminal("launcher", &args, None);
            }
        }
        Action::Command("mirror") => {
            crate::display::monitors::toggle_mirror();
        }
        Action::Command(_) => return,
        Action::Web(url) => {
            launch::run("xdg-open", &["xdg-open".into(), url], None);
        }
    }
    close();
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
        window.set_compact_width(s.launcher.width as f32);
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
    let fx = themes::effects_can_draw().then(|| attach_transition(&window, shown.clone(), need_capture.clone()));
    let part = Rc::new(Launcher {
        window: window.clone_strong(),
        shown,
        screen: RefCell::new(None),
        search: RefCell::new(search),
        preview: RefCell::default(),
        _preview_face: themes::effects_can_draw().then(|| preview::attach_face(&window)),
        stage: Cell::new(stage),
        fx,
        need_capture: need_capture.clone(),
        open_gen: Cell::new(0),
    });
    let (nc1, nc2) = (need_capture.clone(), need_capture.clone());
    crate::slint_set!(window,
        on_edited => move |text| { if let Some(l) = launcher() { edited(&l, &text); } nc1.set(true); },
        on_panel_changed => move || nc2.set(true),
        on_complete => |i| {
            let Some(l) = launcher() else { return };
            let text = l.search.borrow().shown.get(i as usize).and_then(|e| e.completion.clone());
            if let Some(t) = text { complete_to(&l, &t); }
        },
        on_browse => browse,
        on_search_all => |query| { if let Some(l) = launcher() { complete_to(&l, &query); } },
        on_preview_requested => |i| {
            if let Some(l) = launcher() && let Ok(s) = l.search.try_borrow() {
                preview_selected(&s, i);
            }
        },
        on_dismiss => close,
        on_clear_history => crate::clipboard::clear,
        on_remove => |i| {
            let Some(l) = launcher() else { return };
            let action = l.search.borrow().shown.get(i as usize).map(|e| e.action.clone());
            if let Some(Action::Clipboard(id)) = action { crate::clipboard::remove(id); }
        },
    );
    window.on_activate(activate);
    windows::publish("launcher.actions", |w| {
        let launcher = w.global::<crate::Launcher>();
        launcher.on_toggle(|screen| toggle(&screen));
    });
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
