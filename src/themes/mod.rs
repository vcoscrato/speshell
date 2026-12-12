//! The themes: the one the shell wears, its palette in every window's Theme and in the
//! palette other apps take, its wallpaper, and its effects (the effects layer in `fx/`, each
//! theme's effects in its folder). ThemeService's selection: a theme comes with the wallpaper
//! last set for it, a wallpaper brings its theme, and both are kept in theme.json, which
//! the shell follows when something else writes it. `msg theme NAME` wears another without
//! writing anything, as SPESHELL_FX does to test one; the gallery (`gallery.rs`) shows them.
pub mod controls;
pub mod fx;
pub mod gallery;
pub mod library;
pub mod palette;
pub mod wallpaper;

pub mod air;
pub mod christmas;
pub mod cosmos;
pub mod earth;
pub mod fire;
pub mod relampago;
pub mod sugar;
pub mod water;

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use crate::core::{launch, paths, settings, watch, windows};
use crate::platform::gl;
use library::{Library, Saved};
use wallpaper::Source;

/// The theme the shell wears.
pub struct Active {
    pub id: String,
    pub theme: library::Theme,
    pub palette: palette::Palette,
    /// The palette by Theme.qml's names, as the effects take it.
    pub fx_palette: fx::palette::Palette,
    /// Its ported effects, when they can draw (desktop GL).
    pub effects: Option<fx::Theme>,
    pub wallpaper: Option<PathBuf>,
}

/// A palette export to run once the one running is done.
#[derive(Default)]
struct Export {
    running: bool,
    queued: Option<(String, bool)>,
}

thread_local! {
    static ACTIVE: RefCell<Option<Rc<Active>>> = const { RefCell::new(None) };
    /// The theme `msg theme` asked for, until the selection changes.
    static ASKED: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The selection, as theme.json last had it.
    static SAVED: RefCell<Saved> = RefCell::new(Saved::default());
    static LISTENERS: RefCell<Vec<Rc<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
    static WORN: RefCell<Vec<Rc<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
    static REPORTS: RefCell<Vec<Box<dyn Fn() -> String>>> = const { RefCell::new(Vec::new()) };
    /// Whether the wallpaper is drawn, as [Appearance] drawWallpaper last said.
    static DRAWN: Cell<bool> = const { Cell::new(false) };
    static PREWARM: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
    /// The theme and problems last told of.
    static REPORTED: RefCell<String> = const { RefCell::new(String::new()) };
    static EXPORT: RefCell<Export> = RefCell::default();
}

pub fn active() -> Rc<Active> {
    ACTIVE.with(|a| a.borrow().clone()).expect("themes::start")
}

/// The selection theme.json keeps.
pub fn saved() -> Saved {
    SAVED.with(|s| s.borrow().clone())
}

/// Runs `f` when the shell wears another theme: it drops the effects it made with the old
/// one, and makes the new one's as it next needs them.
pub fn on_change(f: impl Fn() + 'static) {
    LISTENERS.with(|l| l.borrow_mut().push(Rc::new(f)));
}

/// Runs `f` each time the shell wears a new selection: another theme, or only its wallpaper.
pub fn on_worn(f: impl Fn() + 'static) {
    WORN.with(|l| l.borrow_mut().push(Rc::new(f)));
}

/// Adds an effect's numbers to what `msg fx` reports.
pub fn add_report(report: impl Fn() -> String + 'static) {
    REPORTS.with(|r| r.borrow_mut().push(Box::new(report)));
}

pub fn reports() -> String {
    REPORTS.with(|r| r.borrow().iter().map(|f| f()).collect::<Vec<_>>().join("\n"))
}

/// Whether effects can draw: they need desktop GL.
pub fn effects_can_draw() -> bool {
    gl::enabled() && gl::desktop()
}

/// Whether the shell draws the wallpaper ([Appearance] drawWallpaper).
pub fn draws_wallpaper() -> bool {
    settings::get().appearance.draw_wallpaper
}

