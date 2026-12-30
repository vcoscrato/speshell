//! The launcher: apps, open windows and hidden tray apps, calculator, `!` commands and
//! configured bangs, and `?` web searches, with optional themed transition stage.

mod actions;
pub mod apps;
mod asks;
mod calc;
mod preview;
mod search;

use std::{
    cell::{Cell, RefCell, RefMut},
    rc::Rc,
};

use slint::{ComponentHandle, ModelRc, SharedString};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::core::{Task, behind, compositor, icon_theme, launch, paths, settings, windows};
use crate::platform::{self, LayerSpec, with_spec};
use crate::themes::{self, fx};
use crate::tools::{Tool, UNMAPPED};
use crate::{LauncherScope, LauncherWindow, PanelName};

pub use asks::Ask;
use preview::{Preview, preview_selected};
use search::{Action, Search};

type Picture = fx::Picture<Option<Box<dyn fx::LauncherEffect>>>;

struct Launcher {
    window: LauncherWindow,
    shown: Cell<bool>,
    screen: RefCell<Option<String>>,
    search: RefCell<Search>,
    preview: RefCell<Preview>,
    _preview_face: Option<fx::host::HostHandle>,
    stage: Cell<bool>,
    fx: Option<(Rc<RefCell<Picture>>, fx::host::HostHandle)>,
    /// Whether the panel changed since the transition last took its picture.
    need_capture: Cell<bool>,
    /// Lists the open windows, while the launcher shows.
    listing: RefCell<Option<Task>>,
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

/// A little above the middle, by the panel at about its tallest.
fn launcher_top(height: i32, full_height: i32) -> i32 {
    24.max((height - full_height) / 2 - height / 20)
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
}

/// Opens a section on the focused screen, or closes the launcher showing it (or, for Themes
/// and Wallpapers, either).
pub(crate) fn picker(scope: LauncherScope, verb: &str) -> String {
    if verb != "close" && crate::lock::engaged() {
        return crate::lock::REFUSAL.into();
    }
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
    let room = l.window.global::<crate::Shadow>().get_room();
    Some((screen, (((width - l.window.get_panel_width()) / 2.0).round() - room, l.window.get_panel_y() - room)))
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
}

pub(super) fn icons_ready(decoded: Vec<(String, Option<icon_theme::Decoded>)>) {
    if let Some(l) = launcher()
        && l.search.borrow_mut().finish_icons(decoded)
    {
        l.need_capture.set(true);
    }
}

fn size(window: &LauncherWindow, s: &settings::Settings) {
    window.set_compact_width(s.launcher.width as f32);
    window.set_visible_rows(s.launcher.visible_rows as i32);
}

impl Launcher {
    fn publish(&self) {
        let open = self.shown.get();
        let screen = SharedString::from(self.screen.borrow().clone().unwrap_or_default());
        windows::publish("launcher", move |w| {
            crate::slint_set!(w.global::<crate::Launcher>(), set_open => open, set_screen => screen.clone());
        });
    }

    /// The opening and closing transition, where effects can draw.
    fn transition(&self) -> Option<RefMut<'_, Picture>> {
        self.fx.as_ref().map(|(picture, _)| picture.borrow_mut())
    }

