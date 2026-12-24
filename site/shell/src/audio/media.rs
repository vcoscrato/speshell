//! A player with a few songs that don't exist, whose covers the shell's own shapes draw.
use std::{cell::RefCell, time::Duration};

use slint::Image;

use crate::MediaState;
use crate::core::{Listeners, ipc, windows};

/// Title, artist, length in seconds, and the cover's colors.
const SONGS: [(&str, &str, i32, [&str; 3]); 4] = [
    ("Paper Lanterns", "The Quiet Hours", 214, ["#26233a", "#eb6f92", "#f6c177"]),
    ("Low Tide", "Marisol Vane", 187, ["#0f2b3c", "#3fa7d6", "#f2e9dc"]),
    ("Night Bus Home", "Kestrel Park", 243, ["#1c1b22", "#7c6ff0", "#ff9e64"]),
    ("Second Coffee", "Otto & the Interns", 156, ["#3b2a20", "#d08c60", "#f3e9d2"]),
];

struct Player {
    song: usize,
    at: f32,
    playing: bool,
    timer: slint::Timer,
}

thread_local! {
    static PLAYER: RefCell<Player> = RefCell::new(Player { song: 0, at: 63.0, playing: false, timer: slint::Timer::default() });
    static LISTENERS: Listeners<dyn Fn(bool)> = const { Listeners::new() };
}

fn with<T>(f: impl FnOnce(&mut Player) -> T) -> T {
    PLAYER.with_borrow_mut(f)
}

fn cover([ground, sun, hill]: [&str; 3]) -> Image {
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="160"><rect width="160" height="160" fill="{ground}"/>
        <circle cx="104" cy="62" r="34" fill="{sun}"/><path d="M0 118Q40 84 84 112T160 100V160H0Z" fill="{hill}"/>
        <path d="M0 138Q52 112 100 134T160 128V160H0Z" fill="{ground}" opacity=".55"/></svg>"##
    );
    Image::load_from_svg_data(svg.as_bytes()).expect("a cover")
}

fn publish_position() {
    let at = with(|p| p.at);
    windows::publish("media.position", move |w| w.global::<crate::Media>().set_position(at));
}

fn publish() {
    let (song, playing) = with(|p| (p.song, p.playing));
    let (title, artist, length, colors) = SONGS[song];
    let state = MediaState {
        available: true,
        playing,
        title: title.into(),
        detail: artist.into(),
        length: length as f32,
        can_previous: true,
        can_next: true,
        can_seek: true,
    };
    let cover = cover(colors);
    windows::publish("media", move |w| {
        crate::slint_set!(w.global::<crate::Media>(), set_state => state.clone(), set_cover => cover.clone());
    });
    publish_position();
}

fn tick() {
    let ended = with(|p| {
        p.at += 1.0;
        p.at >= SONGS[p.song].2 as f32
    });
    if ended { skip(1) } else { publish_position() }
}

fn skip(by: usize) {
    with(|p| (p.song, p.at) = ((p.song + by) % SONGS.len(), 0.0));
    publish();
}

fn toggle() {
    let playing = with(|p| {
        p.playing = !p.playing;
        if p.playing {
            p.timer.start(slint::TimerMode::Repeated, Duration::from_secs(1), tick)
        } else {
            p.timer.stop()
        }
        p.playing
    });
    LISTENERS.with(|l| l.each(|f| f(playing)));
    publish();
}

fn seek(to: f32) {
    with(|p| p.at = to.max(0.0));
    publish_position();
}

pub fn has_player() -> bool {
    true
}

/// For the page's own player to follow.
pub fn on_playing_changed(f: impl Fn(bool) + 'static) {
    LISTENERS.with(|l| l.add(std::rc::Rc::new(f)));
}

pub const COMMAND: ipc::Command = ipc::Command::new("media", "[toggle | next | previous]", |args| {
    match args {
        "" => {}
        "toggle" => toggle(),
        "next" => skip(1),
        "previous" => skip(SONGS.len() - 1),
        _ => return None,
    }
    let (song, playing) = with(|p| (SONGS[p.song], p.playing));
    Some(format!("{}: {} · {}", if playing { "playing" } else { "paused" }, song.0, song.1))
});

pub fn start() {
    windows::publish("media.actions", |w| {
        crate::slint_set!(w.global::<crate::Media>(),
            on_toggle => toggle, on_previous => || skip(SONGS.len() - 1), on_next => || skip(1), on_seek => seek,
        );
    });
    crate::bar::panels::register("media", |_| {});
    publish();
}
