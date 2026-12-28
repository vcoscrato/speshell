//! Apply the selected theme to every window, the wallpaper and the app palette.
//! Each theme remembers its last wallpaper in theme.json. Both `msg theme NAME`
//! and SPESHELL_FX allow a temporary preview without updating that selection.
//! A theme with a light version wears it from sunrise to sunset, unless [Appearance] mode
//! or a switch by hand says otherwise.
pub mod controls;
mod daylight;
pub mod fx;
pub mod library;
pub mod palette;
mod skies;
pub mod wallpaper;

use slint::Image;
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use crate::core::{Listeners, ipc::Command, launch, paths, settings, watch, windows};
use crate::platform::{self, gl};
use daylight::Sun;
use library::{Held, Library, Saved, Version};
use wallpaper::Source;

mod air;
mod christmas;
mod cosmos;
mod earth;
mod fire;
mod overnight;
mod relampago;
mod sugar;
mod water;

fx::theme::themes! {
    Air => air, light "cloud-sea" (820, 30, 1000), dark "lantern-night" (100, 60, 900);
    Christmas => christmas, light "snow-day" (640, 30, 1020), dark "fir-village" (640, 30, 1020);
    Cosmos => cosmos, "black-hole" (300, 40, 1300);
    Earth => earth, light "jade-valley" (420, 110, 1000), dark "moonlit-fields" (640, 60, 940);
    Fire => fire, light "volcano-noon" (1180, 0, 740), dark "ember-dusk" (1000, 60, 900);
    Overnight => overnight, light "thirteen" (1085, 105, 810), dark "thirty" (1110, 5, 715);
    Relampago => relampago, "thunder-road" (1060, 0, 840);
    Sugar => sugar, light "macaron-rain" (560, 20, 1100), dark "macaron-night" (560, 20, 1100);
    Water => water, light "ice-harbor" (700, 250, 960), dark "polar-night" (420, 70, 1060);
}

/// A built-in theme's mark, and nothing for others.
pub(crate) fn emblem(id: &str) -> Image {
    thread_local! {
        static EMBLEMS: RefCell<Vec<Option<Image>>> = RefCell::new(vec![None; Theme::ALL.len()]);
    }
    let Some(index) = Theme::ALL.iter().position(|t| t.id() == id) else { return Image::default() };
    EMBLEMS.with_borrow_mut(|cache| cache[index].get_or_insert_with(|| Image::load_from_svg_data(Theme::ALL[index].emblem()).expect("built-in emblem")).clone())
}

pub struct Active {
    pub id: String,
    pub version: Version,
    /// Whether the theme has a version for the day and one for the night.
    pub has_light: bool,
    pub palette: palette::Palette,
    pub font: String,
    pub effects: Option<fx::Theme>,
    pub wallpaper: Option<PathBuf>,
}

impl Active {
    /// How its effects look; None without them.
    pub fn look(&self) -> Option<Look> {
        self.effects.map(|theme| Look { theme, palette: self.palette })
    }
}

#[derive(Default)]
struct Export {
    running: bool,
    queued: Option<(String, bool)>,
}

thread_local! {
    static ACTIVE: RefCell<Option<Rc<Active>>> = const { RefCell::new(None) };
    static GENERATION: Cell<u64> = const { Cell::new(0) };
    static ASKED: RefCell<Option<String>> = const { RefCell::new(None) };
    static SAVED: RefCell<Saved> = RefCell::new(Saved::default());
    static LISTENERS: Listeners = Listeners::new();
    static WORN: Listeners = Listeners::new();
    static DRAWN: Cell<bool> = const { Cell::new(false) };
    static PREWARM: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
    static REPORTED: RefCell<String> = const { RefCell::new(String::new()) };
    static EXPORT: RefCell<Export> = RefCell::default();
    static TURN: slint::Timer = slint::Timer::default();
    static MODE: Cell<settings::ThemeMode> = const { Cell::new(settings::ThemeMode::Auto) };
}

pub fn active() -> Rc<Active> {
    ACTIVE.with(|a| a.borrow().clone()).expect("themes::start")
}

/// Changes whenever `active` does, for what follows the theme every frame.
pub fn generation() -> u64 {
    GENERATION.get()
}

fn set_active(active: Active) {
    ACTIVE.set(Some(Rc::new(active)));
    GENERATION.set(GENERATION.get() + 1);
}

pub fn saved() -> Saved {
    SAVED.with(|s| s.borrow().clone())
}

