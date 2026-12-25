//! The made-up computer the shell runs on in the page: its files, the programs it can run, and the services
//! that the shell reads and changes there. All of the shell above them is its own.
mod bluetooth;
pub mod bus;
mod dictation;
mod files;
pub mod hyprland;
mod network;
mod player;
mod power;
mod sound;

use std::{fs, io::Write, process::Run, time::Duration};

use serde_json::json;

use crate::{notifications, platform};

/// The programs there are. What the shell only looks for does nothing.
const PROGRAMS: [(&str, fn(Run)); 16] = [
    ("/proc/self/exe", dictation::worker),
    ("curl", curl),
    ("nmcli", network::nmcli),
    ("pw-record", dictation::record),
    ("sh", |_| still_here()),
    ("systemd-run", launch),
    ("wtype", paste),
    ("grim", drop),
    ("hyprpicker", drop),
    ("slurp", drop),
    ("speshell-system", drop),
    ("terminal", drop),
    ("tesseract", drop),
    ("wf-recorder", drop),
    ("xdg-open", drop),
    ("zbarimg", drop),
];

pub fn start(site: &str) {
    files::fill(site);
    for (program, _) in PROGRAMS {
        let _ = fs::write(std::path::Path::new("/usr/bin").join(program), "");
    }
    std::process::programs(|name| PROGRAMS.iter().find(|(program, _)| *program == name).map(|(_, does)| *does));
    power::start();
    bluetooth::start();
    network::start();
    player::start();
    sound::start();
    hyprland::start();
    dictation::start();
}

fn soon(ms: u64, f: impl FnOnce() + 'static) {
    slint::Timer::single_shot(Duration::from_millis(ms), f);
}

/// For what would end the session, or the computer.
fn still_here() {
    notifications::toast("Still here", "On your computer, that would have done it. This one is a web page.", &[], None);
}

/// `systemd-run … -- program arguments`, as the shell starts apps: the page has them.
fn launch(run: Run) {
    let argv = run.args.iter().skip_while(|a| *a != "--").skip(1).cloned().collect();
    platform::host().run(argv);
}

/// Presses keys in the app with the keyboard, which only knows its paste shortcuts.
fn paste(run: Run) {
    if !run.args.iter().any(|key| key == "v" || key == "Insert") {
        return;
    }
    let text = platform::clipboard::text().unwrap_or_default();
    platform::host().paste(&text);
}

fn curl(mut run: Run) {
    let place = json!({ "results": [{ "latitude": 41.15, "longitude": -8.63, "name": "Porto", "admin1": "Porto" }] });
    let there = run.args.last().is_some_and(|url| url.contains("geocoding"));
    let _ = write!(run.out, "{}", if there { place } else { files::weather() });
}

/// A notification from one of the page's apps.
pub fn notify(app: &str, name: &str, summary: &str, body: &str) {
    let hints = bus::props([("desktop-entry", app.to_string().into())]);
    let notice = (name, 0u32, "", summary, body, Vec::<String>::new(), hints, -1i32);
    bus::call("org.freedesktop.Notifications", "/org/freedesktop/Notifications", "Notify", &notice);
}
