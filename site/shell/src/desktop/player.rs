//! A music player with a few songs that don't exist, whose covers are drawn here.
use std::{
    cell::RefCell,
    fs,
    time::{Duration, Instant},
};

use slint::Image;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, Value};

use super::bus::{Call, Does, Props, Service, props};

const PLAYER: Service = Service { name: "org.mpris.MediaPlayer2.page", manager: "" };
const PATH: &str = "/org/mpris/MediaPlayer2";
const IFACE: &str = "org.mpris.MediaPlayer2.Player";
const COVERS: &str = "/home/you/.cache/covers";

/// Title, artist, length in seconds, and the cover's colors.
const SONGS: [(&str, &str, i64, [&str; 3]); 4] = [
    ("Paper Lanterns", "The Quiet Hours", 214, ["#26233a", "#eb6f92", "#f6c177"]),
    ("Low Tide", "Marisol Vane", 187, ["#0f2b3c", "#3fa7d6", "#f2e9dc"]),
    ("Night Bus Home", "Kestrel Park", 243, ["#1c1b22", "#7c6ff0", "#ff9e64"]),
    ("Second Coffee", "Otto & the Interns", 156, ["#3b2a20", "#d08c60", "#f3e9d2"]),
];

struct State {
    song: usize,
    /// Where it was, in µs, and since when it plays on from there.
    at: i64,
    since: Option<Instant>,
    /// Keeps the position current, and ends the song.
    ticker: slint::Timer,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State { song: 0, at: 63_000_000, since: None, ticker: slint::Timer::default() });
}

impl State {
    fn now(&self) -> i64 {
        self.at + self.since.map_or(0, |s| s.elapsed().as_micros() as i64)
    }

    fn go(&mut self, to: i64) {
        self.at = to;
        self.since = self.since.map(|_| Instant::now());
    }
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with_borrow_mut(f)
}

fn draw(song: usize) -> Option<()> {
    let [ground, sun, hill] = SONGS[song].3;
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="320" viewBox="0 0 160 160"><rect width="160" height="160" fill="{ground}"/>
        <circle cx="104" cy="62" r="34" fill="{sun}"/><path d="M0 118Q40 84 84 112T160 100V160H0Z" fill="{hill}"/>
        <path d="M0 138Q52 112 100 134T160 128V160H0Z" fill="{ground}" opacity=".55"/></svg>"##
    );
    let cover = Image::load_from_svg_data(svg.as_bytes()).ok()?.to_rgba8()?;
    let mut png = std::io::Cursor::new(Vec::new());
    image::write_buffer_with_format(&mut png, cover.as_bytes(), cover.width(), cover.height(), image::ColorType::Rgba8, image::ImageFormat::Png).ok()?;
    fs::write(format!("{COVERS}/{song}.png"), png.into_inner()).ok()
}

fn track() -> (OwnedObjectPath, Props) {
    let song = with(|s| s.song);
    let (title, artist, length, _) = SONGS[song];
    let id = ObjectPath::try_from(format!("/song/{song}")).expect("a path");
    let about = props([
        ("mpris:trackid", id.clone().into()),
        ("mpris:length", (length * 1_000_000).into()),
        ("mpris:artUrl", format!("file://{COVERS}/{song}.png").into()),
        ("xesam:title", title.into()),
        ("xesam:artist", vec![artist].into()),
    ]);
    (id.into(), about)
}

fn publish() {
    let (now, playing) = with(|s| (s.now(), s.since.is_some()));
    PLAYER.keep(PATH, IFACE, "Position", now);
    PLAYER.set(PATH, IFACE, "Metadata", Value::from(track().1));
    PLAYER.set(PATH, IFACE, "PlaybackStatus", if playing { "Playing" } else { "Paused" });
}

pub fn playing() -> bool {
    with(|s| s.since.is_some())
}

pub fn toggle() {
    with(|s| {
        (s.at, s.since) = (s.now(), if s.since.is_some() { None } else { Some(Instant::now()) });
        match s.since {
            Some(_) => s.ticker.start(slint::TimerMode::Repeated, Duration::from_millis(200), tick),
            None => s.ticker.stop(),
        }
    });
    publish();
}

pub fn skip(by: usize) {
    with(|s| {
        s.song = (s.song + by) % SONGS.len();
        s.go(0);
    });
    publish();
}

fn tick() {
    let (now, length) = with(|s| (s.now(), SONGS[s.song].2 * 1_000_000));
    if now >= length { skip(1) } else { _ = PLAYER.keep(PATH, IFACE, "Position", now) }
}

fn seek(to: i64) {
    with(|s| s.go(to.max(0)));
    PLAYER.keep(PATH, IFACE, "Position", to.max(0));
    PLAYER.signal(PATH, IFACE, "Seeked", &to.max(0));
}

fn called(call: Call) {
    match call.method().as_str() {
        "PlayPause" => toggle(),
        "Next" => skip(1),
        "Previous" => skip(SONGS.len() - 1),
        "SetPosition" => {
            let Some((id, to)) = call.args::<(OwnedObjectPath, i64)>() else { return call.unknown() };
            if id == track().0 {
                seek(to);
            }
        }
        "Seek" => seek(with(|s| s.now()) + call.args::<i64>().unwrap_or(0)),
        _ => return call.unknown(),
    }
    call.reply(&());
}

pub fn start() {
    (0..SONGS.len()).for_each(|song| _ = draw(song));
    PLAYER.start(Does { called, set: |_, _| {} });
    let can = ["CanGoNext", "CanGoPrevious", "CanSeek"].map(|name| (name.to_string(), true.into()));
    PLAYER.add(PATH, IFACE, can.into_iter().chain(props([("Rate", 1.0.into())])).collect());
    publish();
}