pub fn is_asking() -> bool {
    ASKED.with(|a| a.borrow().is_some())
}

pub fn on_change(f: impl Fn() + 'static) {
    LISTENERS.with(|l| l.push(f));
}

pub fn on_worn(f: impl Fn() + 'static) {
    WORN.with(|l| l.push(f));
}

/// The color over the desktop behind the launcher and the dashboard, premultiplied.
pub fn backdrop() -> [f32; 4] {
    let c = palette::alpha(active().palette.crust, 0.30);
    let a = c.alpha() as f32 / 255.0;
    [c.red() as f32 / 255.0 * a, c.green() as f32 / 255.0 * a, c.blue() as f32 / 255.0 * a, a]
}

pub fn effects_can_draw() -> bool {
    gl::enabled() && gl::desktop()
}

pub fn draws_wallpaper() -> bool {
    settings::get().appearance.draw_wallpaper
}

const NO_WALLPAPER: &str = "error: Speshell doesn't draw the wallpaper: [Appearance] drawWallpaper is false";

fn is_past(time: i64) -> bool {
    chrono::Local::now().timestamp() >= time
}

/// The version to wear: the one in the settings, the one held by hand, or the day's.
fn wanted(saved: &Saved) -> Version {
    use settings::ThemeMode;
    match settings::get().appearance.mode {
        ThemeMode::Light => Version::Light,
        ThemeMode::Dark => Version::Dark,
        ThemeMode::Auto => match saved.held.filter(|h| !is_past(h.until)) {
            Some(held) => held.version,
            None if Sun::now().up => Version::Light,
            None => Version::Dark,
        },
    }
}

/// The version of a theme that shows if it is picked now.
pub fn version_of(theme: &library::Theme) -> Version {
    SAVED.with(|s| theme.wears(wanted(&s.borrow())))
}

/// Switches by hand: until the sun next rises or sets if the theme follows it, and for good if not.
fn hold(s: &mut Saved, version: Version) -> Result<(), String> {
    if settings::get().appearance.mode == settings::ThemeMode::Auto {
        let sun = Sun::now();
        let days = if sun.up { Version::Light } else { Version::Dark };
        s.held = (version != days).then_some(Held { version, until: sun.until });
        return Ok(());
    }
    settings::set_property("Appearance", "mode", version.name())
}

pub fn switch_to(version: Version) -> Result<(), String> {
    if !active().has_light {
        return Err(format!("{} has one version", Library::scan().theme(&active().id).name));
    }
    let mut s = saved();
    hold(&mut s, version)?;
    SAVED.set(s);
    follow_day();
    Ok(())
}

/// Changes with the sun from now on, or keeps the version it wears.
fn follow_the_sun(follow: bool) -> Result<(), String> {
    let mode = if follow { settings::ThemeMode::Auto.name() } else { active().version.name() };
    settings::set_property("Appearance", "mode", mode)?;
    SAVED.with(|s| s.borrow_mut().held = None);
    follow_day();
    Ok(())
}

/// Wears the version to wear now, and looks again when the sun next rises or sets.
pub fn follow_day() {
    follow_day_with(&Library::scan());
}

fn follow_day_with(library: &Library) {
    keep(library, reconcile(library, saved(), false));
    wear(library, false, false);
    publish_versions();
    let auto = settings::get().appearance.mode == settings::ThemeMode::Auto;
    TURN.with(|timer| {
        if !auto {
            return timer.stop();
        }
        let wait = (Sun::now().until - chrono::Local::now().timestamp()).clamp(1, 6 * 3600);
        timer.start(slint::TimerMode::SingleShot, Duration::from_secs(wait as u64), follow_day);
    });
}

/// What the Displays panel says of the versions.
fn publish_versions() {
    let a = active();
    let auto = settings::get().appearance.mode == settings::ThemeMode::Auto;
    let (available, light) = (a.has_light, a.version == Version::Light);
    // A version held by hand may be the one the sun's next turn brings, so this is when the other comes.
    let turn = Sun::next(!light).filter(|_| auto).and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|t| t.with_timezone(&chrono::Local));
    let next = match (turn, light) {
        (Some(at), true) => format!("Dark at {}", at.format("%H:%M")),
        (Some(at), false) => format!("Light at {}", at.format("%H:%M")),
        (None, true) => "Stays light".into(),
        (None, false) => "Stays dark".into(),
    };
    windows::publish("theme.versions", move |w| {
        crate::slint_set!(w.global::<crate::Versions>(),
            set_available => available, set_light => light, set_auto => auto, set_next => next.as_str().into(),
        );
    });
}

