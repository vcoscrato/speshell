//! Full-screen theme and wallpaper gallery on the focused monitor.
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::core::{settings, windows};
use crate::platform::{self, LayerSpec, gl};
use crate::themes::fx::{
    self, Effect, Frame, Texture, gpu,
    host::{HostHandle, redraw_visible},
    item::ShaderItem,
};
use crate::themes::library::Library;
use crate::themes::wallpaper::{Fade, Source};
use crate::themes::{self, palette};
use crate::{GalleryCard, ThemeGalleryWindow};

const SETTLE: Duration = Duration::from_millis(280);
const NOTCH: f32 = 60.0;
const MAX_THUMB_WORKERS: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Step {
    #[default]
    Themes,
    Wallpapers,
}

#[derive(Clone, Copy, PartialEq)]
enum Arrival {
    Placed,
    Theme,
    Fade,
}

struct Backdrop {
    current: Option<Rc<Texture>>,
    base: ShaderItem,
    transition: Option<Box<dyn Effect>>,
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
            self.base.set_rect(0.0, 0.0, frame.size.0, frame.size.1).set_texture("source", current, false);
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

type Preview = (fx::Theme, fx::palette::Palette);

/// One entry in the currently visible dock (either a theme or a wallpaper of the chosen theme).
struct Entry {
    theme_id: String,
    wallpaper: Option<PathBuf>,
    title: String,
    source: Source,
    palette: palette::Palette,
    in_use: bool,
}

#[derive(Default)]
struct State {
    open: bool,
    output: String,
    library: Library,
    step: Step,
    from_themes: bool,
    selected: String,
    wallpaper: Option<PathBuf>,
    query: String,
    last_move: Option<Instant>,
    wheel: f32,
    shown: Option<(String, Source)>,
    asked: u64,
    opened: u64,
    thumbs: Vec<(Source, Image)>,
    thumb_queue: VecDeque<(Source, u32, u32)>,
    thumb_active: usize,
    card_sources: Vec<Source>,
    face_theme: Option<Preview>,
}

struct Part {
    window: ThemeGalleryWindow,
    state: RefCell<State>,
    cards: Rc<VecModel<GalleryCard>>,
    hues: Rc<VecModel<slint::Color>>,
    ramp: Rc<VecModel<slint::Color>>,
    backdrop: Option<Rc<RefCell<fx::Picture<Backdrop>>>>,
    face: Option<Rc<RefCell<fx::host::ClockFace>>>,
    _handles: Vec<HostHandle>,
    settle: slint::Timer,
    face_swap: slint::Timer,
}

impl Drop for Part {
    fn drop(&mut self) {
        let _ = self.window.hide();
        windows::remove(self.window.window());
        platform::release(self.window.window());
    }
}

thread_local! {
    static PART: RefCell<Option<Rc<Part>>> = const { RefCell::new(None) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
}

fn part() -> Option<Rc<Part>> {
    PART.with(|p| p.borrow().clone())
}
fn open_part() -> Option<Rc<Part>> {
    part().filter(|p| p.state.borrow().open)
}

pub fn open(step: Step) -> String {
    open_at(step, None)
}

pub(crate) fn open_at(step: Step, theme: Option<&str>) -> String {
    let part = open_part().unwrap_or_else(|| {
        drop(PART.with(|p| p.take()));
        make()
    });
    part.start(step, theme);
    String::new()
}

pub fn close() {
    if let Some(p) = open_part() {
        p.close();
    }
}

pub fn toggle(step: Step) -> String {
    if open_part().is_some() {
        close();
        String::new()
    } else {
        open(step)
    }
}

fn image_of(pixels: Vec<u8>, w: u32, h: u32) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&pixels, w, h))
}