    fn show(&self, screen: &str) {
        if self.shown.replace(true) {
            return;
        }
        let window = &self.window;
        let screen = screen_or_focused(screen);
        *self.screen.borrow_mut() = screen.clone();
        window.set_scope(LauncherScope::All);
        self.search.borrow_mut().open(window);
        if compositor::available() {
            *self.listing.borrow_mut() = Some(crate::core::spawn(async {
                let windows = compositor::open_windows().await;
                let Some(l) = launcher() else { return };
                l.search.borrow_mut().update_windows(windows, &l.window);
            }));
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
        window.invoke_set_query("".into());
        window.set_dimmed(true);
        if let (true, Some(mut p), Some(look)) = (stage, self.transition(), themes::active().look()) {
            let speed = settings::get().appearance.launcher_transition_speed;
            let rate = fx::host::frame_rate().filter(|_| speed > 0.0);
            if moved || rate.is_none() {
                end_transition(window, &mut p);
            }
            if let Some(rate) = rate {
                let radius = window.global::<crate::Theme>().get_surface_radius();
                let clock = fx::clock::EffectClock::new(rate, speed as f32);
                p.effect.get_or_insert_with(|| look.launcher_transition(panel_rect(window), radius, clock)).set_active(true);
                self.need_capture.set(true);
                window.set_panel_hidden(true);
                window.window().request_redraw();
            }
        }
        let _ = window.show();
        if !stage {
            behind::put("launcher", Some(themes::backdrop()), screen, None);
        }
        self.publish();
    }

    fn hide(&self) {
        if !self.shown.replace(false) {
            return;
        }
        let window = &self.window;
        *self.screen.borrow_mut() = None;
        *self.listing.borrow_mut() = None;
        crate::bar::tooltip::hide_for(window.window());
        window.set_dimmed(false);
        if let Some(mut p) = self.transition()
            && let Some(t) = &mut p.effect
        {
            self.need_capture.set(!capture_panel(window, t.as_mut()));
            t.set_active(false);
            window.set_panel_hidden(true);
            window.window().request_redraw();
            platform::update_spec(window.window(), |s| {
                s.keyboard = KeyboardInteractivity::None;
                s.input = false;
            });
        } else {
            let _ = window.hide();
        }
        behind::remove("launcher");
        self.search.borrow_mut().close();
        self.preview.borrow_mut().clear(self);
        self.publish();
    }

    /// Hides without the closing transition, or ends the one that plays.
    fn hide_immediately(&self) {
        if let Some(mut p) = self.transition() {
            end_transition(&self.window, &mut p);
        }
        self.hide();
        let _ = self.window.hide();
    }

    fn wear_theme(&self) {
        self.hide_immediately();
        let stage = self.fx.is_some() && themes::active().effects.is_some();
        self.stage.set(stage);
        self.window.set_stage(stage);
        let room = room(&self.window, stage);
        platform::update_spec(self.window.window(), |s| (s.anchor, s.room) = (anchor(stage), room));
    }
}

/// The room the window leaves around the panel for its shadow. A stage has the whole screen.
fn room(window: &LauncherWindow, stage: bool) -> (i32, i32, i32, i32) {
    let room = if stage { 0 } else { window.global::<crate::Shadow>().get_room() as i32 };
    (room, room, room, room)
}

fn anchor(stage: bool) -> Anchor {
    if stage { Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT } else { Anchor::TOP }
}

pub fn open(screen: &str) {
    if let Some(l) = launcher().filter(|_| !crate::lock::engaged()) {
        crate::bar::panels::close();
        crate::notes::close();
        l.show(screen);
    }
}

pub(crate) fn clipboard_changed() {
    if let Some(l) = launcher().filter(|l| l.shown.get()) {
        l.search.borrow_mut().refresh_clipboard(&l.window);
    }
}

pub(crate) fn tools_changed() {
    if let Some(l) = launcher().filter(|l| l.shown.get()) {
        l.search.borrow_mut().refresh_tools(&l.window);
    }
}

pub fn close() {
    if let Some(l) = launcher() {
        l.hide();
    }
}

/// Closes where nobody sees it, without the transition.
pub fn close_unseen() {
    if let Some(l) = launcher().filter(|l| l.window.window().is_visible()) {
        l.hide_immediately();
    }
}

pub fn toggle(screen: &str) {
    let Some(l) = launcher() else { return };
    let elsewhere = !screen.is_empty() && l.screen.borrow().as_deref() != Some(screen);
    let shown = l.shown.get();
    l.hide();
    if !shown || elsewhere {
        open(screen);
    }
}

fn attach_transition(window: &LauncherWindow) -> (Rc<RefCell<Picture>>, fx::host::HostHandle) {
    let picture = Rc::new(RefCell::new(Picture::overlay(None)));
    let prepare = |p: &mut Picture| {
        let Some(l) = launcher() else { return };
        if p.effect.is_none() {
            return;
        }
        let window = &l.window;
        if fx::host::frame_rate().is_none() {
            end_transition(window, p);
            if !l.shown.get() {
                let _ = window.hide();
            }
            return;
        }
        let scale = window.window().scale_factor();
        let size = window.window().size().to_logical(scale);
        place_stage(window, size.width, size.height);
        if p.fit(size.width, size.height, scale) {
            l.need_capture.set(true);
        }
        if let Some(t) = p.effect.as_mut() {
            t.set_panel_rect(panel_rect(window));
        }
    };
    let follow = |p: &mut Picture| {
        let Some(l) = launcher() else { return };
        let Some(t) = p.effect.as_mut() else { return };
        let window = &l.window;
        if l.need_capture.get() && t.capturing() && capture_panel(window, t.as_mut()) {
            l.need_capture.set(false);
        }
        window.set_panel_hidden(t.capturing());
        if t.finished() {
            end_transition(window, p);
            let _ = window.hide();
        }
    };
    let timer = fx::host::attach(window.window(), picture.clone(), prepare, follow);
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
        Action::Browse(scope) => return browse(scope),
        Action::Tool { tool, mode, secondary: alternate, busy } => {
            let Some(mode) = (if secondary { alternate } else { (!busy).then_some(mode) }) else { return };
            l.hide_immediately();
            let run = move || {
                let _ = crate::tools::run(tool, mode, true);
            };
            // The launcher is to be off the screen before a capture of it.
            if tool == Tool::Dictate { run() } else { slint::Timer::single_shot(UNMAPPED, run) }
        }
        Action::Theme(id) => {
            if secondary {
                l.search.borrow_mut().navigate(&l.window, LauncherScope::Wallpapers, Some(id), "");
                return;
            } else if let Err(error) = themes::set_theme(&id, false) {
                crate::notifications::toast("Couldn’t apply theme", &error, &[], None);
            }
        }
        Action::ShowTheme(id) => {
            l.search.borrow_mut().show_theme(&l.window, &id);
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
            if !crate::clipboard::copy(id) {
                return;
            }
            if !secondary && crate::clipboard::can_paste() {
                l.hide_immediately();
                let _ = slint::spawn_local(async move {
                    platform::settled().await;
                    if !crate::clipboard::paste_entry(id).await {
                        crate::notifications::toast("Nothing was pasted", "No app took it. It's still on the clipboard.", &[], None);
                    }
                });
            }
        }
        Action::Dictation(text) if secondary => {
            crate::clipboard::copy_text(&text);
        }
        Action::Dictation(text) => crate::tools::dictation::reopen(text),
        Action::Window(index) => compositor::focus_window(&l.search.borrow().windows[index]),
        Action::CalcCopy(text) => {
            crate::clipboard::copy_text(&text);
        }
        Action::System(verb) => {
            let engine = paths::system_manager().display().to_string();
            launch::in_terminal("speshell-system", &[engine, verb.into(), "--hold".into()], None);
        }
        Action::Note(name) => crate::notes::open(&screen(), &name),
        Action::NoteLine(line) => crate::notes::open_line(&screen(), &line),
        Action::Ask { sure, run } => {
            if sure && !l.search.borrow_mut().asked_again(i as usize) {
                return;
            }
            if let Err(why) = run() {
                crate::notifications::toast("That didn’t work", &why, &[], None);
            }
        }
        Action::NewTimer => crate::clock::timers::create_and_open(&screen()),
        Action::Dashboard => crate::bar::panels::open_dashboard(PanelName::None, &screen()),
        Action::Panel(name) => crate::bar::panels::open_at(name, &screen(), None),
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
        Action::SwitchVersion => {
            if let Err(error) = themes::switch_to(themes::active().version.other()) {
                crate::notifications::toast("Couldn’t switch the theme", &error, &[], None);
            }
        }
        Action::Mirror => {
            crate::display::monitors::toggle_mirror();
        }
        Action::Web(url) => launch::open(&url),
    }
    close();
}