fn selection(library: &Library) -> (String, Option<PathBuf>, bool) {
    let saved = saved();
    let asked = ASKED.with(|a| a.borrow().clone()).or_else(|| std::env::var("SPESHELL_FX").ok().and_then(|n| fx::Theme::named(&n)).map(|t| t.id().to_string()));
    let path = |id: &str| library.wallpaper_for(id, version_of(library.theme(id)), &saved).map(|w| w.path.clone());
    match asked.filter(|id| library.has(id)) {
        Some(id) => (id.clone(), path(&id), false),
        None => (saved.theme.clone(), path(&saved.theme), true),
    }
}

fn reconcile(library: &Library, mut s: Saved, launch: bool) -> Saved {
    if !library.has(&s.theme) {
        s.theme = library::DEFAULT.into();
        s.wallpaper.clear();
    }
    s.held = s.held.filter(|h| !is_past(h.until));
    // One that theme.json names and nobody chose here, as after an edit of the file.
    if let Some(named) = library.own(&s.theme, &s.wallpaper).filter(|w| !s.chosen.values().any(|c| w.path.as_os_str() == c.as_str())) {
        s.remember(named);
    }
    if launch {
        use settings::Shuffle;
        let shuffle = settings::get().appearance.shuffle_at_launch;
        if matches!(shuffle, Shuffle::Theme | Shuffle::Both)
            && let Some(id) = library.random_theme(&s.theme)
        {
            s.theme = id;
        }
        if matches!(shuffle, Shuffle::Wallpaper | Shuffle::Both)
            && let Some(next) = library.random_wallpaper(&s.theme, library.theme(&s.theme).wears(wanted(&s)), Some(Path::new(&s.wallpaper)))
        {
            s.remember(next);
        }
    }
    s.wallpaper = shown(library, &s);
    s
}

/// The path of what the selected theme shows now, empty without a picture.
fn shown(library: &Library, s: &Saved) -> String {
    let version = library.theme(&s.theme).wears(wanted(s));
    library.wallpaper_for(&s.theme, version, s).map(|w| w.path.display().to_string()).unwrap_or_default()
}

fn keep(library: &Library, s: Saved) {
    SAVED.set(s.clone());
    let theme = library.theme(&s.theme);
    match library::save(&s, theme, version_of(theme)) {
        Ok(true) if s.wallpaper.is_empty() => eprintln!("speshell: theme.json: {}", s.theme),
        Ok(true) => eprintln!("speshell: theme.json: {} with {}", s.theme, s.wallpaper),
        Ok(false) => {}
        Err(e) => eprintln!("speshell: theme.json: {e}"),
    }
}

fn notify_switched() {
    LISTENERS.with(|l| l.notify());
    eprintln!("speshell: wearing {} {}", active().id, active().version.name());
    windows::redraw_all();
}

fn wear(library: &Library, instant: bool, again: bool) {
    let (id, wallpaper, selected) = selection(library);
    let theme = library.theme(&id);
    let version = version_of(theme);
    let worn = ACTIVE.with(|a| a.borrow().as_ref().map(|a| (a.id.clone(), a.version, a.wallpaper.clone())));
    if !again && worn.as_ref().is_some_and(|w| w.0 == id && w.1 == version && w.2 == wallpaper) {
        return;
    }
    let (palette, font, has_light) = (theme.palette(version), theme.font.clone(), theme.has_light());
    let effects = theme.fx().filter(|_| effects_can_draw());
    wear_palette(&palette, &font, instant);
    skies::wear(library, &id, version, &palette);
    let mark = emblem(&id);
    windows::publish("theme.emblem", move |w| w.global::<crate::Theme>().set_emblem(mark.clone()));
    let switched = worn.as_ref().is_some_and(|w| w.0 != id || w.1 != version) || again;
    let first = worn.is_none();
    set_active(Active { id, version, has_light, palette, font, effects, wallpaper });
    publish_versions();
    show_wallpaper(instant || first, again);
    if selected {
        export_palette();
        report(theme);
    }
    if switched {
        notify_switched();
    }
    WORN.with(|l| l.notify());
    prewarm();
}

/// How long the colors take to turn into another theme's.
const BLEND: Duration = Duration::from_millis(400);