const NO_WALLPAPER: &str = "error: Speshell doesn't draw the wallpaper: [Appearance] drawWallpaper is false";

/// The theme to wear: the one `msg theme` asked for, else the one SPESHELL_FX names, else
/// the selection; with the wallpaper it comes with. True when it is the selection.
fn selection(library: &Library) -> (String, Option<PathBuf>, bool) {
    let saved = saved();
    let asked = ASKED.with(|a| a.borrow().clone()).or_else(|| std::env::var("SPESHELL_FX").ok().and_then(|n| fx::Theme::named(&n)).map(|t| t.id().to_string()));
    match asked.filter(|id| library.has(id)) {
        Some(id) => {
            let wallpaper = library.wallpaper_for(&id, &saved);
            (id, wallpaper, false)
        }
        None => (saved.theme.clone(), library.own(&saved.theme, &saved.wallpaper), true),
    }
}

/// The selection made good against the themes there are: Cosmos for a theme gone, the
/// theme's own wallpaper for one not its own; at launch, [Appearance] shuffleAtLaunch's pick.
fn reconcile(library: &Library, mut s: Saved, launch: bool) -> Saved {
    if !library.has(&s.theme) {
        s.theme = library::DEFAULT.into();
        s.wallpaper.clear();
    }
    if launch {
        use settings::Shuffle;
        let shuffle = settings::get().appearance.shuffle_at_launch;
        if matches!(shuffle, Shuffle::Theme | Shuffle::Both)
            && let Some(id) = library.random_theme(&s.theme)
        {
            s.wallpaper = library.wallpaper_for(&id, &s).map(|p| p.display().to_string()).unwrap_or_default();
            s.theme = id;
        }
        if matches!(shuffle, Shuffle::Wallpaper | Shuffle::Both)
            && let Some(next) = library.random_wallpaper(&s.theme, library.own(&s.theme, &s.wallpaper).as_deref())
        {
            s.wallpaper = next.display().to_string();
        }
    }
    s.wallpaper = library.own(&s.theme, &s.wallpaper).or_else(|| library.wallpaper_for(&s.theme, &s)).map(|p| p.display().to_string()).unwrap_or_default();
    if !s.wallpaper.is_empty() {
        let (id, wallpaper) = (s.theme.clone(), s.wallpaper.clone());
        s.remember(&id, &wallpaper);
    }
    s
}

/// Keeps a selection, writing theme.json when it (or the theme's snapshot) changed.
fn keep(library: &Library, s: Saved) {
    SAVED.set(s.clone());
    match library::save(&s, library.theme(&s.theme)) {
        Ok(true) if s.wallpaper.is_empty() => eprintln!("speshell: theme.json: {}", s.theme),
        Ok(true) => eprintln!("speshell: theme.json: {} with {}", s.theme, s.wallpaper),
        Ok(false) => {}
        Err(e) => eprintln!("speshell: theme.json: {e}"),
    }
}

/// What a wallpaper change is: how it plays, and on which screen it shows already.
#[derive(Clone, Copy, Default)]
pub struct Shown<'a> {
    /// Changes the still at once, with no transition.
    pub instant: bool,
    /// The screen showing it already, as the theme gallery does.
    pub placed: Option<&'a str>,
}