pub const COMMAND: crate::core::ipc::Command = crate::core::ipc::Command::new("launcher", "[open | close | toggle]", |args| {
    match args {
        "" | "toggle" | "open" if crate::lock::engaged() => return Some(crate::lock::REFUSAL.into()),
        "" | "toggle" => toggle(""),
        "open" => open(""),
        "close" => close(),
        _ => return None,
    }
    Some("ok".into())
})
.public("open");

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
    size(&window, &settings::get());
    window.set_stage(stage);
    let room = room(&window, stage);
    platform::update_spec(window.window(), |s| s.room = room);
    let search = Search::default();
    window.set_results(ModelRc::from(search.model.clone()));
    let fx = themes::effects_can_draw().then(|| attach_transition(&window));
    let part = Rc::new(Launcher {
        window: window.clone_strong(),
        shown: Cell::new(false),
        screen: RefCell::default(),
        search: RefCell::new(search),
        preview: RefCell::default(),
        _preview_face: themes::effects_can_draw().then(|| preview::attach_face(&window)),
        stage: Cell::new(stage),
        fx,
        need_capture: Cell::new(false),
        listing: RefCell::default(),
    });
    crate::slint_set!(window,
        on_edited => |text| { if let Some(l) = launcher() { edited(&l, &text); } },
        on_panel_changed => || { if let Some(l) = launcher() { l.need_capture.set(true); } },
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
        if let Some(l) = launcher().filter(|l| std::ptr::eq(l.window.window(), closed)) {
            l.hide_immediately();
        }
    });
    platform::on_dim_clicked(close);
    settings::on_change(|s| {
        let Some(l) = launcher() else { return };
        size(&l.window, s);
        if l.shown.get() {
            l.search.borrow_mut().refresh(&l.window);
        }
        preview::warm_faces();
    });
    themes::on_change(|| {
        if let Some(l) = launcher() {
            l.wear_theme();
        }
    });
    fx::host::on_resumed(preview::warm_faces);
    LAUNCHER.set(Some(part));
    preview::warm_faces();
}