fn card_px(output: &str) -> (u32, u32) {
    let (w, h) = platform::screen_size(Some(output));
    let scale = platform::scale_of(output);
    let panel = (340.0 * settings::get().appearance.text_scale.max(1.0)).round();
    let margin = 24f64.max(w.min(h) as f64 * 0.05).round();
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
    let mut handles = Vec::new();
    let draws = themes::effects_can_draw();
    let backdrop = draws.then(|| {
        let (shows, fits) = (window.as_weak(), window.as_weak());
        let picture = Rc::new(RefCell::new(
            fx::Picture::new(Backdrop { current: None, base: ShaderItem::new("copy.frag").blending(false), transition: None }, move |img| {
                if let Some(w) = shows.upgrade() {
                    w.global::<crate::Gallery>().set_backdrop(img);
                }
            })
            .opaque(),
        ));
        handles.push(fx::host::attach(
            window.window(),
            picture.clone(),
            move |p| {
                if let Some(w) = fits.upgrade() {
                    let scale = w.window().scale_factor();
                    let size = w.window().size().to_logical(scale);
                    p.fit(size.width, size.height, scale);
                }
            },
            |_| {},
            redraw_visible(window.as_weak()),
        ));
        picture
    });
    let face = draws.then(|| {
        let (picture, handle) = fx::host::attach_clock_face(
            &window,
            |w, img| w.global::<crate::Gallery>().set_face(img),
            |w| {
                let (t, p) = part()?.state.borrow().face_theme?;
                Some((t, p, w.global::<crate::Gallery>().get_face_size(), true))
            },
            |_| true,
        );
        handles.push(handle);
        picture
    });
    let made = Rc::new(Part {
        window,
        state: RefCell::default(),
        cards: Rc::new(VecModel::default()),
        hues: Rc::new(VecModel::default()),
        ramp: Rc::new(VecModel::default()),
        backdrop,
        face,
        _handles: handles,
        settle: slint::Timer::default(),
        face_swap: slint::Timer::default(),
    });
    let g = made.window.global::<crate::Gallery>();
    let with = |f: fn(&Part)| {
        move || {
            if let Some(p) = open_part() {
                f(&p);
            }
        }
    };
    crate::slint_set!(g,
        set_cards => ModelRc::from(made.cards.clone()), set_hues => ModelRc::from(made.hues.clone()), set_ramp => ModelRc::from(made.ramp.clone()),
        on_move => |delta, repeated| { if let Some(p) = open_part() { p.step_by(delta, repeated); } },
        on_wheel => |dx, dy| {
            let Some(p) = open_part() else { return };
            let mut steps = 0i32;
            {
                let mut s = p.state.borrow_mut();
                s.wheel += if dx != 0.0 { dx } else { dy };
                while s.wheel.abs() >= NOTCH {
                    let sign = s.wheel.signum() as i32;
                    s.wheel -= sign as f32 * NOTCH;
                    steps -= sign;
                }
            }
            for _ in 0..steps.abs() { p.step_by(steps.signum(), false); }
        },
        on_pick => |i| { if let Some(p) = open_part() { p.pick(i as usize); } },
        on_confirm => |_| { if let Some(p) = open_part() { if p.state.borrow().step == Step::Wallpapers { p.apply() } else { p.advance() } } },
        on_advance => with(Part::advance), on_retreat => with(Part::retreat), on_back => with(Part::back_to_themes),
        on_surprise => with(Part::surprise), on_close => with(Part::close),
        on_filtered => |text| { if let Some(p) = open_part() { p.state.borrow_mut().query = text.trim().to_lowercase(); p.refilter(); } },
    );
    if !WATCHING.replace(true) {
        themes::on_worn(|| {
            if let Some(p) = open_part() {
                p.rebuild();
            }
        });
        platform::on_closed(|closed| {
            if let Some(p) = open_part().filter(|p| std::ptr::eq(p.window.window(), closed)) {
                p.close();
            }
        });
    }
    PART.with(|p| p.replace(Some(made.clone())));
    made
}

