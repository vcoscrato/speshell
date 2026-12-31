//! Keeps the shell's own out of what is recorded, while it stays on the screen. The recorder has a plugin (`recorder/`)
//! that draws what is behind over the places it is told here, and the compositor leaves the shell out of what is behind.
//! While something comes, goes or moves, the whole screen is such a place.

use std::{
    cell::Cell,
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    process::Command,
    time::Duration,
};

use super::{Take, with};
use crate::core::{compositor, settings};
use crate::platform::{self, Rect};

const PLUGIN: &str = "libspeshell_recorder.so";
/// How long after a change everything is where it stays: the compositor may fade or slide it there.
const SETTLED: Duration = Duration::from_millis(500);
/// How often one that has just begun is told again.
const TRIES: u32 = 20;

thread_local! {
    static SETTLING: slint::Timer = slint::Timer::default();
    static TRIED: Cell<u32> = const { Cell::new(0) };
}

/// The screen `area` is on, and what part of that it is, from the screen's corner.
fn on_screen(area: &str) -> (String, Rect) {
    let numbers: Vec<i32> = area.split(['x', '+']).map_while(|n| n.parse().ok()).collect();
    let &[width, height, x, y] = numbers.as_slice() else {
        let (width, height) = platform::screen_size(Some(area));
        return (area.into(), (0, 0, width, height));
    };
    // The recorder takes it from the one its middle is on.
    let screen = platform::outputs().into_iter().find(|screen| {
        let ((left, top), (across, down)) = (platform::screen_origin(Some(screen)), platform::screen_size(Some(screen)));
        (left..left + across).contains(&(x + width / 2)) && (top..top + down).contains(&(y + height / 2))
    });
    let (left, top) = platform::screen_origin(screen.as_deref());
    (screen.unwrap_or_default(), (x - left, y - top, width, height))
}

/// What is where, as the plugin reads it.
fn scene(area: &str, hold: bool, places: &[Rect]) -> String {
    let (screen, video) = on_screen(area);
    let (width, height) = platform::screen_size(Some(&screen));
    let rect = |(x, y, w, h): Rect| format!("{x},{y},{w},{h}");
    let places: String = places.iter().map(|place| format!(" {}", rect(*place))).collect();
    format!("{screen} {width}x{height} {} {}{places}\n", rect(video), if hold { "hold" } else { "go" })
}

fn whole(area: &str) -> Vec<Rect> {
    let (width, height) = platform::screen_size(Some(&on_screen(area).0));
    vec![(0, 0, width, height)]
}

fn wanted() -> bool {
    !settings::get().tools.show_in_recordings
}

fn plugin() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().map(|exe| exe.with_file_name(PLUGIN));
    beside.into_iter().chain([PathBuf::from("/usr/lib/speshell").join(PLUGIN)]).find(|file| file.exists())
}

/// Has a recorder about to begin leave the shell out from its first frame.
pub fn equip(cmd: &mut Command, take: Take, area: &str) {
    if let Some(plugin) = plugin().filter(|_| compositor::available()) {
        let places = if wanted() { whole(area) } else { Vec::new() };
        cmd.arg("-p").arg(plugin).env("SPESHELL_UNSEEN", take.trace("unseen")).env("SPESHELL_UNSEEN_SCENE", scene(area, false, &places));
    }
}

/// Tells a recorder, and waits for the video to go by it, as what is about to show has to. That is a few milliseconds.
fn tell(take: Take, scene: &str) -> bool {
    let told = || {
        let mut plugin = UnixStream::connect(take.trace("unseen"))?;
        plugin.set_read_timeout(Some(Duration::from_millis(100)))?;
        plugin.write_all(scene.as_bytes())?;
        plugin.read_exact(&mut [0; 3])
    };
    told().is_ok()
}

fn recorders() -> Vec<(Take, String)> {
    with(|s| s.recorders.iter().map(|r| (r.take, r.area.clone())).collect())
}

fn leaves_out() -> bool {
    wanted() && !recorders().is_empty()
}

/// A recorder came or went, or the settings changed.
pub fn follow() {
    compositor::leave_out(leaves_out());
    stir();
}

/// Something of the shell is about to come, go or move.
fn stir() {
    let recorders = recorders();
    if recorders.is_empty() {
        return SETTLING.with(slint::Timer::stop);
    }
    for (take, area) in &recorders {
        tell(*take, &scene(area, false, &if wanted() { whole(area) } else { Vec::new() }));
    }
    TRIED.set(0);
    settle_soon();
}

fn settle_soon() {
    SETTLING.with(|timer| {
        timer.start(slint::TimerMode::SingleShot, SETTLED, || {
            let _ = slint::spawn_local(settle());
        });
    });
}

/// From now on only what is where the shell is comes from behind it.
async fn settle() {
    let mut told = true;
    for (take, area) in recorders() {
        let screen = on_screen(&area).0;
        let (left, top) = platform::screen_origin(Some(&screen));
        let places = if wanted() { compositor::left_out_on(&screen).await } else { Some(Vec::new()) };
        let places = places.map(|all| all.into_iter().map(|(x, y, w, h)| (x - left, y - top, w, h)).collect::<Vec<_>>());
        if SETTLING.with(slint::Timer::running) {
            return;
        }
        told &= places.is_some_and(|places| tell(take, &scene(&area, false, &places)));
    }
    if !told && TRIED.replace(TRIED.get() + 1) < TRIES {
        settle_soon();
    }
}

/// Runs `f`, a look at the screens, with the shell's own in it. They would be black in it, so the recorders keep the
/// picture they have until it is done.
pub async fn seen<T>(f: impl Future<Output = T>) -> T {
    if !leaves_out() {
        return f.await;
    }
    for (take, area) in &recorders() {
        tell(*take, &scene(area, true, &whole(area)));
    }
    SETTLING.with(slint::Timer::stop);
    compositor::left_out(false).await;
    let done = f.await;
    compositor::left_out(leaves_out()).await;
    stir();
    done
}

pub fn start() {
    platform::on_placed(|namespace| {
        if compositor::leaves_out(namespace) {
            stir();
        }
    });
    settings::on_change(|_| follow());
    follow();
}
