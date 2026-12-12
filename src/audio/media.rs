//! The playing track over MPRIS, in the Media global: which player to show (the playing one,
//! else the one shown last, else the first), its track, cover and position, and its controls.
//! It hears the players on the shared session bus, on the shell's loop; covers are decoded on
//! a thread. A position has no change signal: it is read with the track and after a seek
//! (Seeked), and carried forward at the player's rate, each second while the media panel
//! shows.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use futures_lite::StreamExt;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer, SharedString};
use zbus::{
    Connection,
    zvariant::{ObjectPath, OwnedValue, Value},
};

use crate::core::{bus, ipc, paths, windows, within};

#[derive(Clone, Default, PartialEq)]
struct Track {
    player: String,
    playing: bool,
    title: String,
    /// The artists and the album.
    detail: String,
    art: String,
    trackid: String,
    /// In microseconds, 0 when the player doesn't say.
    length: i64,
    /// Where it was as it was read, in microseconds, and how fast it moves.
    position: i64,
    rate: f64,
    can_previous: bool,
    can_next: bool,
    can_seek: bool,
}

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
/// The cover's largest side once decoded, enough for the media panel on a 2x screen.
const COVER_SIZE: u32 = 320;

/// xesam:artist is a list, though some players send one name.
fn artists(value: Option<&OwnedValue>) -> String {
    match value.map(|v| &**v) {
        Some(Value::Array(a)) => {
            a.iter().filter_map(|v| if let Value::Str(s) = v { Some(s.as_str()) } else { None }).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
        }
        Some(Value::Str(s)) => s.to_string(),
        _ => String::new(),
    }
}

