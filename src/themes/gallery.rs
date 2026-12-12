//! The theme gallery (ThemeGallery.qml): a theme, then its wallpaper, previewed full screen
//! on the focused screen. The previewed theme's colors go on the whole shell while it shows;
//! behind, its wallpaper comes in by the theme's own transition (by a fade between a theme's
//! wallpapers), and its clock face shows. Quick moves wait for the keys to rest. Applying
//! lets the interface go, sets the theme under its wallpaper (already the one on screen, so
//! the desktop there takes it at once), and lets the wallpaper behind go once the desktop
//! shows it. Closed, it holds no pictures and runs nothing.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use chrono::Timelike;
use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::core::{hyprland, settings, windows};
use crate::platform::{self, LayerSpec, gl};
use crate::themes::fx::{self, Effect, Frame, Texture, gpu, item::ShaderItem, target::ClockEffect};
use crate::themes::library::{self, Library};
use crate::themes::wallpaper::{self, Fade, Source};
use crate::themes::{self, Shown, palette};
use crate::{GalleryCard, ThemeGalleryWindow};

/// A pause between moves this long ends a quick run of them.
const SETTLE: Duration = Duration::from_millis(280);
/// How long opening waits for the pictures, so they arrive with it, not after.
const OPEN_WAIT: Duration = Duration::from_millis(300);
/// How long the wallpaper behind waits for the desktop to show an applied one.
const DESKTOP_WAIT: Duration = Duration::from_secs(2);
/// A wheel's notch, as the platform gives it.
const NOTCH: f32 = 60.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    Themes,
    Wallpapers,
}

/// "closed"; "opening" while its pictures come; "open"; then, closing, "chrome" while the
/// interface fades, "waiting" for the wallpaper behind and the desktop to settle, and
/// "backdrop" while the wallpaper behind fades.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Closed,
    Opening,
    Open,
    Chrome,
    Waiting,
    Backdrop,
}

/// What shows behind: the wallpaper, and how it came in.
#[derive(Clone, Copy, PartialEq)]
enum Arrival {
    /// As it is, as the gallery opens on what the desktop shows.
    Placed,
    /// By its theme's wallpaper transition.
    Theme,
    Fade,
}

/// The wallpaper behind: the picture it shows, and the transition bringing it in.
struct Backdrop {
    current: Option<Texture>,
    base: ShaderItem,
    transition: Option<Box<dyn Effect>>,
    size: (f32, f32),
}

impl Effect for Backdrop {
    fn advance(&mut self, dt: f64) {
        if let Some(t) = &mut self.transition {
            t.advance(dt);
            if t.finished() {
                self.transition = None;
            }
        }
    }

    fn render(&mut self, frame: &mut Frame) {
        if let Some(current) = &self.current {
            self.base.set_rect(0.0, 0.0, self.size.0, self.size.1).set_texture("source", current, false);
            frame.draw(&mut [&mut self.base]);
        }
        if let Some(t) = &mut self.transition {
            t.render(frame);
        }
    }

    fn animating(&self) -> bool {
        self.transition.is_some()
    }

    fn set_frame_rate(&mut self, fps: u32) {
        if let Some(t) = &mut self.transition {
            t.set_frame_rate(fps);
        }
    }
}

type Face = Option<Box<dyn ClockEffect>>;
/// Wallpapers by path, with their titles.
type Titled = Vec<(PathBuf, String)>;

struct Part {
    window: ThemeGalleryWindow,
    phase: Cell<Phase>,
    output: RefCell<String>,
    library: RefCell<Library>,
    step: Cell<Step>,
    from_themes: Cell<bool>,
    selected: RefCell<String>,
    wallpaper: RefCell<Option<PathBuf>>,
    query: RefCell<String>,
    last_move: Cell<Option<Instant>>,
    wheel: Cell<f32>,
    /// The theme and wallpaper to apply once the interface has gone.
    pending: RefCell<Option<(String, Option<PathBuf>)>>,
    /// Applied: the desktop under it is to show it.
    applying: Cell<bool>,
    /// What shows behind, and the theme it is of.
    shown: RefCell<Option<(String, Source)>>,
    /// Pictures being made for behind, and for the cards, until the window opens; `opened`
    /// counts the openings, so a card's picture made for an earlier one is dropped.
    asked: Cell<u64>,
    opened: Cell<u64>,
    decoding: Cell<bool>,
    thumbs_waiting: Cell<usize>,
    /// The cards' pictures, by what they show and their size.
    thumbs: RefCell<Vec<(Source, Image)>>,
    theme_cards: Rc<VecModel<GalleryCard>>,
    theme_sources: RefCell<Vec<Source>>,
    wallpaper_cards: Rc<VecModel<GalleryCard>>,
    wallpaper_sources: RefCell<Vec<Source>>,
    hues: Rc<VecModel<slint::Color>>,
    ramp: Rc<VecModel<slint::Color>>,
    /// The effects whose clock face shows, with their palette.
    face_theme: RefCell<Option<(fx::Theme, fx::palette::Palette)>>,
    backdrop: Option<Rc<RefCell<fx::Picture<Backdrop>>>>,
    face: Option<Rc<RefCell<fx::Picture<Face>>>>,
    _timers: Vec<Rc<slint::Timer>>,
    settle: slint::Timer,
    fade: slint::Timer,
    face_swap: slint::Timer,
    wait: slint::Timer,
}

