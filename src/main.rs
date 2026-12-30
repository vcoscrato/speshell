//! Speshell as one process: the UI in Slint, drawn with GL, and its services in Rust, in
//! the same loop. This starts the shell; each part sets itself up in its folder.

mod audio;
mod bar;
mod clipboard;
mod clock;
mod components;
mod core;
mod display;
mod drives;
mod gate;
mod greeter;
mod input;
mod launcher;
mod lock;
mod network;
mod notes;
mod notifications;
mod platform;
mod power;
mod themes;
mod tools;
mod weather;

slint::include_modules!();

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 3 && args[1] == "--speech-worker" {
        if let Err(e) = tools::dictation::worker::run(std::path::Path::new(&args[2])) {
            eprintln!("speshell: Parakeet: {e}");
            std::process::exit(1);
        }
        return;
    }
    let greeter = match core::cli::dispatch(&args) {
        core::cli::Mode::Exit(code) => std::process::exit(code),
        core::cli::Mode::Greeter => true,
        core::cli::Mode::Shell { no_duplicate } if !core::cli::take_instance(no_duplicate) => return,
        core::cli::Mode::Shell { .. } => false,
    };
    core::launch::keep_start_env();
    // Big buffers (pictures being decoded, a launcher's frame) get pages of their own, so
    // freeing one gives its memory back; glibc's moving threshold would keep them.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 256 * 1024);
    }
    platform::init();
    if greeter {
        greeter::start();
    } else {
        start_shell();
    }
    // Runs until something quits it, with or without windows, and ends the process then.
    slint::run_event_loop_until_quit().expect("event loop");
}

fn start_shell() {
    core::ipc::start();
    core::settings::start();
    // What works with an invalid config.ini too: the theme, the lock and the polkit agent,
    // power, the backlights and the night light, the notifications (so no app's notification
    // is lost) with the OSD, and the error window.
    components::icons::start();
    core::icon_theme::start();
    themes::start();
    lock::start();
    power::start();
    network::start_radio();
    core::compositor::start();
    display::start_early();
    input::start();
    notifications::start();
    core::config_error::start();
    // The shell itself, once config.ini reads valid.
    core::settings::when_valid(|| {
        audio::start();
        bar::start();
        clipboard::start();
        clock::start();
        display::start();
        drives::start();
        launcher::start();
        network::start();
        notes::start();
        tools::start();
        weather::start();
    });
}