impl Part {
    fn g(&self) -> crate::Gallery<'_> {
        self.window.global::<crate::Gallery>()
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.borrow_mut())
    }

    fn source(s: &State, id: &str, path: Option<&PathBuf>) -> Source {
        path.map_or_else(|| Source::default_for(&s.library.theme(id).palette), |p| Source::File(p.clone()))
    }

    fn preview_effects(s: &State) -> Option<Preview> {
        let theme = s.library.theme(&s.selected);
        theme.fx().filter(|_| themes::effects_can_draw()).map(|fx| (fx, (&theme.palette).into()))
    }

    fn select_theme(s: &mut State, id: &str) {
        s.selected = id.to_string();
        s.wallpaper = s.library.wallpaper_for(id, &themes::saved());
    }

    fn select_entry(s: &mut State, entry: &Entry) {
        if s.step == Step::Wallpapers {
            s.wallpaper = entry.wallpaper.clone();
        } else {
            Self::select_theme(s, &entry.theme_id);
        }
    }

    /// The filtered dock entries and total unfiltered count for the active step.
    fn entries(s: &State) -> (Vec<Entry>, usize) {
        let saved = themes::saved();
        if s.step == Step::Wallpapers {
            let palette = s.library.theme(&s.selected).palette.clone();
            let all: Vec<_> = s.library.wallpapers_of(&s.selected).collect();
            let list = all
                .iter()
                .filter(|w| w.title.to_lowercase().contains(&s.query))
                .map(|w| Entry {
                    theme_id: s.selected.clone(),
                    wallpaper: Some(w.path.clone()),
                    title: w.title.clone(),
                    source: Source::File(w.path.clone()),
                    palette: palette.clone(),
                    in_use: s.selected == saved.theme && w.path.as_os_str() == saved.wallpaper.as_str(),
                })
                .collect();
            (list, all.len())
        } else {
            let list = s
                .library
                .themes
                .iter()
                .filter(|t| s.query.is_empty() || t.name.to_lowercase().contains(&s.query) || t.id.contains(&s.query) || t.effects.contains(&s.query))
                .map(|t| {
                    let wp = s.library.wallpaper_for(&t.id, &saved);
                    Entry {
                        theme_id: t.id.clone(),
                        source: Self::source(s, &t.id, wp.as_ref()),
                        wallpaper: wp,
                        title: t.name.clone(),
                        palette: t.palette.clone(),
                        in_use: t.id == saved.theme,
                    }
                })
                .collect();
            (list, s.library.themes.len())
        }
    }

    fn selected_in(s: &State, list: &[Entry]) -> Option<usize> {
        if s.step == Step::Wallpapers { list.iter().position(|e| e.wallpaper == s.wallpaper) } else { list.iter().position(|e| e.theme_id == s.selected) }
    }

    fn applied(s: &State) -> bool {
        let saved = themes::saved();
        let wp = s.wallpaper.as_ref().map(|w| w.to_string_lossy().into_owned()).unwrap_or_default();
        !themes::is_asking() && s.selected == saved.theme && (!themes::draws_wallpaper() || wp == saved.wallpaper)
    }

    fn start(&self, step: Step, theme: Option<&str>) {
        crate::launcher::close();
        crate::bar::panels::close();
        self.settle.stop();
        self.face_swap.stop();
        self.g().set_query(SharedString::new());
        let (reopening, face, initial_source) = self.with(|s| {
            let reopening = std::mem::replace(&mut s.open, true);
            (s.from_themes, s.step) = (false, step);
            s.query.clear();
            if !reopening {
                let output = crate::tools::focused_output();
                s.output = output.clone();
                platform::update_spec(self.window.window(), |spec| spec.output = Some(output));
                (s.library, s.thumb_active, s.opened) = (Library::scan(), 0, s.opened + 1);
                s.thumbs.clear();
                s.thumb_queue.clear();
            }
            let saved = themes::saved();
            let initial = theme.filter(|id| s.library.has(id)).unwrap_or(&saved.theme);
            Self::select_theme(s, initial);
            if initial == saved.theme
                && let Some(own) = s.library.own(&saved.theme, &saved.wallpaper)
            {
                s.wallpaper = Some(own);
            }
            let face = Self::preview_effects(s);
            s.face_theme = face;
            (reopening, face, (!reopening).then(|| Self::source(s, &s.selected, s.wallpaper.as_ref())))
        });
        themes::controls::preview(Some(face));
        self.g().set_face_shown(true);
        self.rebuild();
        if let Some(source) = initial_source {
            self.show_backdrop(source, Arrival::Placed);
            let _ = self.window.show();
            self.window.invoke_focus_filter();
        } else if reopening {
            self.show_selection();
        }
    }

    fn rebuild(&self) {
        let cards: Vec<_> = self.with(|s| {
            let ((cw, ch), (list, _)) = (card_px(&s.output), Self::entries(s));
            s.card_sources = list.iter().map(|e| e.source.clone()).collect();
            list.iter().map(|e| card(&e.title, &e.palette, Self::request_thumb(s, &e.source, cw, ch), e.in_use)).collect()
        });
        self.cards.set_vec(cards);
        self.drain_thumbs();
        self.publish();
    }

    fn request_thumb(s: &mut State, source: &Source, w: u32, h: u32) -> Image {
        if let Some((_, image)) = s.thumbs.iter().find(|t| t.0 == *source) {
            return image.clone();
        }
        s.thumbs.push((source.clone(), Image::default()));
        s.thumb_queue.push_back((source.clone(), w, h));
        Image::default()
    }

    fn drain_thumbs(&self) {
        while let Some(((source, w, h), opened)) = self.with(|s| {
            (s.open && s.thumb_active < MAX_THUMB_WORKERS)
                .then(|| {
                    s.thumb_queue.pop_front().map(|job| {
                        s.thumb_active += 1;
                        (job, s.opened)
                    })
                })
                .flatten()
        }) {
            std::thread::spawn(move || {
                let pixels = source.pixels(w, h);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(part) = part() else { return };
                    let matching = part.with(|s| {
                        if s.opened != opened {
                            return None;
                        }
                        s.thumb_active = s.thumb_active.saturating_sub(1);
                        if !s.open {
                            return None;
                        }
                        pixels.map(|px| {
                            let image = image_of(px, w, h);
                            if let Some(e) = s.thumbs.iter_mut().find(|t| t.0 == source) {
                                e.1 = image.clone();
                            }
                            let indices: Vec<usize> = s.card_sources.iter().enumerate().filter(|(_, src)| **src == source).map(|(i, _)| i).collect();
                            (image, indices)
                        })
                    });
                    if let Some((image, indices)) = matching {
                        for i in indices {
                            if let Some(mut c) = part.cards.row_data(i) {
                                c.picture = image.clone();
                                part.cards.set_row_data(i, c);
                            }
                        }
                    }
                    part.drain_thumbs();
                });
            });
        }
    }

    fn publish(&self) {
        let g = self.g();
        let s = self.state.borrow();
        let (at_wp, (list, total)) = (s.step == Step::Wallpapers, Self::entries(&s));
        let (index, theme) = (Self::selected_in(&s, &list), s.library.theme(&s.selected).clone());
        let wp_count = s.library.wallpapers_of(&s.selected).count();
        let wp_title = s.library.wallpapers_of(&s.selected).find(|w| Some(&w.path) == s.wallpaper.as_ref()).map(|w| w.title.clone());
        let (active, applied) = (!themes::is_asking() && s.selected == themes::saved().theme, Self::applied(&s));
        let (onward, in_use) = (!at_wp && themes::draws_wallpaper() && wp_count > 1, if at_wp { applied } else { active });

        let count = match (at_wp, s.query.is_empty()) {
            (true, true) => format!("{total} in {}", theme.name),
            (false, true) => format!("{total} installed"),
            _ => format!("{} of {total}", list.len()),
        };
        let place = index.map_or(String::new(), |i| {
            format!("{} {} of {}{}", if at_wp { "Wallpaper" } else { "Theme" }, i + 1, list.len(), if in_use { "  ·  In use" } else { "" })
        });
        let has_sel = index.is_some() || at_wp;
        let (name, desc) = match (has_sel, at_wp) {
            (false, _) => ("", ""),
            (true, true) => (wp_title.as_deref().unwrap_or(""), theme.name.as_str()),
            (true, false) => (theme.name.as_str(), theme.description.as_str()),
        };
        let mut details = Vec::new();
        if !at_wp && has_sel {
            if theme.fx().is_none() {
                details.push("No effects".into());
            } else if theme.effects != theme.id {
                let mut ch = theme.effects.chars();
                details.push(format!("{} effects", ch.next().map(|c| c.to_uppercase().chain(ch).collect::<String>()).unwrap_or_default()));
            }
            details.extend(wp_title.clone());
            if wp_count > 1 {
                details.push(format!("{wp_count} wallpapers"));
            }
        }
        let primary = match (onward, applied, active) {
            (true, ..) => "Choose wallpaper",
            (_, true, _) => "In use",
            (_, _, true) => "Apply wallpaper",
            _ => "Apply theme",
        };
        let empty = match (list.is_empty(), s.query.is_empty(), at_wp) {
            (false, ..) => String::new(),
            (true, true, true) => "No wallpapers".into(),
            (true, true, false) => "No themes".into(),
            (true, false, _) => format!("{} matches “{}”", if at_wp { "No wallpaper" } else { "No theme" }, g.get_query().trim()),
        };
        crate::slint_set!(g,
            set_at_wallpapers => at_wp, set_from_themes => s.from_themes, set_selected => index.map_or(-1, |i| i as i32),
            set_count => count.into(), set_place => place.into(), set_in_use => in_use, set_name => name.into(),
            set_description => desc.into(), set_details => details.join("  ·  ").into(), set_onward => onward,
            set_primary => primary.into(), set_primary_done => applied && !onward, set_can_surprise => list.len() > 1,
            set_empty => empty.into(), set_has_face => s.face_theme.is_some(),
        );
        let colors = |keys: &[&str]| keys.iter().map(|k| theme.palette.get(k)).collect::<Vec<_>>();
        crate::components::sync_rows(&self.hues, colors(&["accent", "red", "peach", "yellow", "green", "teal", "sky", "blue", "pink", "rosewater"]));
        crate::components::sync_rows(&self.ramp, colors(&["crust", "mantle", "base", "surface0", "surface1", "surface2", "overlay0", "subtext0", "text"]));
        let open = s.open;
        drop(s);
        if open {
            themes::wear_palette(&theme.palette);
        }
    }

    fn pick(&self, i: usize) {
        if self.with(|s| Self::entries(s).0.get(i).inspect(|e| Self::select_entry(s, e)).is_some()) {
            self.moved(false);
        }
    }

    fn step_by(&self, delta: i32, repeated: bool) {
        let ok = self.with(|s| {
            let list = Self::entries(s).0;
            if list.is_empty() {
                return false;
            }
            let at = Self::selected_in(s, &list).unwrap_or(0) as i32;
            Self::select_entry(s, &list[(at + delta).rem_euclid(list.len() as i32) as usize]);
            true
        });
        if ok {
            self.moved(repeated);
        }
    }

    fn moved(&self, repeated: bool) {
        self.face_swap.stop();
        let (quick, face_diff) = self.with(|s| {
            let now = Instant::now();
            let quick = repeated || s.last_move.replace(now).is_some_and(|t| now - t < SETTLE);
            (quick, Self::preview_effects(s) != s.face_theme)
        });
        self.publish();
        if quick {
            self.settle.start(slint::TimerMode::SingleShot, SETTLE, || {
                if let Some(p) = open_part() {
                    p.show_selection();
                }
            });
            if face_diff {
                self.g().set_face_shown(false);
            }
        } else {
            self.show_selection();
        }
    }

    fn show_selection(&self) {
        self.settle.stop();
        let (backdrop_job, swap_face) = self.with(|s| {
            let source = Self::source(s, &s.selected, s.wallpaper.as_ref());
            let theme_changed = s.shown.as_ref().is_none_or(|sh| sh.0 != s.selected);
            let arrival = if s.step == Step::Themes && theme_changed { Arrival::Theme } else { Arrival::Fade };
            let face = Self::preview_effects(s);
            (s.shown.as_ref().is_none_or(|sh| sh.1 != source).then_some((source, arrival)), (face != s.face_theme).then_some(face))
        });
        if let Some((source, arrival)) = backdrop_job {
            self.show_backdrop(source, arrival);
        }
        if let Some(face) = swap_face {
            self.g().set_face_shown(false);
            self.face_swap.start(slint::TimerMode::SingleShot, Duration::from_millis(100), move || {
                if let Some(p) = open_part() {
                    p.state.borrow_mut().face_theme = face;
                    themes::controls::preview(Some(face));
                    crate::slint_set!(p.g(), set_has_face => face.is_some(), set_face_shown => true);
                }
            });
        } else {
            self.g().set_face_shown(true);
        }
    }

    fn show_backdrop(&self, source: Source, arrival: Arrival) {
        let (effects, output, asked) = self.with(|s| {
            s.shown = Some((s.selected.clone(), source.clone()));
            s.asked += 1;
            ((arrival == Arrival::Theme).then(|| Self::preview_effects(s)).flatten(), s.output.clone(), s.asked)
        });
        let ((w, h), scale) = (platform::screen_size(Some(&output)), platform::scale_of(&output));
        let (pw, ph) = ((w as f64 * scale).round().max(1.0) as u32, (h as f64 * scale).round().max(1.0) as u32);
        std::thread::spawn(move || {
            let pixels = source.pixels(pw, ph);
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(part) = open_part().filter(|p| p.state.borrow().asked == asked)
                    && let Some(pixels) = pixels
                {
                    part.place_backdrop(pixels, (pw, ph), (w as f32, h as f32), arrival, effects);
                }
            });
        });
    }

    fn place_backdrop(&self, pixels: Vec<u8>, (pw, ph): (u32, u32), size: (f32, f32), arrival: Arrival, effects: Option<Preview>) {
        let Some(backdrop) = &self.backdrop else {
            return self.g().set_backdrop(image_of(pixels, pw, ph));
        };
        gl::make_current();
        let gpu = gpu();
        let incoming = Rc::new(gpu.texture_rgba(&pixels, pw, ph));
        drop(pixels);
        let mut p = backdrop.borrow_mut();
        let speed = settings::get().appearance.wallpaper_transition_speed as f32;
        let outgoing = (arrival != Arrival::Placed && speed > 0.0 && fx::host::frame_rate().is_some()).then(|| p.snapshot()).flatten();
        let clock = fx::clock::EffectClock::new(fx::host::frame_rate().unwrap_or(0), speed);
        p.effect.transition = outgoing.map(|outgoing| -> Box<dyn Effect> {
            match effects {
                Some((theme, palette)) => {
                    gpu.prewarm_theme(theme.id());
                    theme.wallpaper_transition(&palette, size.0, size.1, outgoing, &incoming, clock)
                }
                None => Box::new(Fade::new(outgoing, clock)),
            }
        });
        p.effect.current = Some(incoming);
        drop(p);
        self.window.window().request_redraw();
    }

    fn set_step(&self, step: Step, from_themes: Option<bool>) {
        let ok = self.with(|s| {
            if step == Step::Wallpapers && Self::selected_in(s, &Self::entries(s).0).is_none() {
                return false;
            }
            s.query.clear();
            if let Some(ft) = from_themes {
                s.from_themes = ft;
            }
            s.step = step;
            true
        });
        if ok {
            self.g().set_query(SharedString::new());
            self.rebuild();
        }
    }

    fn back_to_themes(&self) {
        self.set_step(Step::Themes, None);
    }

    fn advance(&self) {
        if self.with(|s| s.step == Step::Themes && themes::draws_wallpaper() && s.library.wallpapers_of(&s.selected).count() > 1) {
            self.set_step(Step::Wallpapers, Some(true));
        } else {
            self.apply();
        }
    }

    fn retreat(&self) {
        let (has_query, can_back) = self.with(|s| (!s.query.is_empty() || !self.g().get_query().is_empty(), s.step == Step::Wallpapers && s.from_themes));
        if has_query {
            self.state.borrow_mut().query.clear();
            self.g().set_query(SharedString::new());
            self.refilter();
        } else if can_back {
            self.back_to_themes();
        } else {
            self.close();
        }
    }

    fn refilter(&self) {
        self.rebuild();
        if self.with(|s| {
            let list = Self::entries(s).0;
            (Self::selected_in(s, &list).is_none()).then(|| list.first().inspect(|e| Self::select_entry(s, e))).flatten().is_some()
        }) {
            self.moved(false);
        }
    }

    fn surprise(&self) {
        let changed = self.with(|s| {
            let list = Self::entries(s).0;
            let cur = Self::selected_in(s, &list);
            let pool: Vec<_> = list.iter().enumerate().filter(|(i, _)| Some(*i) != cur).map(|(_, e)| e).collect();
            let Some(&pick) = pool.get(((fx::random() * pool.len() as f64) as usize).min(pool.len().saturating_sub(1))) else { return false };
            Self::select_entry(s, pick);
            if s.step == Step::Themes
                && themes::draws_wallpaper()
                && let Some(path) = s.library.random_wallpaper(&pick.theme_id, None)
            {
                s.wallpaper = Some(path);
            }
            true
        });
        if changed {
            self.moved(false);
        }
    }

    fn apply(&self) {
        let Some(pick) = self.with(|s| {
            if !s.library.has(&s.selected) || (s.step == Step::Themes && Self::selected_in(s, &Self::entries(s).0).is_none()) {
                return None;
            }
            Some((!Self::applied(s)).then(|| (s.selected.clone(), s.wallpaper.clone())))
        }) else {
            return;
        };
        self.close();
        if let Some((id, wallpaper)) = pick {
            let _ = match wallpaper.filter(|_| themes::draws_wallpaper()) {
                Some(path) => themes::set_wallpaper(&path, false).or_else(|_| themes::set_theme(&id, false)),
                None => themes::set_theme(&id, false),
            };
        }
    }

    fn close(&self) {
        if !self.with(|s| {
            if !std::mem::replace(&mut s.open, false) {
                return false;
            }
            s.thumb_queue.clear();
            true
        }) {
            return;
        }
        self.settle.stop();
        self.face_swap.stop();
        let _ = self.window.hide();
        if let Some(b) = &self.backdrop {
            let mut b = b.borrow_mut();
            (b.effect.current, b.effect.transition) = (None, None);
            b.release();
        }
        if let Some(f) = &self.face {
            let mut f = f.borrow_mut();
            f.effect = None;
            f.release();
        }
        themes::wear_palette(&themes::active().palette);
        themes::controls::preview(None);
        slint::Timer::single_shot(Duration::ZERO, || {
            if part().is_some_and(|p| !p.state.borrow().open) {
                drop(PART.with(|p| p.take()));
                themes::tidy();
            }
        });
    }
}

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