impl Drop for Part {
    fn drop(&mut self) {
        let _ = self.window.hide();
        windows::remove(self.window.window());
        platform::release(self.window.window());
    }
}

thread_local! {
    /// The gallery while it shows; closed, it is gone, window and all.
    static PART: RefCell<Option<Rc<Part>>> = const { RefCell::new(None) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
}

fn part() -> Option<Rc<Part>> {
    PART.with(|p| p.borrow().clone())
}

/// Opens the gallery at `step`, or starts it over there while it shows.
pub fn open(step: Step) -> String {
    let part = part().filter(|p| p.phase.get() != Phase::Closed).unwrap_or_else(|| {
        drop(PART.with(|p| p.take()));
        make()
    });
    part.start(step);
    String::new()
}

pub fn close() {
    if let Some(part) = part()
        && matches!(part.phase.get(), Phase::Open | Phase::Opening)
    {
        part.close();
    }
}

pub fn toggle(step: Step) -> String {
    match part().map(|p| p.phase.get()) {
        Some(Phase::Open | Phase::Opening) => {
            close();
            String::new()
        }
        _ => open(step),
    }
}

fn image_of(pixels: Vec<u8>, w: u32, h: u32) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&pixels, w, h))
}

/// A card's size in px on `output`, as the window lays it out: a 16:9 tile a seventh and a
/// half of the screen's width, within half and four fifths of a panel's width.
fn card_px(output: &str) -> (u32, u32) {
    let (w, h) = platform::screen_size(Some(output));
    let scale = platform::scale_of(output);
    let panel = (340.0 * settings::get().appearance.text_scale.max(1.0)).round();
    let margin = (24f64).max(w.min(h) as f64 * 0.05).round();
    let card = (panel / 2.0).max((panel * 0.8).min((w as f64 - margin * 2.0) / 7.5)).round();
    (((card * scale).round().max(1.0)) as u32, ((card * 9.0 / 16.0 * scale).round().max(1.0)) as u32)
}