/// Wears the selected theme, if it isn't worn already (or `again`, as after a rescan), and
/// plays the wallpaper's change.
fn wear(shown: Shown, again: bool) {
    let library = Library::scan();
    let (id, wallpaper, selected) = selection(&library);
    let worn = ACTIVE.with(|a| a.borrow().as_ref().map(|a| (a.id.clone(), a.wallpaper.clone())));
    if !again && worn.as_ref().is_some_and(|w| w.0 == id && w.1 == wallpaper) {
        return;
    }
    let theme = library.theme(&id).clone();
    let palette = palette::merged(&theme.colors);
    let fx_palette = theme.fx_palette();
    let effects = theme.fx().filter(|_| effects_can_draw());
    wear_palette(&palette);
    let switched = worn.as_ref().is_some_and(|w| w.0 != id) || again;
    let first = worn.is_none();
    ACTIVE.set(Some(Rc::new(Active { id, theme, palette, fx_palette, effects, wallpaper })));
    show_wallpaper(Shown { instant: shown.instant || first, ..shown });
    if selected {
        export_palette();
        report();
    }
    if switched {
        // The parts drop the old theme's effects; then its programs go from the GPU.
        for f in LISTENERS.with(|l| l.borrow().clone()) {
            f();
        }
        if effects_can_draw() {
            gl::make_current();
            let freed = fx::gpu().forget_unused();
            eprintln!("speshell: wearing {}; {freed} effect programs freed", active().id);
        }
        windows::redraw_all();
    }
    for f in WORN.with(|l| l.borrow().clone()) {
        f();
    }
    prewarm();
}

/// Every window wears a palette (the theme's, or the one the gallery previews).
pub fn wear_palette(p: &palette::Palette) {
    let shown = p.clone();
    windows::publish("theme", move |w| palette::apply(&w.global::<crate::Theme>(), &shown));
}

/// Takes a new selection and wears it.
fn select(library: &Library, s: Saved, shown: Shown) {
    ASKED.set(None);
    keep(library, s);
    wear(shown, false);
}

/// Wears theme `id` with the wallpaper last set for it, and keeps it.
pub fn set_theme(id: &str, shown: Shown) -> Result<(), String> {
    let library = Library::scan();
    if !library.has(id) {
        return Err(format!("no theme {id} (see speshell theme list)"));
    }
    let mut s = saved();
    if s.theme != id || ASKED.with(|a| a.borrow().is_some()) {
        s.wallpaper = library.wallpaper_for(id, &s).map(|p| p.display().to_string()).unwrap_or_default();
        s.theme = id.to_string();
        select(&library, s, shown);
    }
    Ok(())
}

/// Sets a wallpaper, which brings its theme along, and keeps it.
pub fn set_wallpaper(path: &Path, shown: Shown) -> Result<(), String> {
    if !draws_wallpaper() {
        return Err(NO_WALLPAPER["error: ".len()..].to_string());
    }
    let library = Library::scan();
    let outside =
        || format!("{} is not in a theme folder in {}", path.display(), library.dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(" or "));
    let id = library.theme_for(path).ok_or_else(outside)?;
    let own = library.own(&id, &path.to_string_lossy()).ok_or_else(|| format!("{} is not a picture of theme {id} (jpg, png, or webp)", path.display()))?;
    let mut s = saved();
    let own = own.display().to_string();
    if s.theme != id || s.wallpaper != own || ASKED.with(|a| a.borrow().is_some()) {
        s.theme = id.clone();
        s.wallpaper = own.clone();
        s.remember(&id, &own);
        select(&library, s, shown);
    }
    Ok(())
}

/// Another wallpaper of theme `id` (the one worn for ""), at random.
pub fn shuffle(id: &str) -> Result<(), String> {
    let library = Library::scan();
    let s = saved();
    let id = if id.is_empty() { s.theme.as_str() } else { id };
    let current = (id == s.theme).then(|| library.own(id, &s.wallpaper)).flatten();
    let next = library.random_wallpaper(id, current.as_deref()).ok_or("no other wallpaper to shuffle to")?;
    set_wallpaper(&next, Shown::default())
}

/// Wears a theme given whole, with no theme.json or settings behind it: the login screen's
/// copy of a user's theme.
pub fn put_on(active: Active) {
    wear_palette(&active.palette);
    let switched = ACTIVE.with(|a| a.borrow().is_some());
    ACTIVE.set(Some(Rc::new(active)));
    if switched {
        for f in LISTENERS.with(|l| l.borrow().clone()) {
            f();
        }
        if effects_can_draw() {
            gl::make_current();
            fx::gpu().forget_unused();
        }
        windows::redraw_all();
    }
}

