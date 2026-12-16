//! The playing track over MPRIS: selects the playing player (else the last shown, else the
//! first), decodes album art off-thread, and steps position while the media panel is open.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use futures_lite::StreamExt;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer, SharedString};
use zbus::{
    Connection,
    zvariant::{ObjectPath, OwnedValue, Value},
};

use crate::core::{Coalesce, Listeners, bus, ipc, paths, windows, within};

#[derive(Clone, Default, PartialEq)]
struct Track {
    player: String,
    playing: bool,
    title: String,
    detail: String,
    art: String,
    trackid: String,
    length: i64,
    position: i64,
    rate: f64,
    can_previous: bool,
    can_next: bool,
    can_seek: bool,
}

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const COVER_SIZE: u32 = 320;
const PLAYER_TIMEOUT: Duration = Duration::from_millis(500);

struct State {
    conn: Option<Connection>,
    shown: Track,
    read_at: Instant,
    coalesce: Coalesce,
    panel: bool,
    playing: bool,
    ticker: slint::Timer,
}

impl Default for State {
    fn default() -> Self {
        Self {
            conn: None,
            shown: Track::default(),
            read_at: Instant::now(),
            coalesce: Coalesce::default(),
            panel: false,
            playing: false,
            ticker: slint::Timer::default(),
        }
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static PLAYING_LISTENERS: Listeners<dyn Fn(bool)> = Listeners::new();
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

pub fn has_player() -> bool {
    STATE.with(|s| !s.borrow().shown.player.is_empty())
}

pub fn playing() -> bool {
    STATE.with(|s| s.borrow().playing)
}

pub fn on_playing_changed(f: impl Fn(bool) + 'static) {
    PLAYING_LISTENERS.with(|l| l.add(Rc::new(f)));
}

fn artists(value: Option<&OwnedValue>) -> String {
    match value.map(|v| &**v) {
        Some(Value::Array(a)) => {
            a.iter().filter_map(|v| if let Value::Str(s) = v { Some(s.as_str()) } else { None }).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
        }
        Some(Value::Str(s)) => s.to_string(),
        _ => String::new(),
    }
}

/// Picks the best responsive player (playing > last shown > first), falling back to the
/// next player if one hangs or fails `GetAll`.
async fn current(conn: &Connection, last: &str) -> zbus::Result<Track> {
    let names: Vec<String> = bus::call(conn, bus::DRIVER, bus::DRIVER_PATH, bus::DRIVER, "ListNames", &()).await?;
    let mut players: Vec<(String, bool)> = Vec::new();
    for name in names.into_iter().filter(|n| n.starts_with(PREFIX)) {
        let status: String = within(PLAYER_TIMEOUT, bus::property(conn, &name, PATH, PLAYER, "PlaybackStatus")).await.and_then(Result::ok).unwrap_or_default();
        players.push((name, status == "Playing"));
    }
    players.sort_by_key(|(name, playing)| (!*playing, name != last));
    for (name, playing) in players {
        let Some(Ok(all)) = within(PLAYER_TIMEOUT, bus::properties(conn, &name, PATH, PLAYER)).await else { continue };
        let metadata: bus::Props = bus::get(&all, "Metadata").unwrap_or_default();
        let text = |key| bus::text(&metadata, key).unwrap_or_default();
        let number = |props: &bus::Props, key| props.get(key).and_then(|v| bus::int(v)).unwrap_or(0);
        let detail = [artists(metadata.get("xesam:artist")), text("xesam:album")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        let title = text("xesam:title");
        return Ok(Track {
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
        });
    }
    Ok(Track::default())
}

fn position(s: &State) -> i64 {
    let moved = if s.shown.playing { (s.read_at.elapsed().as_secs_f64() * s.shown.rate * 1e6) as i64 } else { 0 };
    let now = s.shown.position + moved;
    if s.shown.length > 0 { now.min(s.shown.length) } else { now }
}

fn publish_position() {
    let seconds = STATE.with(|s| position(&s.borrow())) as f32 / 1e6;
    windows::publish("media.position", move |w| w.global::<crate::Media>().set_position(seconds));
}

fn publish_cover(cover: Image) {
    windows::publish("media.cover", move |w| w.global::<crate::Media>().set_cover(cover.clone()));
}

fn sync_ticker() {
    with(|s| {
        if s.panel && s.shown.playing {
            if !s.ticker.running() {
                s.ticker.start(slint::TimerMode::Repeated, Duration::from_secs(1), publish_position);
            }
        } else {
            s.ticker.stop();
        }
    });
}

fn show(track: Track) {
    let (old, playing_changed) = with(|s| {
        s.read_at = Instant::now();
        let old = std::mem::replace(&mut s.shown, track.clone());
        let playing_changed = std::mem::replace(&mut s.playing, track.playing) != track.playing;
        (old, playing_changed)
    });
    publish_position();
    sync_ticker();
    let still = |t: &Track| Track { position: 0, ..t.clone() };
    if still(&old) == still(&track) {
        return;
    }
    let available = !track.player.is_empty();
    let (playing, length, can_previous, can_next, can_seek) = (track.playing, track.length as f32 / 1e6, track.can_previous, track.can_next, track.can_seek);
    let (title, detail): (SharedString, SharedString) = (track.title.as_str().into(), track.detail.as_str().into());
    if playing_changed {
        PLAYING_LISTENERS.with(|l| l.each(|f| f(playing)));
    }
    windows::publish("media", move |w| {
        crate::slint_set!(w.global::<crate::Media>(),
            set_available => available, set_playing => playing, set_title => title.clone(), set_detail => detail.clone(),
            set_length => length, set_can_previous => can_previous, set_can_next => can_next, set_can_seek => can_seek && length > 0.0,
        );
    });
    if old.art == track.art {
        return;
    }
    let Some(path) = paths::from_file_url(&track.art) else { return publish_cover(Image::default()) };
    let art = track.art;
    std::thread::spawn(move || {
        let decoded = image::ImageReader::open(&path).and_then(|r| r.with_guessed_format()).ok().and_then(|r| r.decode().ok());
        let cover = decoded.map(|i| i.thumbnail(COVER_SIZE, COVER_SIZE).into_rgba8());
        let cover = cover.map(|i| SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(i.as_raw(), i.width(), i.height()));
        let _ = slint::invoke_from_event_loop(move || {
            if STATE.with(|s| s.borrow().shown.art == art) {
                publish_cover(cover.map(Image::from_rgba8).unwrap_or_default());
            }
        });
    });
}

fn changed() {
    with(|s| {
        s.coalesce.run(async || {
            if let Some((conn, last)) = with(|s| Some((s.conn.clone()?, s.shown.player.clone())))
                && let Ok(track) = current(&conn, &last).await
            {
                show(track);
            }
        })
    });
}

fn call(method: &'static str) {
    let Some((conn, name)) = STATE.with(|s| {
        let s = s.borrow();
        (!s.shown.player.is_empty()).then(|| Some((s.conn.clone()?, s.shown.player.clone()))).flatten()
    }) else {
        return;
    };
    let _ = slint::spawn_local(async move {
        let _ = bus::tell(&conn, &name, PATH, PLAYER, method, &()).await;
    });
}

fn seek(seconds: f32) {
    let Some((conn, track, from, target)) = with(|s| {
        if s.shown.player.is_empty() || !s.shown.can_seek || s.shown.length <= 0 {
            return None;
        }
        let target = ((seconds.max(0.0) as f64 * 1e6) as i64).min(s.shown.length);
        let from = position(s);
        s.shown.position = target;
        s.read_at = Instant::now();
        Some((s.conn.clone()?, s.shown.clone(), from, target))
    }) else {
        return;
    };
    publish_position();
    let _ = slint::spawn_local(async move {
        let _ = match ObjectPath::try_from(track.trackid.as_str()) {
            Ok(id) if !track.trackid.ends_with("/NoTrack") => bus::tell(&conn, &track.player, PATH, PLAYER, "SetPosition", &(id, target)).await,
            _ => bus::tell(&conn, &track.player, PATH, PLAYER, "Seek", &(target - from)).await,
        };
    });
}

fn describe() -> String {
    STATE.with(|s| {
        let s = s.borrow();
        if s.conn.is_none() {
            return "no session bus".into();
        }
        if s.shown.player.is_empty() {
            return "nothing playing".into();
        }
        let state = if s.shown.playing { "playing" } else { "paused" };
        let at = format!("{}/{}", position(&s) / 1_000_000, s.shown.length / 1_000_000);
        format!("{state}: {} · {} ({at} s) on {}", s.shown.title, s.shown.detail, s.shown.player.trim_start_matches(PREFIX))
    })
}

async fn follow() -> zbus::Result<()> {
    let conn = bus::session().await?;
    let changes = bus::signals(&conn, |r| bus::changes(r.path(PATH)?)).await?;
    let seeks = bus::signals(&conn, |r| r.path(PATH)?.interface(PLAYER)?.member("Seeked")).await?;
    let owners = bus::signals(&conn, |r| bus::owners(r)?.arg0ns(PREFIX.trim_end_matches('.'))).await?;
    with(|s| {
        s.conn = Some(conn);
        s.panel = crate::bar::panels::showing() == "media";
    });
    changed();
    let mut signals = changes.or(seeks).or(owners);
    while signals.next().await.is_some() {
        changed();
    }
    Ok(())
}

pub fn start() {
    windows::publish("media.actions", |w| {
        crate::slint_set!(w.global::<crate::Media>(),
            on_toggle => || call("PlayPause"), on_previous => || call("Previous"), on_next => || call("Next"), on_seek => seek,
        );
    });
    crate::bar::panels::register("media", |shown| {
        with(|s| s.panel = shown);
        if shown {
            changed();
        }
        sync_ticker();
    });
    ipc::register("media", "[toggle|next|previous]", |args| {
        let method = match args {
            "" => return describe(),
            "toggle" => "PlayPause",
            "next" => "Next",
            "previous" => "Previous",
            _ => return "usage: [toggle|next|previous]".into(),
        };
        call(method);
        "ok".into()
    });
    let _ = slint::spawn_local(async {
        if let Err(e) = follow().await {
            eprintln!("speshell: MPRIS: {e}");
        }
    });
}