fn make() -> Rc<Part> {
    let spec = LayerSpec {
        namespace: "speshell-themes".into(),
        layer: Layer::Overlay,
        anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
        exclusive_zone: -1,
        keyboard: KeyboardInteractivity::Exclusive,
        ..LayerSpec::default()
    };
    let window = platform::with_spec(spec, || ThemeGalleryWindow::new().expect("theme gallery"));
    windows::add("themes", windows::Win::Gallery(window.clone_strong()));
    let mut timers = Vec::new();
    let draws = themes::effects_can_draw();
    let backdrop = draws.then(|| {
        let picture = Rc::new(RefCell::new(
            fx::Picture::new(Backdrop { current: None, base: copy(), transition: None, size: (0.0, 0.0) }, {
                let window = window.as_weak();
                move |image| {
                    if let Some(w) = window.upgrade() {
                        w.global::<crate::Gallery>().set_backdrop(image);
                    }
                }
            })
            .opaque(),
        ));
        timers.push(fx::host::attach(
            window.window(),
            picture.clone(),
            {
                let window = window.as_weak();
                move |p| {
                    let Some(w) = window.upgrade() else { return };
                    let scale = w.window().scale_factor();
                    let size = w.window().size().to_logical(scale);
                    p.effect.size = (size.width, size.height);
                    p.fit(size.width, size.height, scale);
                }
            },
            {
                // A transition's end lets closing move on.
                let mut was = false;
                move |p| {
                    let busy = p.effect.transition.is_some();
                    if was && !busy {
                        slint::Timer::single_shot(Duration::ZERO, || {
                            if let Some(part) = part() {
                                part.leave();
                            }
                        });
                    }
                    was = busy;
                }
            },
            redraw(&window),
        ));
        picture
    });
    let face = draws.then(|| {
        let picture: Rc<RefCell<fx::Picture<Face>>> = Rc::new(RefCell::new(fx::Picture::new(None, {
            let window = window.as_weak();
            move |image| {
                if let Some(w) = window.upgrade() {
                    w.global::<crate::Gallery>().set_face(image);
                }
            }
        })));
        let made: Rc<Cell<(f32, Option<fx::Theme>)>> = Rc::new(Cell::new((0.0, None)));
        timers.push(fx::host::attach(
            window.window(),
            picture.clone(),
            {
                let window = window.as_weak();
                move |p| {
                    let (Some(w), Some(part)) = (window.upgrade(), part()) else { return };
                    let want = w.global::<crate::Gallery>().get_face_size();
                    let face_theme = *part.face_theme.borrow();
                    let Some((theme, palette)) = face_theme.filter(|_| want > 0.0) else {
                        if p.effect.take().is_some() {
                            made.set((0.0, None));
                        }
                        return;
                    };
                    if p.effect.is_none() || made.get() != (want, Some(theme)) {
                        made.set((want, Some(theme)));
                        p.effect = Some(theme.clock_face(&palette, 0.0, 0.0, want));
                    }
                    let now = chrono::Local::now();
                    if let Some(face) = p.effect.as_mut() {
                        face.set_time(now.hour() as i32, now.minute() as i32, now.second() as i32);
                        face.set_running(fx::host::frame_rate().is_some());
                    }
                    p.fit(want, want, w.window().scale_factor());
                }
            },
            |_| {},
            redraw(&window),
        ));
        picture
    });
    let made = Rc::new(Part {
        window,
        phase: Cell::new(Phase::Closed),
        output: RefCell::default(),
        library: RefCell::new(Library::scan()),
        step: Cell::new(Step::Themes),
        from_themes: Cell::new(false),
        selected: RefCell::default(),
        wallpaper: RefCell::default(),
        query: RefCell::default(),
        last_move: Cell::new(None),
        wheel: Cell::new(0.0),
        pending: RefCell::default(),
        applying: Cell::new(false),
        shown: RefCell::default(),
        asked: Cell::new(0),
        opened: Cell::new(0),
        decoding: Cell::new(false),
        thumbs_waiting: Cell::new(0),
        thumbs: RefCell::default(),
        theme_cards: Rc::new(VecModel::default()),
        theme_sources: RefCell::default(),
        wallpaper_cards: Rc::new(VecModel::default()),
        wallpaper_sources: RefCell::default(),
        hues: Rc::new(VecModel::default()),
        ramp: Rc::new(VecModel::default()),
        face_theme: RefCell::default(),
        backdrop,
        face,
        _timers: timers,
        settle: slint::Timer::default(),
        fade: slint::Timer::default(),
        face_swap: slint::Timer::default(),
        wait: slint::Timer::default(),
    });
    let g = made.window.global::<crate::Gallery>();
    g.set_themes(ModelRc::from(made.theme_cards.clone()));
    g.set_wallpapers(ModelRc::from(made.wallpaper_cards.clone()));
    g.set_hues(ModelRc::from(made.hues.clone()));
    g.set_ramp(ModelRc::from(made.ramp.clone()));
    let with = |f: fn(&Part)| {
        move || {
            if let Some(p) = part().filter(|p| p.phase.get() == Phase::Open) {
                f(&p);
            }
        }
    };
    g.on_move(|delta, repeated| {
        if let Some(p) = part().filter(|p| p.phase.get() == Phase::Open) {
            p.step_by(delta, repeated);
        }
    });
    g.on_wheel(|dx, dy| {
        if let Some(p) = part().filter(|p| p.phase.get() == Phase::Open) {
            let mut acc = p.wheel.get() + if dx != 0.0 { dx } else { dy };
            while acc <= -NOTCH {
                acc += NOTCH;
                p.step_by(1, false);
            }
            while acc >= NOTCH {
                acc -= NOTCH;
                p.step_by(-1, false);
            }
            p.wheel.set(acc);
        }
    });
    g.on_pick(|i| {
        if let Some(p) = part().filter(|p| p.phase.get() == Phase::Open) {
            p.pick(i as usize);
        }
    });
    // A double-click goes on with the card its first click picked.
    g.on_confirm(|_| {
        if let Some(p) = part().filter(|p| p.phase.get() == Phase::Open) {
            if p.step.get() == Step::Wallpapers { p.apply() } else { p.advance() }
        }
    });
    g.on_advance(with(Part::advance));
    g.on_retreat(with(Part::retreat));
    g.on_back(with(Part::back_to_themes));
    g.on_surprise(with(Part::surprise));
    g.on_close(with(Part::close));
    g.on_filtered(|text| {
        if let Some(p) = part().filter(|p| p.phase.get() == Phase::Open) {
            p.query.replace(text.trim().to_lowercase());
            p.refilter();
        }
    });
    if !WATCHING.replace(true) {
        // Another theme or wallpaper set while it shows (`msg theme set`): what is in use moves,
        // and the colors it previews go back on.
        themes::on_worn(|| {
            if let Some(p) = part().filter(|p| p.phase.get() == Phase::Open) {
                p.rebuild();
            }
        });
        wallpaper::on_shown(|output| {
            if let Some(p) = part()
                && p.applying.get()
                && *p.output.borrow() == output
            {
                p.applying.set(false);
                p.wait.stop();
                p.leave();
            }
        });
    }
    PART.with(|p| p.replace(Some(made.clone())));
    made
}

fn copy() -> ShaderItem {
    let mut item = ShaderItem::new("copy.frag");
    item.blending = false;
    item
}

/// Redraws the gallery's window while it shows: its effects' timer ticks run on this.
fn redraw(window: &ThemeGalleryWindow) -> impl Fn() -> bool + 'static {
    let window = window.as_weak();
    move || {
        window.upgrade().is_some_and(|w| {
            let showing = w.window().is_visible();
            if showing {
                w.window().request_redraw();
            }
            showing
        })
    }
}