/// The player to show, and its track: the playing one, else the one shown last, else the
/// first.
async fn current(conn: &Connection, last: &str) -> zbus::Result<Track> {
    let mut players: Vec<(String, bool)> = Vec::new();
    let names: Vec<String> = bus::call(conn, bus::DRIVER, bus::DRIVER_PATH, bus::DRIVER, "ListNames", &()).await?;
    for name in names.into_iter().filter(|n| n.starts_with(PREFIX)) {
        let status: String = bus::property(conn, &name, PATH, PLAYER, "PlaybackStatus").await.unwrap_or_default();
        players.push((name, status == "Playing"));
    }
    let chosen = players.iter().find(|p| p.1).or_else(|| players.iter().find(|p| p.0 == last)).or(players.first()).cloned();
    let Some((name, playing)) = chosen else { return Ok(Track::default()) };
    let all = bus::properties(conn, &name, PATH, PLAYER).await?;
    let metadata: bus::Props = bus::get(&all, "Metadata").unwrap_or_default();
    let text = |key| bus::text(&metadata, key).unwrap_or_default();
    let number = |props: &bus::Props, key| props.get(key).and_then(|v| bus::int(v)).unwrap_or(0);
    let detail = [artists(metadata.get("xesam:artist")), text("xesam:album")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    let title = text("xesam:title");
    Ok(Track {
        player: name,
        playing,
        title: if title.is_empty() { "Unknown track".into() } else { title },
        detail,
        art: text("mpris:artUrl"),
        trackid: text("mpris:trackid"),
        length: number(&metadata, "mpris:length").max(0),
        position: number(&all, "Position").max(0),
        rate: bus::get(&all, "Rate").unwrap_or(1.0),
        can_previous: bus::get(&all, "CanGoPrevious").unwrap_or(false),
        can_next: bus::get(&all, "CanGoNext").unwrap_or(false),
        can_seek: bus::get(&all, "CanSeek").unwrap_or(false),
    })
}

struct Mpris {
    conn: Connection,
    shown: RefCell<Track>,
    /// When the shown track's position was read.
    read_at: Cell<Instant>,
    /// A change came since the last read began; and a read runs.
    due: Cell<bool>,
    reading: Cell<bool>,
    /// The media panel shows, and moves the position on each second while it plays.
    panel: Cell<bool>,
    ticker: slint::Timer,
}

type OnPlaying = Rc<dyn Fn(bool)>;

thread_local! {
    static MPRIS: RefCell<Option<Rc<Mpris>>> = const { RefCell::new(None) };
    static PLAYING: Cell<bool> = const { Cell::new(false) };
    static PLAYING_LISTENERS: RefCell<Vec<OnPlaying>> = const { RefCell::new(Vec::new()) };
}

/// Whether there is a player to show, as the media panel needs.
pub fn has_player() -> bool {
    mpris().is_some_and(|m| !m.shown.borrow().player.is_empty())
}

/// Whether any MPRIS media player is currently playing.
pub fn playing() -> bool {
    PLAYING.get()
}

/// Runs `f` whenever media playback starts or stops.
pub fn on_playing_changed(f: impl Fn(bool) + 'static) {
    PLAYING_LISTENERS.with(|l| l.borrow_mut().push(Rc::new(f)));
}

fn mpris() -> Option<Rc<Mpris>> {
    MPRIS.with(|m| m.borrow().clone())
}

fn publish_cover(cover: Image) {
    windows::publish("media.cover", move |w| w.global::<crate::Media>().set_cover(cover.clone()));
}

impl Mpris {
    /// Reads the players again after a change; changes that come while it reads make one
    /// more read, not one each. A read gives up after two seconds, for a hung player.
    fn changed(self: &Rc<Self>) {
        self.due.set(true);
        if self.reading.replace(true) {
            return;
        }
        let this = self.clone();
        let _ = slint::spawn_local(async move {
            while this.due.replace(false) {
                let last = this.shown.borrow().player.clone();
                if let Some(track) = within(Duration::from_secs(2), current(&this.conn, &last)).await {
                    this.show(track.unwrap_or_default());
                }
            }
            this.reading.set(false);
        });
    }

    /// Where the shown track is now, in microseconds.
    fn position(&self) -> i64 {
        let track = self.shown.borrow();
        let moved = if track.playing { (self.read_at.get().elapsed().as_secs_f64() * track.rate * 1e6) as i64 } else { 0 };
        let now = track.position + moved;
        if track.length > 0 { now.min(track.length) } else { now }
    }

    fn publish_position(&self) {
        let seconds = self.position() as f32 / 1e6;
        windows::publish("media.position", move |w| w.global::<crate::Media>().set_position(seconds));
    }

    /// Moves the position on each second while the panel shows a track that plays.
    fn tick(self: &Rc<Self>) {
        if !(self.panel.get() && self.shown.borrow().playing) {
            return self.ticker.stop();
        }
        if !self.ticker.running() {
            let this = Rc::downgrade(self);
            self.ticker.start(slint::TimerMode::Repeated, Duration::from_secs(1), move || {
                if let Some(m) = this.upgrade() {
                    m.publish_position();
                }
            });
        }
    }

    fn show(self: &Rc<Self>, track: Track) {
        self.read_at.set(Instant::now());
        let old = self.shown.replace(track.clone());
        self.publish_position();
        self.tick();
        // Only the position moved: the rest stands.
        let still = |t: &Track| Track { position: 0, ..t.clone() };
        if still(&old) == still(&track) {
            return;
        }
        let available = !track.player.is_empty();
        let (playing, length, can_previous, can_next, can_seek) =
            (track.playing, track.length as f32 / 1e6, track.can_previous, track.can_next, track.can_seek);
        let (title, detail): (SharedString, SharedString) = (track.title.as_str().into(), track.detail.as_str().into());
        if PLAYING.replace(playing) != playing {
            for f in PLAYING_LISTENERS.with(|l| l.borrow().clone()) {
                f(playing);
            }
        }
        windows::publish("media", move |w| {
            let g = w.global::<crate::Media>();
            g.set_available(available);
            g.set_playing(playing);
            g.set_title(title.clone());
            g.set_detail(detail.clone());
            g.set_length(length);
            g.set_can_previous(can_previous);
            g.set_can_next(can_next);
            g.set_can_seek(can_seek && length > 0.0);
        });
        if old.art == track.art {
            return;
        }
        let Some(path) = paths::from_file_url(&track.art) else { return publish_cover(Image::default()) };
        let art = track.art;
        std::thread::spawn(move || {
            // By its bytes: a browser's cover file has no extension.
            let decoded = image::ImageReader::open(&path).and_then(|r| r.with_guessed_format()).ok().and_then(|r| r.decode().ok());
            let cover = decoded.map(|i| i.thumbnail(COVER_SIZE, COVER_SIZE).into_rgba8());
            let cover = cover.map(|i| SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(i.as_raw(), i.width(), i.height()));
            let _ = slint::invoke_from_event_loop(move || {
                // Only the cover of the track still shown.
                if mpris().is_some_and(|m| m.shown.borrow().art == art) {
                    publish_cover(cover.map(Image::from_rgba8).unwrap_or_default());
                }
            });
        });
    }

    /// Calls one of the shown player's methods, as PlayPause.
    fn call(&self, method: &'static str) {
        let (conn, name) = (self.conn.clone(), self.shown.borrow().player.clone());
        if name.is_empty() {
            return;
        }
        let _ = slint::spawn_local(async move {
            let _ = bus::tell(&conn, &name, PATH, PLAYER, method, &()).await;
        });
    }

    /// Moves the shown track to `seconds`, at once on screen: by its track id, which keeps a
    /// seek meant for one track off the next, else by the distance.
    fn seek(&self, seconds: f32) {
        let track = self.shown.borrow().clone();
        if track.player.is_empty() || !track.can_seek || track.length <= 0 {
            return;
        }
        let target = ((seconds.max(0.0) as f64 * 1e6) as i64).min(track.length);
        let from = self.position();
        self.shown.borrow_mut().position = target;
        self.read_at.set(Instant::now());
        self.publish_position();
        let conn = self.conn.clone();
        let _ = slint::spawn_local(async move {
            let _ = match ObjectPath::try_from(track.trackid.as_str()) {
                Ok(id) if !track.trackid.ends_with("/NoTrack") => bus::tell(&conn, &track.player, PATH, PLAYER, "SetPosition", &(id, target)).await,
                _ => bus::tell(&conn, &track.player, PATH, PLAYER, "Seek", &(target - from)).await,
            };
        });
    }

    /// What "msg media" answers.
    fn describe(&self) -> String {
        let track = self.shown.borrow();
        if track.player.is_empty() {
            return "nothing playing".to_string();
        }
        let state = if track.playing { "playing" } else { "paused" };
        let at = format!("{}/{}", self.position() / 1_000_000, track.length / 1_000_000);
        format!("{state}: {} · {} ({at} s) on {}", track.title, track.detail, track.player.trim_start_matches(PREFIX))
    }
}

async fn follow() -> zbus::Result<()> {
    let conn = bus::session().await?;
    let changes = bus::signals(&conn, |r| bus::changes(r.path(PATH)?)).await?;
    let seeks = bus::signals(&conn, |r| r.path(PATH)?.interface(PLAYER)?.member("Seeked")).await?;
    let owners = bus::signals(&conn, |r| bus::owners(r)?.arg0ns(PREFIX.trim_end_matches('.'))).await?;
    let mpris = Rc::new(Mpris {
        conn,
        shown: RefCell::default(),
        read_at: Cell::new(Instant::now()),
        due: Cell::new(false),
        reading: Cell::new(false),
        panel: Cell::new(crate::bar::panels::showing() == "media"),
        ticker: slint::Timer::default(),
    });
    MPRIS.set(Some(mpris.clone()));
    mpris.changed();
    // Signals are taken as they come, whatever a read waits on: zbus stops reading the
    // socket while a stream's queue is full, which would hold the read's replies too.
    let mut signals = changes.or(seeks).or(owners);
    while signals.next().await.is_some() {
        mpris.changed();
    }
    Ok(())
}

/// Follows the players into the Media global, answers its controls, and "msg media".
pub fn start() {
    windows::publish("media.actions", |w| {
        let g = w.global::<crate::Media>();
        g.on_toggle(|| {
            if let Some(m) = mpris() {
                m.call("PlayPause")
            }
        });
        g.on_previous(|| {
            if let Some(m) = mpris() {
                m.call("Previous")
            }
        });
        g.on_next(|| {
            if let Some(m) = mpris() {
                m.call("Next")
            }
        });
        g.on_seek(|seconds| {
            if let Some(m) = mpris() {
                m.seek(seconds)
            }
        });
    });
    // Shown, the panel reads the position afresh and moves it on.
    crate::bar::panels::register("media", |shown| {
        if let Some(m) = mpris() {
            m.panel.set(shown);
            if shown {
                m.changed();
            }
            m.tick();
        }
    });
    ipc::register("media", "[toggle|next|previous]", |args| {
        let Some(m) = mpris() else { return "no session bus".to_string() };
        let method = match args {
            "" => return m.describe(),
            "toggle" => "PlayPause",
            "next" => "Next",
            "previous" => "Previous",
            _ => return "usage: [toggle|next|previous]".to_string(),
        };
        m.call(method);
        "ok".to_string()
    });
    let _ = slint::spawn_local(async {
        if let Err(e) = follow().await {
            eprintln!("speshell: MPRIS: {e}");
        }
    });
}
