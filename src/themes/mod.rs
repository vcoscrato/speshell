//! Apply the selected theme to every window, the wallpaper and the app palette.
//! Each theme remembers its last wallpaper in theme.json. Both `msg theme NAME`
//! and SPESHELL_FX allow a temporary preview without updating that selection.
pub mod controls;
pub mod fx;
pub mod library;
pub mod palette;
pub mod wallpaper;

use slint::Image;
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use crate::core::{Listeners, ipc::Command, launch, paths, settings, watch, windows};
use crate::platform::{self, gl};
use library::{Library, Saved};
use wallpaper::Source;

mod air;
mod christmas;
mod cosmos;
mod earth;
mod fire;
mod relampago;
mod sugar;
mod water;

fx::theme::themes! {
    Air => air, "cloud-sea";
    Christmas => christmas, "fir-village";
    Cosmos => cosmos, "spiral-galaxy";
    Earth => earth, "jade-valley";
    Fire => fire, "ember-dusk";
    Relampago => relampago, "thunder-road";
    Sugar => sugar, "macaron-rain";
    Water => water, "polar-night";
}

/// A built-in theme's mark, and nothing for others.
pub(crate) fn emblem(id: &str) -> Image {
    thread_local! {
        static EMBLEMS: Vec<Image> = Theme::ALL.iter().map(|t| Image::load_from_svg_data(t.emblem()).expect("built-in emblem")).collect();
    }
    let index = Theme::ALL.iter().position(|t| t.id() == id);
    index.map(|i| EMBLEMS.with(|e| e[i].clone())).unwrap_or_default()
}

pub struct Active {
    pub id: String,
    pub palette: palette::Palette,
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

pub fn effects_can_draw() -> bool {
    gl::enabled() && gl::desktop()
}

pub fn draws_wallpaper() -> bool {
    settings::get().appearance.draw_wallpaper
}

const NO_WALLPAPER: &str = "error: Speshell doesn't draw the wallpaper: [Appearance] drawWallpaper is false";

fn selection(library: &Library) -> (String, Option<PathBuf>, bool) {
    let saved = saved();
    let asked = ASKED.with(|a| a.borrow().clone()).or_else(|| std::env::var("SPESHELL_FX").ok().and_then(|n| fx::Theme::named(&n)).map(|t| t.id().to_string()));
    match asked.filter(|id| library.has(id)) {
        Some(id) => (id.clone(), library.wallpaper_for(&id, &saved), false),
        None => (saved.theme.clone(), library.own(&saved.theme, &saved.wallpaper), true),
    }
}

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

fn keep(library: &Library, s: Saved) {
    SAVED.set(s.clone());
    match library::save(&s, library.theme(&s.theme)) {
        Ok(true) if s.wallpaper.is_empty() => eprintln!("speshell: theme.json: {}", s.theme),
        Ok(true) => eprintln!("speshell: theme.json: {} with {}", s.theme, s.wallpaper),
        Ok(false) => {}
        Err(e) => eprintln!("speshell: theme.json: {e}"),
    }
}

fn notify_switched() {
    LISTENERS.with(|l| l.notify());
    eprintln!("speshell: wearing {}", active().id);
    windows::redraw_all();
}

fn wear(instant: bool, again: bool) {
    let library = Library::scan();
    let (id, wallpaper, selected) = selection(&library);
    let worn = ACTIVE.with(|a| a.borrow().as_ref().map(|a| (a.id.clone(), a.wallpaper.clone())));
    if !again && worn.as_ref().is_some_and(|w| w.0 == id && w.1 == wallpaper) {
        return;
    }
    let theme = library.theme(&id);
    let palette = theme.palette;
    let effects = theme.fx().filter(|_| effects_can_draw());
    wear_palette(&palette);
    let mark = emblem(&id);
    windows::publish("theme.emblem", move |w| w.global::<crate::Theme>().set_emblem(mark.clone()));
    let switched = worn.as_ref().is_some_and(|w| w.0 != id) || again;
    let first = worn.is_none();
    set_active(Active { id, palette, effects, wallpaper });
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

pub fn wear_palette(p: &palette::Palette) {
    let shown = *p;
    windows::publish("theme", move |w| palette::apply(&w.global::<crate::Theme>(), &shown));
}

fn select(library: &Library, s: Saved, instant: bool) {
    ASKED.set(None);
    keep(library, s);
    wear(instant, false);
}

pub fn set_theme(id: &str, instant: bool) -> Result<(), String> {
    let library = Library::scan();
    if !library.has(id) {
        return Err(format!("no theme {id} (see speshell theme list)"));
    }
    let mut s = saved();
    if s.theme != id || is_asking() {
        s.wallpaper = library.wallpaper_for(id, &s).map(|p| p.display().to_string()).unwrap_or_default();
        s.theme = id.to_string();
        select(&library, s, instant);
    }
    Ok(())
}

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
    let own = own.display().to_string();
    if s.theme != id || s.wallpaper != own || is_asking() {
        s.theme = id.clone();
        s.wallpaper = own.clone();
        s.remember(&id, &own);
        select(&library, s, instant);
    }
    Ok(())
}

pub fn shuffle(id: &str) -> Result<(), String> {
    let library = Library::scan();
    let s = saved();
    let id = if id.is_empty() { s.theme.as_str() } else { id };
    let current = (id == s.theme).then(|| library.own(id, &s.wallpaper)).flatten();
    let next = library.random_wallpaper(id, current.as_deref()).ok_or("no other wallpaper to shuffle to")?;
    set_wallpaper(&next, false)
}

/// Wears a theme given whole (used by the greeter).
pub fn put_on(active: Active) {
    wear_palette(&active.palette);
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
    wear(false, false);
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
    wear(true, true);
}

fn drawn(answer: impl FnOnce() -> String) -> Option<String> {
    Some(if effects_can_draw() { answer() } else { "error: effects need the GL renderer".into() })
}

pub const THEME: Command =
    Command::new("theme", "[get | list | set ID | shuffle [ID] | rescan | open | close | toggle | NAME]", theme_verb).public("get").early();
pub const WALLPAPER: Command = Command::new("wallpaper", "[get | set PATH | open | toggle]", wallpaper_verb).public("").early();
pub const FX_SHADERS: Command = Command::new("fx-shaders", "", |_| drawn(fx::check::all_shaders)).early();
pub const GL: Command = Command::new("gl", "", |_| drawn(fx::check::renderer)).early();
pub const FX_CHECK: Command = Command::new("fx-check", "SCENE THEME key=value...", |args| drawn(|| fx::check::run(args))).early();

pub fn start() {
    let library = Library::scan();
    keep(&library, reconcile(&library, library::read_saved(Saved::default()), true));
    wear(false, false);
    fx::host::on_resumed(prewarm);
    show_text_scale(&settings::get());
    settings::on_change(|s| {
        show_text_scale(s);
        if DRAWN.get() != s.appearance.draw_wallpaper {
            show_wallpaper(true, false);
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
                wear(false, false);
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