/// Wears a theme by name until the selection changes, writing nothing; what it wears after.
pub fn ask(name: &str) -> String {
    let library = Library::scan();
    if !library.has(name) {
        return format!("no such theme; themes: {}", library.ids().join(", "));
    }
    ASKED.set(Some(name.to_string()));
    wear(Shown::default(), false);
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
    format!("{} ({effects}; {wallpaper}{}{playing})", a.id, if DRAWN.get() { "" } else { ", not drawn" })
}

/// `msg theme …`, as `speshell theme` asks Speshell.
fn theme_verb(args: &str) -> String {
    let (verb, rest) = args.split_once(' ').map_or((args, ""), |(v, r)| (v, r.trim()));
    let reply = |r: Result<(), String>| r.err().map_or(String::new(), |e| format!("error: {e}"));
    match verb {
        "" => describe(),
        "get" => saved().theme,
        "list" => Library::scan().themes.iter().map(|t| format!("{}\t{}", t.id, t.name)).collect::<Vec<_>>().join("\n"),
        "set" => reply(set_theme(rest, Shown::default())),
        "shuffle" => reply(shuffle(rest)),
        "rescan" => {
            rescan();
            String::new()
        }
        "open" => gallery::open(gallery::Step::Themes),
        "close" => {
            gallery::close();
            String::new()
        }
        "toggle" => gallery::toggle(gallery::Step::Themes),
        name => ask(name),
    }
}

/// `msg wallpaper …`, as `speshell wallpaper` asks Speshell.
fn wallpaper_verb(args: &str) -> String {
    let (verb, rest) = args.split_once(' ').map_or((args, ""), |(v, r)| (v, r.trim()));
    match verb {
        "" | "get" => saved().wallpaper,
        "set" if !draws_wallpaper() => NO_WALLPAPER.into(),
        "set" => set_wallpaper(Path::new(rest), Shown::default()).err().map_or(String::new(), |e| format!("error: {e}")),
        "open" | "toggle" if !draws_wallpaper() => NO_WALLPAPER.into(),
        "open" => gallery::open(gallery::Step::Wallpapers),
        "toggle" => gallery::toggle(gallery::Step::Wallpapers),
        _ => "usage: wallpaper [get | set PATH | open | toggle]".into(),
    }
}

/// Reads the themes again: a theme.ini edited, a theme or wallpaper added or gone.
pub fn rescan() {
    let library = Library::scan();
    keep(&library, reconcile(&library, saved(), false));
    // Worn anew, so an edited theme.ini shows.
    wear(Shown { instant: true, placed: None }, true);
}

pub fn start() {
    crate::core::ipc::register("theme", "[get | list | set ID | shuffle [ID] | rescan | open | close | toggle | NAME]", theme_verb);
    crate::core::ipc::register("wallpaper", "[get | set PATH | open | toggle]", wallpaper_verb);
    crate::core::ipc::register("fx", "", |_| reports());
    let gl_only = |answer: fn(&str) -> String| move |args: &str| if gl::enabled() { answer(args) } else { "effects need the GL renderer".to_string() };
    crate::core::ipc::register("fx-shaders", "", gl_only(|_| fx::check::all_shaders()));
    crate::core::ipc::register("gl", "", gl_only(|_| fx::check::renderer()));
    crate::core::ipc::register("fx-check", "SCENE THEME key=value...", gl_only(fx::check::run));
    let library = Library::scan();
    keep(&library, reconcile(&library, library::read_saved(Saved::default()), true));
    wear(Shown::default(), false);
    show_text_scale(&settings::get());
    settings::on_change(|s| {
        show_text_scale(s);
        if DRAWN.get() != s.appearance.draw_wallpaper {
            show_wallpaper(Shown { instant: true, placed: None });
        }
    });
    // A selection written by something else (another Speshell's gallery) is worn here too.
    let state = library::state_path();
    if let (Some(dir), Some(name)) = (state.parent(), state.file_name()) {
        watch::file(dir, name.to_os_string(), || {
            let read = library::read_saved(saved());
            if read != saved() {
                // Kept as read, with what reconciling it adds (the snapshot, the wallpaper
                // remembered), as ThemeService saves after following it.
                let library = Library::scan();
                ASKED.set(None);
                keep(&library, reconcile(&library, read, false));
                wear(Shown::default(), false);
            }
        });
    }
    crate::platform::on_exit(|| REPORTS.with(|r| r.borrow_mut().clear()));
    controls::start();
}