impl Part {
    fn g(&self) -> crate::Gallery<'_> {
        self.window.global::<crate::Gallery>()
    }

    /// The themes the filter lets through; all of them at the wallpapers.
    fn themes(&self) -> Vec<library::Theme> {
        let q = self.query.borrow();
        let library = self.library.borrow();
        library
            .themes
            .iter()
            .filter(|t| {
                self.step.get() == Step::Wallpapers
                    || q.is_empty()
                    || t.name.to_lowercase().contains(q.as_str())
                    || t.id.contains(q.as_str())
                    || t.effects.contains(q.as_str())
            })
            .cloned()
            .collect()
    }

    /// The selected theme's wallpapers, and those the filter lets through: (path, title).
    fn wallpapers(&self) -> (Titled, Titled) {
        let library = self.library.borrow();
        let selected = self.selected.borrow();
        let all: Vec<(PathBuf, String)> = library.wallpapers_of(&selected).map(|w| (w.path.clone(), w.title.clone())).collect();
        let q = self.query.borrow();
        let shown = all.iter().filter(|w| self.step.get() == Step::Themes || w.1.to_lowercase().contains(q.as_str())).cloned().collect();
        (all, shown)
    }

    fn theme(&self, id: &str) -> library::Theme {
        self.library.borrow().theme(id).clone()
    }

    /// What a theme's wallpaper (`path`, or its default for none) shows.
    fn source(&self, id: &str, path: Option<&PathBuf>) -> Source {
        path.map_or_else(|| Source::default_for(&palette::merged(&self.theme(id).colors)), |p| Source::File(p.clone()))
    }

    fn start(&self, step: Step) {
        // Closing: what it was to apply applies now, and it opens anew.
        if matches!(self.phase.get(), Phase::Chrome | Phase::Waiting | Phase::Backdrop) {
            self.apply_pending(None);
            self.finish();
        }
        crate::launcher::close();
        crate::bar::panels::close();
        self.settle.stop();
        self.fade.stop();
        self.wait.stop();
        self.face_swap.stop();
        self.applying.set(false);
        self.pending.replace(None);
        self.from_themes.set(false);
        self.query.replace(String::new());
        self.g().set_query(SharedString::new());
        let reopening = matches!(self.phase.get(), Phase::Open | Phase::Opening);
        if !reopening {
            let output =
                Some(hyprland::focused_monitor()).filter(|o| !o.is_empty()).or_else(|| platform::outputs().first().map(|o| o.0.clone())).unwrap_or_default();
            self.output.replace(output.clone());
            if let Some(adapter) = platform::adapter_of(self.window.window()) {
                adapter.update_spec(|s| {
                    s.output = Some(output.clone());
                    s.keyboard = KeyboardInteractivity::Exclusive;
                    s.input = true;
                });
            }
            self.library.replace(Library::scan());
            self.thumbs.borrow_mut().clear();
            self.thumbs_waiting.set(0);
            self.opened.set(self.opened.get() + 1);
        }
        let saved = themes::saved();
        self.select(&saved.theme);
        if !saved.wallpaper.is_empty() {
            self.wallpaper.replace(Some(PathBuf::from(&saved.wallpaper)));
        }
        self.step.set(step);
        let selected = self.selected.borrow().clone();
        let theme = self.theme(&selected);
        self.face_theme.replace(theme.fx().filter(|_| themes::effects_can_draw()).map(|f| (f, theme.fx_palette())));
        themes::controls::preview(Some(*self.face_theme.borrow()));
        self.g().set_face_shown(true);
        self.rebuild();
        if reopening {
            self.show_selection();
            return;
        }
        // Opens once what it shows is there, so nothing arrives after it.
        self.phase.set(Phase::Opening);
        let source = self.source(&selected, self.wallpaper.borrow().as_ref());
        self.show_backdrop(source, Arrival::Placed);
        self.wait.start(slint::TimerMode::SingleShot, OPEN_WAIT, || {
            if let Some(p) = part() {
                p.reveal();
            }
        });
        self.ready();
    }

    /// Maps the window once its pictures are in, or opening has waited long enough.
    fn ready(&self) {
        if self.phase.get() == Phase::Opening && !self.decoding.get() && self.thumbs_waiting.get() == 0 {
            self.reveal();
        }
    }

    fn reveal(&self) {
        if self.phase.get() != Phase::Opening {
            return;
        }
        self.wait.stop();
        self.phase.set(Phase::Open);
        let g = self.g();
        g.set_open(true);
        g.set_backdrop_shown(true);
        let _ = self.window.show();
        self.window.invoke_focus_filter();
        self.publish();
    }

    fn select(&self, id: &str) {
        self.selected.replace(id.to_string());
        let wallpaper = self.library.borrow().wallpaper_for(id, &themes::saved());
        self.wallpaper.replace(wallpaper);
    }

    fn selected_active(&self) -> bool {
        *self.selected.borrow() == themes::saved().theme
    }

    fn applied(&self) -> bool {
        let saved = themes::saved();
        let wallpaper = self.wallpaper.borrow().as_ref().map(|w| w.to_string_lossy().into_owned()).unwrap_or_default();
        self.selected_active() && (!themes::draws_wallpaper() || wallpaper == saved.wallpaper)
    }

    fn picking_wallpapers(&self) -> bool {
        themes::draws_wallpaper() && self.wallpapers().0.len() > 1
    }

    /// Rebuilds the rows from the library, the step, and the filter, and publishes.
    fn rebuild(&self) {
        let saved = themes::saved();
        let (cw, ch) = card_px(&self.output.borrow());
        let themes = self.themes();
        let mut sources = Vec::new();
        let cards: Vec<GalleryCard> = themes
            .iter()
            .map(|t| {
                let p = palette::merged(&t.colors);
                let source = self.source(&t.id, self.library.borrow().wallpaper_for(&t.id, &saved).as_ref());
                sources.push(source.clone());
                card(&t.name, &p, self.thumb(&source, cw, ch), t.id == saved.theme)
            })
            .collect();
        self.theme_sources.replace(sources);
        self.theme_cards.set_vec(cards);
        let selected = self.selected.borrow().clone();
        let p = palette::merged(&self.theme(&selected).colors);
        let (_, wallpapers) = self.wallpapers();
        let mut sources = Vec::new();
        let cards: Vec<GalleryCard> = if self.step.get() == Step::Wallpapers {
            wallpapers
                .iter()
                .map(|(path, title)| {
                    let source = Source::File(path.clone());
                    sources.push(source.clone());
                    card(title, &p, self.thumb(&source, cw, ch), selected == saved.theme && path.as_os_str() == saved.wallpaper.as_str())
                })
                .collect()
        } else {
            Vec::new()
        };
        self.wallpaper_sources.replace(sources);
        self.wallpaper_cards.set_vec(cards);
        self.publish();
    }

    /// A card's picture: made already, or made on a thread and put in its card when done.
    fn thumb(&self, source: &Source, w: u32, h: u32) -> Image {
        if let Some((_, image)) = self.thumbs.borrow().iter().find(|t| t.0 == *source) {
            return image.clone();
        }
        self.thumbs.borrow_mut().push((source.clone(), Image::default()));
        self.thumbs_waiting.set(self.thumbs_waiting.get() + 1);
        let source = source.clone();
        let opened = self.opened.get();
        std::thread::spawn(move || {
            let pixels = source.pixels(w, h);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(part) = part().filter(|p| p.opened.get() == opened) else { return };
                part.thumbs_waiting.set(part.thumbs_waiting.get().saturating_sub(1));
                if let Some(pixels) = pixels {
                    let image = image_of(pixels, w, h);
                    if let Some(entry) = part.thumbs.borrow_mut().iter_mut().find(|t| t.0 == source) {
                        entry.1 = image.clone();
                    }
                    for (sources, cards) in [(&part.theme_sources, &part.theme_cards), (&part.wallpaper_sources, &part.wallpaper_cards)] {
                        for (i, s) in sources.borrow().iter().enumerate() {
                            if *s == source
                                && let Some(mut c) = cards.row_data(i)
                            {
                                c.picture = image.clone();
                                cards.set_row_data(i, c);
                            }
                        }
                    }
                }
                part.ready();
            });
        });
        Image::default()
    }

    /// Publishes what the window shows of the selection, and wears its colors.
    fn publish(&self) {
        let g = self.g();
        let at_wallpapers = self.step.get() == Step::Wallpapers;
        let themes = self.themes();
        let all_themes = self.library.borrow().themes.len();
        let selected = self.selected.borrow().clone();
        let theme = self.theme(&selected);
        let (all, wallpapers) = self.wallpapers();
        let wallpaper = self.wallpaper.borrow().clone();
        let theme_index = themes.iter().position(|t| t.id == selected);
        let wallpaper_index = wallpapers.iter().position(|w| Some(&w.0) == wallpaper.as_ref());
        let q = self.query.borrow().clone();
        let (applied, active, picking) = (self.applied(), self.selected_active(), self.picking_wallpapers());
        let (index, count, in_use) = if at_wallpapers { (wallpaper_index, wallpapers.len(), applied) } else { (theme_index, themes.len(), active) };
        g.set_at_wallpapers(at_wallpapers);
        g.set_from_themes(self.from_themes.get());
        g.set_theme_index(theme_index.map_or(-1, |i| i as i32));
        g.set_wallpaper_index(wallpaper_index.map_or(-1, |i| i as i32));
        g.set_count(
            match (at_wallpapers, q.is_empty()) {
                (true, true) => format!("{} in {}", all.len(), theme.name),
                (true, false) => format!("{} of {}", wallpapers.len(), all.len()),
                (false, true) => format!("{all_themes} installed"),
                (false, false) => format!("{} of {all_themes}", themes.len()),
            }
            .into(),
        );
        g.set_place(
            index
                .map_or(String::new(), |i| {
                    format!("{} {} of {count}{}", if at_wallpapers { "Wallpaper" } else { "Theme" }, i + 1, if in_use { "  ·  In use" } else { "" })
                })
                .into(),
        );
        g.set_in_use(in_use);
        let wallpaper_title = wallpaper_index.map(|i| wallpapers[i].1.clone());
        let has_selection = theme_index.is_some() || at_wallpapers;
        g.set_name(
            if !has_selection {
                String::new()
            } else if at_wallpapers {
                wallpaper_title.clone().unwrap_or_default()
            } else {
                theme.name.clone()
            }
            .into(),
        );
        g.set_description(
            if !has_selection {
                String::new()
            } else if at_wallpapers {
                theme.name.clone()
            } else {
                theme.description.clone()
            }
            .into(),
        );
        let mut details = Vec::new();
        if !at_wallpapers && has_selection {
            if theme.effects_dir.is_empty() {
                details.push("No effects".to_string());
            } else if theme.effects != theme.id {
                let mut chars = theme.effects.chars();
                details.push(format!("{} effects", chars.next().map(|c| c.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default()));
            }
            details.extend(wallpaper_title);
            if all.len() > 1 {
                details.push(format!("{} wallpapers", all.len()));
            }
        }
        g.set_details(details.join("  ·  ").into());
        let onward = !at_wallpapers && picking;
        g.set_primary(
            if onward {
                "Choose wallpaper"
            } else if applied {
                "In use"
            } else if active {
                "Apply wallpaper"
            } else {
                "Apply theme"
            }
            .into(),
        );
        g.set_primary_icon(
            if onward {
                "chevron-right"
            } else if applied {
                "check"
            } else {
                ""
            }
            .into(),
        );
        g.set_primary_done(applied && !onward);
        g.set_can_surprise(if at_wallpapers { wallpapers.len() > 1 } else { themes.len() > 1 });
        let empty = if at_wallpapers { wallpapers.is_empty() } else { themes.is_empty() };
        g.set_empty(
            if !empty {
                String::new()
            } else if q.is_empty() {
                (if at_wallpapers { "No wallpapers" } else { "No themes" }).to_string()
            } else {
                format!("{} matches “{}”", if at_wallpapers { "No wallpaper" } else { "No theme" }, g.get_query().trim())
            }
            .into(),
        );
        g.set_enter_hint(if onward { "Choose wallpaper" } else { "Apply" }.into());
        g.set_esc_hint(if at_wallpapers && self.from_themes.get() { "Back" } else { "Close" }.into());
        let p = palette::merged(&theme.colors);
        let colors = |keys: &[&str]| keys.iter().map(|k| p.get(k)).collect::<Vec<_>>();
        set_colors(&self.hues, colors(&["accent", "red", "peach", "yellow", "green", "teal", "sky", "blue", "pink", "rosewater"]));
        set_colors(&self.ramp, colors(&["crust", "mantle", "base", "surface0", "surface1", "surface2", "overlay0", "subtext0", "text"]));
        g.set_has_face(self.face_theme.borrow().is_some());
        // The shell wears the previewed theme's colors while it shows, and until the
        // picked theme applies.
        if self.phase.get() != Phase::Closed && (matches!(self.phase.get(), Phase::Open | Phase::Opening) || self.pending.borrow().is_some()) {
            themes::wear_palette(&p);
        }
    }

    fn pick(&self, i: usize) {
        if self.step.get() == Step::Wallpapers {
            let Some((path, _)) = self.wallpapers().1.get(i).cloned() else { return };
            self.wallpaper.replace(Some(path));
        } else {
            let Some(id) = self.themes().get(i).map(|t| t.id.clone()) else { return };
            self.select(&id);
        }
        self.moved(false);
    }

    /// Steps through the step's row, wrapping around.
    fn step_by(&self, delta: i32, repeated: bool) {
        if self.step.get() == Step::Wallpapers {
            let (_, wallpapers) = self.wallpapers();
            if wallpapers.is_empty() {
                return;
            }
            let at = wallpapers.iter().position(|w| Some(&w.0) == self.wallpaper.borrow().as_ref()).unwrap_or(0) as i32;
            let n = wallpapers.len() as i32;
            self.wallpaper.replace(Some(wallpapers[(at + delta).rem_euclid(n) as usize].0.clone()));
        } else {
            let themes = self.themes();
            if themes.is_empty() {
                return;
            }
            let at = themes.iter().position(|t| t.id == *self.selected.borrow()).unwrap_or(0) as i32;
            let n = themes.len() as i32;
            self.select(&themes[(at + delta).rem_euclid(n) as usize].id.clone());
        }
        self.moved(repeated);
    }

    /// The selection moved: it shows behind at once, or, in a quick run of moves (a held
    /// key repeating them), once they rest, so a run doesn't start a transition per step.
    fn moved(&self, repeated: bool) {
        let now = Instant::now();
        let quick = repeated || self.last_move.get().is_some_and(|t| now - t < SETTLE);
        self.last_move.set(Some(now));
        self.publish();
        if quick {
            self.settle.start(slint::TimerMode::SingleShot, SETTLE, || {
                if let Some(p) = part() {
                    p.show_selection();
                }
            });
            if self.face_theme_of_selection() != self.face_theme.borrow().as_ref().map(|f| f.0) {
                self.g().set_face_shown(false);
            }
        } else {
            self.show_selection();
        }
    }

    fn face_theme_of_selection(&self) -> Option<fx::Theme> {
        self.theme(&self.selected.borrow()).fx().filter(|_| themes::effects_can_draw())
    }

    /// The selection shows behind, and its clock face, swapped out of sight.
    fn show_selection(&self) {
        self.settle.stop();
        let selected = self.selected.borrow().clone();
        let source = self.source(&selected, self.wallpaper.borrow().as_ref());
        let theme_changed = self.shown.borrow().as_ref().is_none_or(|s| s.0 != selected);
        let arrival = if self.step.get() == Step::Themes && theme_changed { Arrival::Theme } else { Arrival::Fade };
        if self.shown.borrow().as_ref().is_none_or(|s| s.1 != source) {
            self.show_backdrop(source, arrival);
        }
        let face = self.face_theme_of_selection();
        if face != self.face_theme.borrow().as_ref().map(|f| f.0) {
            self.g().set_face_shown(false);
            let palette = self.theme(&selected).fx_palette();
            self.face_swap.start(slint::TimerMode::SingleShot, Duration::from_millis(100), move || {
                if let Some(p) = part() {
                    p.face_theme.replace(face.map(|f| (f, palette)));
                    themes::controls::preview(Some(face.map(|f| (f, palette))));
                    p.g().set_has_face(face.is_some());
                    p.g().set_face_shown(true);
                }
            });
        } else {
            self.g().set_face_shown(true);
        }
    }

    /// Brings `source` in behind, made at the screen's size on a thread.
    fn show_backdrop(&self, source: Source, arrival: Arrival) {
        let selected = self.selected.borrow().clone();
        self.shown.replace(Some((selected.clone(), source.clone())));
        let theme = self.theme(&selected);
        let output = self.output.borrow().clone();
        let (w, h) = platform::screen_size(Some(&output));
        let scale = platform::scale_of(&output);
        let (pw, ph) = ((w as f64 * scale).round().max(1.0) as u32, (h as f64 * scale).round().max(1.0) as u32);
        let asked = self.asked.get() + 1;
        self.asked.set(asked);
        self.decoding.set(true);
        std::thread::spawn(move || {
            let pixels = source.pixels(pw, ph);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(part) = part().filter(|p| p.asked.get() == asked) else { return };
                part.decoding.set(false);
                if let Some(pixels) = pixels {
                    part.place_backdrop(pixels, (pw, ph), (w as f32, h as f32), arrival, &theme);
                }
                part.ready();
                part.leave();
            });
        });
    }

    fn place_backdrop(&self, pixels: Vec<u8>, (pw, ph): (u32, u32), size: (f32, f32), arrival: Arrival, theme: &library::Theme) {
        let Some(backdrop) = &self.backdrop else {
            // Drawn on the CPU: the picture as it is.
            self.g().set_backdrop(image_of(pixels, pw, ph));
            return;
        };
        gl::make_current();
        let gpu = gpu();
        let mut p = backdrop.borrow_mut();
        let speed = settings::get().appearance.wallpaper_transition_speed as f32;
        let moving = arrival != Arrival::Placed && speed > 0.0 && fx::host::frame_rate().is_some();
        let outgoing = if moving { p.snapshot() } else { None };
        let clock = fx::clock::EffectClock::new(fx::host::frame_rate().unwrap_or(0), speed);
        p.effect.transition = outgoing.map(|outgoing| -> Box<dyn Effect> {
            match theme.fx().filter(|_| arrival == Arrival::Theme) {
                Some(effects) => effects.wallpaper_transition(&theme.fx_palette(), size.0, size.1, outgoing, || gpu.texture_rgba(&pixels, pw, ph), clock),
                None => Box::new(Fade::new(outgoing, size, clock)),
            }
        });
        p.effect.current = Some(gpu.texture_rgba(&pixels, pw, ph));
        drop(p);
        // The transition's programs built now, not in its first frame, which would then stall.
        gpu.prewarm();
        self.window.window().request_redraw();
    }

    fn busy(&self) -> bool {
        self.decoding.get() || self.backdrop.as_ref().is_some_and(|b| b.borrow().effect.transition.is_some())
    }

    /// On to the selected theme's wallpapers, from the one previewed.
    fn choose_wallpaper(&self) {
        if self.themes().iter().all(|t| t.id != *self.selected.borrow()) {
            return;
        }
        self.clear_query();
        self.from_themes.set(true);
        self.step.set(Step::Wallpapers);
        self.rebuild();
    }

    fn back_to_themes(&self) {
        self.clear_query();
        self.step.set(Step::Themes);
        self.rebuild();
    }

    fn clear_query(&self) {
        self.query.replace(String::new());
        self.g().set_query(SharedString::new());
    }

    /// Enter: on from a theme with wallpapers to pick, otherwise apply.
    fn advance(&self) {
        if self.step.get() == Step::Themes && self.picking_wallpapers() {
            self.choose_wallpaper();
        } else {
            self.apply();
        }
    }

    /// Escape: clears the filter, then steps back, then closes.
    fn retreat(&self) {
        if !self.query.borrow().is_empty() || !self.g().get_query().is_empty() {
            self.clear_query();
            self.refilter();
        } else if self.step.get() == Step::Wallpapers && self.from_themes.get() {
            self.back_to_themes();
        } else {
            self.close();
        }
    }

    /// The filter changed: the selection, once it leaves it out, moves to the first left.
    fn refilter(&self) {
        let at_wallpapers = self.step.get() == Step::Wallpapers;
        self.rebuild();
        if at_wallpapers {
            let (_, wallpapers) = self.wallpapers();
            if let Some(first) = wallpapers.first()
                && !wallpapers.iter().any(|w| Some(&w.0) == self.wallpaper.borrow().as_ref())
            {
                self.wallpaper.replace(Some(first.0.clone()));
                self.moved(false);
            }
        } else {
            let themes = self.themes();
            if let Some(first) = themes.first()
                && !themes.iter().any(|t| t.id == *self.selected.borrow())
            {
                self.select(&first.id.clone());
                self.moved(false);
            }
        }
    }

    /// Another theme at random, and one of its wallpapers; at the wallpapers, another of those.
    fn surprise(&self) {
        let library = Library::scan();
        let selected = self.selected.borrow().clone();
        if self.step.get() == Step::Wallpapers {
            let (_, wallpapers) = self.wallpapers();
            let pool: Vec<&PathBuf> = wallpapers.iter().map(|w| &w.0).filter(|p| Some(*p) != self.wallpaper.borrow().as_ref()).collect();
            if pool.is_empty() {
                return;
            }
            let pick = pool[((fx::random() * pool.len() as f64) as usize).min(pool.len() - 1)].clone();
            self.wallpaper.replace(Some(pick));
            self.moved(false);
            return;
        }
        let themes = self.themes();
        let pool: Vec<&library::Theme> = themes.iter().filter(|t| t.id != selected).collect();
        if pool.is_empty() {
            return;
        }
        let id = pool[((fx::random() * pool.len() as f64) as usize).min(pool.len() - 1)].id.clone();
        self.select(&id);
        if themes::draws_wallpaper()
            && let Some(path) = library.random_wallpaper(&id, None)
        {
            self.wallpaper.replace(Some(path));
        }
        self.moved(false);
    }

    /// Applies the selection as the gallery closes, once what still waits to show behind has.
    fn apply(&self) {
        let selected = self.selected.borrow().clone();
        if !self.library.borrow().has(&selected) || (self.step.get() == Step::Themes && self.themes().iter().all(|t| t.id != selected)) {
            return;
        }
        if !self.applied() {
            self.show_selection();
            self.pending.replace(Some((selected, self.wallpaper.borrow().clone())));
        }
        self.close();
    }

    /// The interface fades; without anything to apply, the wallpaper behind goes with it and
    /// the shell takes its own colors back at once.
    fn close(&self) {
        self.settle.stop();
        if self.phase.get() == Phase::Opening {
            self.phase.set(Phase::Waiting);
            self.finish();
            return;
        }
        self.phase.set(Phase::Chrome);
        let g = self.g();
        g.set_open(false);
        if self.pending.borrow().is_none() {
            g.set_backdrop_shown(false);
            themes::wear_palette(&themes::active().palette);
            themes::controls::preview(None);
        }
        // Click-through while it fades.
        if let Some(adapter) = platform::adapter_of(self.window.window()) {
            adapter.update_spec(|s| {
                s.keyboard = KeyboardInteractivity::None;
                s.input = false;
            });
        }
        self.fade.start(slint::TimerMode::SingleShot, Duration::from_millis(200), || {
            if let Some(p) = part() {
                p.phase.set(Phase::Waiting);
                p.leave();
            }
        });
    }

    /// Moves closing on as far as it can: once the interface is gone and the wallpaper behind
    /// has finished coming in, applies the pick in place; once the desktop shows it, lets the
    /// wallpaper behind go; then unmaps.
    fn leave(&self) {
        if self.phase.get() != Phase::Waiting {
            return;
        }
        if self.pending.borrow().is_some() {
            if self.busy() {
                return;
            }
            let output = self.output.borrow().clone();
            // The desktop under it takes it at once; the wallpaper behind goes once it shows.
            if self.apply_pending(Some(&output)) && themes::draws_wallpaper() {
                self.applying.set(true);
                self.wait.start(slint::TimerMode::SingleShot, DESKTOP_WAIT, || {
                    if let Some(p) = part() {
                        p.applying.set(false);
                        p.leave();
                    }
                });
            }
        }
        if self.applying.get() {
            return;
        }
        if self.g().get_backdrop_shown() {
            self.g().set_backdrop_shown(false);
            self.phase.set(Phase::Backdrop);
            self.fade.start(slint::TimerMode::SingleShot, Duration::from_millis(200), || {
                if let Some(p) = part() {
                    p.finish();
                }
            });
            return;
        }
        self.finish();
    }

    /// Sets the theme and wallpaper picked, the screen `placed` taking it at once.
    fn apply_pending(&self, placed: Option<&str>) -> bool {
        let Some((id, wallpaper)) = self.pending.take() else { return false };
        let shown = Shown { instant: false, placed };
        match wallpaper.filter(|_| themes::draws_wallpaper()) {
            Some(path) => themes::set_wallpaper(&path, shown).or_else(|_| themes::set_theme(&id, shown)),
            None => themes::set_theme(&id, shown),
        }
        .is_ok()
    }

    /// Unmapped: it lets go of its pictures, its rows, and the previewed colors.
    fn finish(&self) {
        self.phase.set(Phase::Closed);
        self.settle.stop();
        self.face_swap.stop();
        self.wait.stop();
        let _ = self.window.hide();
        // The fx host keeps a window's pictures until it next attaches one: their textures go now.
        if let Some(b) = &self.backdrop {
            let mut b = b.borrow_mut();
            b.release();
            b.effect.current = None;
            b.effect.transition = None;
        }
        if let Some(f) = &self.face {
            let mut f = f.borrow_mut();
            f.release();
            f.effect = None;
        }
        themes::wear_palette(&themes::active().palette);
        themes::controls::preview(None);
        // The window goes once out of its own callbacks, with what its renderer holds.
        slint::Timer::single_shot(Duration::ZERO, || {
            if part().is_some_and(|p| p.phase.get() == Phase::Closed) {
                drop(PART.with(|p| p.take()));
                themes::tidy();
            }
        });
    }
}

fn set_colors(model: &VecModel<slint::Color>, colors: Vec<slint::Color>) {
    if model.row_count() != colors.len() {
        model.set_vec(colors);
        return;
    }
    for (i, c) in colors.into_iter().enumerate() {
        if model.row_data(i) != Some(c) {
            model.set_row_data(i, c);
        }
    }
}

/// A card in a palette's colors.
fn card(title: &str, p: &palette::Palette, picture: Image, in_use: bool) -> GalleryCard {
    let (accent, text, crust) = (p.get("accent"), p.get("text"), p.get("crust"));
    GalleryCard {
        title: title.into(),
        picture,
        crust,
        accent,
        text,
        on_accent: palette::readable_on(accent, text, crust),
        swatches: ModelRc::from(Rc::new(VecModel::from(["accent", "red", "yellow", "green", "blue", "pink"].iter().map(|k| p.get(k)).collect::<Vec<_>>()))),
        in_use,
    }
}