thread_local! {
    /// The colors the windows have, and what turns them into the next.
    static SHOWN: Cell<Option<palette::Roles>> = const { Cell::new(None) };
    static BLENDING: slint::Timer = slint::Timer::default();
}

fn show_colors(roles: palette::Roles) {
    SHOWN.set(Some(roles));
    windows::publish("theme", move |w| palette::apply(&w.global::<crate::Theme>(), &roles));
}

/// Gives the windows a theme's colors, over `BLEND` when they show another's.
fn wear_palette(p: &palette::Palette, font: &str, instant: bool) {
    let font = slint::SharedString::from(font);
    windows::publish("theme.lettering", move |w| w.global::<crate::Theme>().set_lettering(font.clone()));
    let to = palette::roles(p);
    let from = SHOWN.get().filter(|_| !instant && fx::host::frame_rate().is_some());
    BLENDING.with(|timer| {
        let Some(from) = from.filter(|from| *from != to) else {
            timer.stop();
            return show_colors(to);
        };
        let since = Instant::now();
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(8), move || {
            let t = (since.elapsed().as_secs_f32() / BLEND.as_secs_f32()).min(1.0);
            show_colors(palette::blend(&from, &to, t * t * (3.0 - 2.0 * t)));
            if t >= 1.0 {
                BLENDING.with(slint::Timer::stop);
            }
        });
    });
}

fn select(library: &Library, s: Saved, instant: bool) {
    ASKED.set(None);
    keep(library, s);
    wear(library, instant, false);
}

pub fn set_theme(id: &str, instant: bool) -> Result<(), String> {
    let library = Library::scan();
    if !library.has(id) {
        return Err(format!("no theme {id} (see speshell theme list)"));
    }
    let mut s = saved();
    if s.theme != id || is_asking() {
        s.theme = id.to_string();
        s.wallpaper = shown(&library, &s);
        select(&library, s, instant);
    }
    Ok(())
}

/// Shows a wallpaper with its theme, in the version it is for.
pub fn set_wallpaper(path: &Path, instant: bool) -> Result<(), String> {
    if !draws_wallpaper() {
        return Err(NO_WALLPAPER["error: ".len()..].to_string());
    }
    let library = Library::scan();
    let outside =
        || format!("{} is not in a theme folder in {}", path.display(), library.dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(" or "));
    let id = library.theme_for(path).ok_or_else(outside)?;
    let own = library.own(&id, &path.to_string_lossy()).ok_or_else(|| format!("{} is not a picture of theme {id} (jpg, png, or webp)", path.display()))?;
    let mut s = saved();
    if let Some(version) = own.version.filter(|v| library.theme(&id).wears(*v) == *v && wanted(&s) != *v) {
        hold(&mut s, version)?;
    }
    if s.theme != id || Path::new(&s.wallpaper) != own.path || is_asking() {
        s.theme = id.clone();
        s.wallpaper = own.path.display().to_string();
        s.remember(own);
        select(&library, s, instant);
    }
    Ok(())
}

pub fn shuffle(id: &str) -> Result<(), String> {
    let library = Library::scan();
    let s = saved();
    let id = if id.is_empty() { s.theme.as_str() } else { id };
    let current = (id == s.theme).then(|| Path::new(&s.wallpaper));
    let next = library.random_wallpaper(id, version_of(library.theme(id)), current).ok_or("no other wallpaper to shuffle to")?;
    set_wallpaper(&next.path, false)
}

/// Wears a theme given whole (used by the greeter).
pub fn put_on(active: Active) {
    wear_palette(&active.palette, &active.font, true);
    let switched = ACTIVE.with(|a| a.borrow().is_some());
    set_active(active);
    if switched {
        notify_switched();
    }
}

pub fn ask(name: &str) -> String {
    let library = Library::scan();
    if !library.has(name) {
        return format!("error: no such theme; themes: {}", library.ids().join(", "));
    }
    ASKED.set(Some(name.to_string()));
    wear(&library, false, false);
    describe()
}

pub fn describe() -> String {
    let a = active();
    let effects = a.effects.map_or("no effects".to_string(), |e| format!("effects {}", e.id()));
    let wallpaper = a.wallpaper.as_ref().map_or("no wallpaper".to_string(), |w| format!("wallpaper {}", w.display()));
    let playing = match wallpaper::playing() {
        0 => String::new(),
        n => format!("; changing on {n} screen{}", if n == 1 { "" } else { "s" }),
    };
    format!("{} {} ({effects}; {wallpaper}{}{playing})", a.id, a.version.name(), if DRAWN.get() { "" } else { ", not drawn" })
}

