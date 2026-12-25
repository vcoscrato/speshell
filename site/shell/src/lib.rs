//! The shell in a web page: its own sources, on a computer that isn't there. The page makes elements into
//! screens, tells which windows its apps have, and gives commands as `speshell msg` does.
#![allow(dead_code, unused_imports)] // The parts of the shell only a real computer uses.

extern crate gl as glow;
extern crate os as async_io;
extern crate os as async_process;
extern crate os as blocking;
extern crate os as libc;
extern crate os as smithay_client_toolkit;
extern crate os as std;
extern crate os as tempfile;

/// To the browser's console.
macro_rules! eprintln {
    ($($arg:tt)*) => { ::web_sys::console::warn_1(&format!($($arg)*).into()) };
}

mod desktop;

// The parts of the shell, and how it starts, as build.py leaves them.
include!("main.rs");

use wasm_bindgen::prelude::*;

/// Starts the shell with the computer's files and fonts; false when the browser can't draw it.
#[wasm_bindgen]
pub fn start(host: platform::Host, files: &str, fonts: Vec<js_sys::Uint8Array>) -> bool {
    std::panic::set_hook(Box::new(|info| web_sys::console::error_1(&info.to_string().into())));
    if !platform::gl::init() {
        return false;
    }
    platform::set_host(host);
    platform::init();
    let mut collection = slint::fontique_012::shared_collection();
    for font in fonts {
        collection.register_fonts(font.to_vec().into(), None);
    }
    std::fs::on_change(|path| {
        if path.ends_with("palette.json") {
            wear();
        }
        platform::host().changed(&path.to_string_lossy());
    });
    desktop::start(files);
    core::launch::keep_start_env();
    start_shell();
    wear();
    true
}

/// Has the page wear the theme's colors, as the apps on a computer do.
fn wear() {
    let active = themes::active();
    let colors = active.palette.colors().map(|(name, c)| format!("{name} #{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue()));
    platform::host().worn(&active.id, active.version.name(), colors.collect());
}

/// Makes an element the screen `name`, or gives it a new size.
#[wasm_bindgen]
pub fn screen(name: &str, element: web_sys::HtmlElement, width: i32, height: i32, scale: f64) {
    platform::add_screen(name, element, width, height, scale);
}

/// Whether the visitor sees the screen: only those are drawn.
#[wasm_bindgen]
pub fn show(name: &str, shown: bool) {
    platform::show_screen(name, shown);
}

/// The windows and workspaces of the page's apps, as JSON.
#[wasm_bindgen]
pub fn desk(json: &str) {
    desktop::hyprland::tell(json);
}

/// Runs a command as `speshell msg` does.
#[wasm_bindgen]
pub fn msg(line: &str) -> String {
    let answer = core::ipc::dispatch(line.trim());
    platform::wake();
    answer
}

/// Runs what a terminal has after `speshell`.
#[wasm_bindgen]
pub fn cli(line: &str) -> String {
    let answer = core::cli::answer(line);
    platform::wake();
    answer
}

/// The names in a folder.
#[wasm_bindgen]
pub fn list(path: &str) -> Vec<String> {
    let entries = std::fs::read_dir(path).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries.map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

/// Presses a named key on a screen, or types a text's characters.
#[wasm_bindgen(js_name = typeText)]
pub fn type_text(screen: &str, text: &str) {
    platform::type_text(screen, text);
}

/// Pastes into the shell's window with the keyboard; false when none has it.
#[wasm_bindgen]
pub fn paste(screen: &str, text: &str) -> bool {
    platform::paste(screen, text)
}

/// Something copied in one of the page's apps.
#[wasm_bindgen]
pub fn copied(text: &str) {
    platform::clipboard::copied(text);
}

/// What is wrong in the config file, if anything is.
#[wasm_bindgen]
pub fn mistake() -> String {
    let (text, tone) = core::settings::feedback();
    if tone == core::settings::Tone::Error { text } else { String::new() }
}

/// A notification from one of the page's apps.
#[wasm_bindgen]
pub fn notify(app: &str, name: &str, summary: &str, body: &str) {
    desktop::notify(app, name, summary, body);
    platform::wake();
}

/// Closes whatever is open, for the next thing to show.
#[wasm_bindgen]
pub fn calm() {
    tools::dictation::cancel();
    launcher::close();
    bar::panels::close();
    notes::close();
    lock::release_from_logind();
    platform::wake();
}

#[wasm_bindgen]
pub fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

#[wasm_bindgen]
pub fn write(path: &str, text: &str) {
    let _ = std::fs::write(path, text);
    platform::wake();
}