fn show_text_scale(s: &settings::Settings) {
    let scale = s.appearance.text_scale as f32;
    windows::publish("theme.scale", move |w| w.global::<crate::Theme>().set_text_scale(scale));
}

/// What the desktop shows for the theme worn: its wallpaper, or the default one.
pub fn wallpaper_source(active: &Active) -> Source {
    active.wallpaper.clone().map_or_else(|| Source::default_for(&active.palette), Source::File)
}

/// The theme's wallpaper on every screen, when [Appearance] drawWallpaper asks for it.
fn show_wallpaper(shown: Shown) {
    let draw = draws_wallpaper();
    DRAWN.set(draw);
    let active = active();
    wallpaper::show(draw.then(|| wallpaper_source(&active)), active.effects, &active.fx_palette, shown.instant, shown.placed);
}

/// Writes the palette other apps take to palette.json, as theme.sh's palette step does,
/// when it changed: GNOME's color scheme follows its mode, and matugen, when it is set up,
/// renders it into the apps' themes. A palette changed meanwhile is written after.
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
    // Startup with the same theme leaves the apps alone.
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
            let errors = String::from_utf8_lossy(&out.stderr);
            let errors = strip_escapes(errors.trim());
            return Err(if errors.is_empty() { format!("matugen exited with {}", out.status.code().unwrap_or(-1)) } else { errors });
        }
    }
    std::fs::rename(&next, &path).map_err(|e| e.to_string())?;
    eprintln!("speshell: palette.json: {mode}");
    Ok(())
}

/// Text without its terminal color codes.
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

/// Tells once of the problems in the worn theme's theme.ini.
fn report() {
    let theme = active().theme.clone();
    let key = format!("{}\n{}", theme.id, theme.errors.join("\n"));
    if theme.errors.is_empty() || REPORTED.with(|r| *r.borrow() == key) {
        return;
    }
    REPORTED.set(key);
    // After startup, once notifications run.
    slint::Timer::single_shot(Duration::ZERO, move || {
        crate::notifications::notice("theme", &format!("Problems in theme '{}'", theme.name), &theme.errors.join("\n"), false, false);
    });
}

/// Builds the theme's effect programs at idle after it is worn, so the first launcher open,
/// knob or pick doesn't wait on the driver compiling them (a third of a second after a driver
/// update, longer on llvmpipe).
fn prewarm() {
    let active = active();
    let Some(theme) = active.effects.filter(|_| fx::host::frame_rate().is_some()) else { return };
    let (fx_palette, id) = (active.fx_palette, active.id.clone());
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::SingleShot, Duration::from_secs(2), move || {
        // Still the theme worn.
        if self::active().id != id {
            return;
        }
        gl::make_current();
        drop(theme.launcher_transition(&fx_palette, fx::Rect::new(0.0, 0.0, 540.0, 400.0), 16.0, fx::clock::EffectClock::default()));
        let hand = fx::knob::Hand { size: 16.0, travel: 0.0, checked: true, hovered: false, pressed: false, pointer: (0.0, 0.0), switch_area: None };
        drop(theme.knob(&fx_palette, &hand));
        drop(theme.interactions(&fx_palette, fx::clock::EffectClock::default()));
        fx::gpu().prewarm();
    });
    PREWARM.set(Some(timer));
}

/// Lets go of what previews built (the gallery's): the programs of themes the shell doesn't
/// wear, its own built again ahead of need, and the heap they leave.
pub fn tidy() {
    if effects_can_draw() {
        gl::make_current();
        fx::gpu().forget_unused();
        prewarm();
    }
    unsafe { libc::malloc_trim(0) };
}