fn theme_verb(args: &str) -> Option<String> {
    let (verb, rest) = args.split_once(' ').map_or((args, ""), |(v, r)| (v, r.trim()));
    let reply = |r: Result<(), String>| r.err().map_or(String::new(), |e| format!("error: {e}"));
    Some(match verb {
        "" => describe(),
        "get" => saved().theme,
        "list" => Library::scan().themes.iter().map(|t| format!("{}\t{}", t.id, t.name)).collect::<Vec<_>>().join("\n"),
        "set" if rest.is_empty() => return None,
        "set" => reply(set_theme(rest, false)),
        "shuffle" => reply(shuffle(rest)),
        "light" => reply(switch_to(Version::Light)),
        "dark" => reply(switch_to(Version::Dark)),
        "auto" => reply(follow_the_sun(true)),
        "rescan" => {
            rescan();
            String::new()
        }
        "open" | "close" | "toggle" => crate::launcher::picker(crate::LauncherScope::Themes, verb),
        name => ask(name),
    })
}

fn wallpaper_verb(args: &str) -> Option<String> {
    let (verb, rest) = args.split_once(' ').map_or((args, ""), |(v, r)| (v, r.trim()));
    Some(match verb {
        "" | "get" => saved().wallpaper,
        "set" if rest.is_empty() => return None,
        "set" if !draws_wallpaper() => NO_WALLPAPER.into(),
        "set" => set_wallpaper(Path::new(rest), false).err().map_or(String::new(), |e| format!("error: {e}")),
        "open" | "toggle" if !draws_wallpaper() => NO_WALLPAPER.into(),
        "open" | "toggle" => crate::launcher::picker(crate::LauncherScope::Wallpapers, verb),
        _ => return None,
    })
}

pub fn rescan() {
    let library = Library::scan();
    keep(&library, reconcile(&library, saved(), false));
    wear(&library, true, true);
}

fn drawn(answer: impl FnOnce() -> String) -> Option<String> {
    Some(if effects_can_draw() { answer() } else { "error: effects need the GL renderer".into() })
}

pub const THEME: Command =
    Command::new("theme", "[get | list | set ID | shuffle [ID] | light | dark | auto | rescan | open | close | toggle | NAME]", theme_verb)
        .public("get")
        .early();
pub const WALLPAPER: Command = Command::new("wallpaper", "[get | set PATH | open | toggle]", wallpaper_verb).public("").early();
pub const FX_SHADERS: Command = Command::new("fx-shaders", "", |_| drawn(fx::check::all_shaders)).early();
pub const GL: Command = Command::new("gl", "", |_| drawn(fx::check::renderer)).early();
pub const FX_CHECK: Command = Command::new("fx-check", "SCENE THEME key=value...", |args| drawn(|| fx::check::run(args))).early();

pub fn start() {
    let library = Library::scan();
    let read = library::read_saved(Saved::default());
    SAVED.set(read.clone());
    keep(&library, reconcile(&library, read, true));
    skies::start();
    windows::publish("theme.versions.actions", |w| {
        w.global::<crate::Versions>().on_switch(|| {
            if let Err(e) = switch_to(active().version.other()) {
                eprintln!("speshell: light and dark: {e}");
            }
        });
        w.global::<crate::Versions>().on_follow_sun(|follow| {
            if let Err(e) = follow_the_sun(follow) {
                eprintln!("speshell: light and dark: {e}");
            }
        });
    });
    follow_day_with(&library);
    fx::host::on_resumed(prewarm);
    crate::power::session::on_resume(follow_day);
    show_text_scale(&settings::get());
    MODE.set(settings::get().appearance.mode);
    settings::on_change(|s| {
        show_text_scale(s);
        if DRAWN.get() != s.appearance.draw_wallpaper {
            show_wallpaper(true, false);
        }
        if MODE.replace(s.appearance.mode) != s.appearance.mode {
            follow_day();
        }
    });
    let state = library::state_path();
    if let (Some(dir), Some(name)) = (state.parent(), state.file_name()) {
        watch::file(dir, name.to_os_string(), || {
            let read = library::read_saved(saved());
            if read != saved() {
                let library = Library::scan();
                ASKED.set(None);
                keep(&library, reconcile(&library, read, false));
                wear(&library, false, false);
            }
        });
    }
    controls::start();
}

fn show_text_scale(s: &settings::Settings) {
    let scale = s.appearance.text_scale as f32;
    windows::publish("theme.scale", move |w| w.global::<crate::Theme>().set_text_scale(scale));
}

pub(crate) fn wallpaper_source(active: &Active) -> Source {
    active.wallpaper.clone().map_or_else(|| Source::default_for(&active.palette), Source::File)
}

fn show_wallpaper(instant: bool, force: bool) {
    let draw = draws_wallpaper();
    DRAWN.set(draw);
    let active = active();
    wallpaper::show(draw.then(|| wallpaper_source(&active)), active.look(), instant, force);
}

fn export_palette() {
    let (text, dark) = palette::app_palette(&active().palette);
    let busy = EXPORT.with(|e| {
        let mut e = e.borrow_mut();
        if e.running {
            e.queued = Some((text.clone(), dark));
        }
        std::mem::replace(&mut e.running, true)
    });
    if busy {
        return;
    }
    let _ = slint::spawn_local(async move {
        let mut next = Some((text, dark));
        while let Some((text, dark)) = next {
            if let Err(e) = write_palette(&text, dark).await {
                crate::notifications::notice("app-themes", "Apps did not take the theme", &e, false, false);
            }
            next = EXPORT.with(|e| e.borrow_mut().queued.take());
        }
        EXPORT.with(|e| e.borrow_mut().running = false);
    });
}

async fn write_palette(text: &str, dark: bool) -> Result<(), String> {
    let path = paths::data_dir().join("palette.json");
    if std::fs::read_to_string(&path).is_ok_and(|t| t.trim_end_matches('\n') == text) {
        return Ok(());
    }
    let next = path.with_extension("json.next");
    std::fs::create_dir_all(paths::data_dir()).and_then(|_| std::fs::write(&next, format!("{text}\n"))).map_err(|e| e.to_string())?;
    let mode = if dark { "dark" } else { "light" };
    if launch::has_command("gsettings") {
        let _ = crate::core::command("gsettings").args(["set", "org.gnome.desktop.interface", "color-scheme", &format!("prefer-{mode}")]).status().await;
    }
    let config_home = paths::config_home();
    if config_home.join("matugen/config.toml").is_file() && launch::has_command("matugen") {
        let out = crate::core::command("matugen")
            .arg("json")
            .arg(&next)
            .args(["-m", mode, "-q"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .output()
            .await
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            let _ = std::fs::remove_file(&next);
            let errors = strip_escapes(String::from_utf8_lossy(&out.stderr).trim());
            return Err(if errors.is_empty() { format!("matugen exited with {}", out.status.code().unwrap_or(-1)) } else { errors });
        }
    }
    std::fs::rename(&next, &path).map_err(|e| e.to_string())?;
    eprintln!("speshell: palette.json: {mode}");
    Ok(())
}

fn strip_escapes(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            while chars.next().is_some_and(|c| c.is_ascii_digit() || c == ';') {}
        } else {
            out.push(c);
        }
    }
    out
}

fn report(theme: &library::Theme) {
    if theme.errors.is_empty() {
        return;
    }
    let errors = theme.errors.join("\n");
    let key = format!("{}\n{errors}", theme.id);
    if REPORTED.with(|r| *r.borrow() == key) {
        return;
    }
    REPORTED.set(key);
    let message = format!("Problems in theme '{}'", theme.name);
    slint::Timer::single_shot(Duration::ZERO, move || {
        crate::notifications::notice("theme", &message, &errors, false, false);
    });
}

// Avoid compiling programs while a panel is in use or a transition is playing.
pub fn can_prewarm() -> bool {
    wallpaper::playing() == 0
        && !windows::all()
            .iter()
            .any(|w| matches!(w.as_ref(), windows::Win::Launcher(_) | windows::Win::Panel(_) | windows::Win::Gate(_)) && w.window().is_visible())
}

/// Once nothing plays, compiles the theme's shaders and frees those of the last.
fn prewarm() {
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::SingleShot, Duration::from_secs(2), || {
        if !effects_can_draw() {
            return;
        }
        if !can_prewarm() {
            return prewarm();
        }
        gl::make_current();
        let (gpu, worn) = (fx::gpu(), active().effects);
        gpu.forget_others(worn);
        if let Some(theme) = worn.filter(|_| fx::host::frame_rate().is_some()) {
            gpu.prewarm(theme);
        }
        // Mesa's compiler leaves 80 MB of them after a few themes.
        platform::give_memory_back();
    });
    PREWARM.set(Some(timer));
}
