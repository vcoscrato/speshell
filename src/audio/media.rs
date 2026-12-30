//! The playing track over MPRIS: selects the playing player (else the last shown, else the
//! first), decodes album art off-thread, and steps position while the media panel is open.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use futures_lite::StreamExt;
use slint::Image;
use zbus::{
    Connection,
    zvariant::{ObjectPath, OwnedValue, Value},
};

use crate::bar::panels;
use crate::core::{Coalesce, Listeners, all, bus, ipc, paths, pictures, windows, within};
use crate::launcher::Ask;
use crate::{MediaState, PanelName};

#[derive(Default, PartialEq)]
struct Track {
    player: String,
    trackid: String,
    art: String,
    /// In µs, as MPRIS counts.
    length: i64,
    rate: f64,
    view: MediaState,
}

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const COVER_SIZE: u32 = 320;
const PLAYER_TIMEOUT: Duration = Duration::from_millis(500);

struct State {
    conn: Option<Connection>,
    shown: Track,
    /// Where the track was, in µs, and when.
    position: i64,
    read_at: Instant,
    coalesce: Coalesce,
    panel: bool,
    ticker: slint::Timer,
}

impl Default for State {
    fn default() -> Self {
        Self {
            conn: None,
            shown: Track::default(),
            position: 0,
            read_at: Instant::now(),
            coalesce: Coalesce::default(),
            panel: false,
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

pub const PANEL: panels::Panel = panels::Panel {
    name: PanelName::Media,
    id: "media",
    title: "Now playing",
    icon: "media",
    description: "Playback and track controls",
    words: "media music video playback",
    available: || with(|s| !s.shown.player.is_empty()),
    shown,
};

fn shown(shown: bool) {
    with(|s| s.panel = shown);
    if shown {
        changed();
    }
    sync_ticker();
}

pub fn playing() -> bool {
    STATE.with(|s| s.borrow().shown.view.playing)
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

/// The track of the best player that has one and answers in time (playing, then the last shown, then the
/// first) and the position in it.
async fn current(conn: &Connection, last: &str) -> zbus::Result<(Track, i64)> {
    let names: Vec<String> = bus::call(conn, bus::DRIVER, bus::DRIVER_PATH, bus::DRIVER, "ListNames", &()).await?;
    let ask = async |name: String| {
        let all = within(PLAYER_TIMEOUT, bus::properties(conn, &name, PATH, PLAYER)).await?.ok()?;
        let metadata: bus::Props = bus::get(&all, "Metadata").unwrap_or_default();
        let status = bus::text(&all, "PlaybackStatus").unwrap_or_default();
        // A browser keeps its player when the page with the video is gone.
        let empty = status == "Stopped" && (bus::text(&metadata, "xesam:title").is_none_or(|t| t.is_empty()) || !bus::get(&all, "CanPlay").unwrap_or(true));
        (!empty).then_some((name, status == "Playing", all, metadata))
    };
    let players = all(names.into_iter().filter(|n| n.starts_with(PREFIX)).map(ask)).await;
    let Some((player, playing, all, metadata)) = players.into_iter().flatten().min_by_key(|(name, playing, ..)| (!playing, name != last)) else {
        return Ok(Default::default());
    };
    let text = |key| bus::text(&metadata, key).unwrap_or_default();
    let number = |props: &bus::Props, key| props.get(key).and_then(|v| bus::int(v)).unwrap_or(0).max(0);
    let can = |key| bus::get(&all, key).unwrap_or(false);
    // Some players leave these out, and can.
    let can_unless_said = |key| bus::get(&all, key).unwrap_or(true);
    let detail = [artists(metadata.get("xesam:artist")), text("xesam:album")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    let (title, length) = (text("xesam:title"), number(&metadata, "mpris:length"));
    let view = MediaState {
        available: true,
        playing,
        title: if title.is_empty() { "Unknown track".into() } else { title.into() },
        detail: detail.into(),
        length: length as f32 / 1e6,
        can_toggle: can_unless_said("CanControl") && can_unless_said(if playing { "CanPause" } else { "CanPlay" }),
        can_previous: can("CanGoPrevious"),
        can_next: can("CanGoNext"),
        can_seek: can("CanSeek") && length > 0,
    };
    let (trackid, art, rate) = (text("mpris:trackid"), text("mpris:artUrl"), bus::get(&all, "Rate").unwrap_or(1.0));
    Ok((Track { player, trackid, art, length, rate, view }, number(&all, "Position")))
}

fn position(s: &State) -> i64 {
    let moved = if s.shown.view.playing { (s.read_at.elapsed().as_secs_f64() * s.shown.rate * 1e6) as i64 } else { 0 };
    let now = s.position + moved;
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
        if s.panel && s.shown.view.playing {
            if !s.ticker.running() {
                s.ticker.start(slint::TimerMode::Repeated, Duration::from_secs(1), publish_position);
            }
        } else {
            s.ticker.stop();
        }
    });
}

fn show((track, position): (Track, i64)) {
    let changed = with(|s| {
        (s.position, s.read_at) = (position, Instant::now());
        (s.shown != track).then(|| {
            let old = std::mem::replace(&mut s.shown, track);
            (old, s.shown.view.clone(), s.shown.art.clone())
        })
    });
    publish_position();
    sync_ticker();
    let Some((old, view, art)) = changed else { return };
    if old.view.playing != view.playing {
        PLAYING_LISTENERS.with(|l| l.each(|f| f(view.playing)));
    }
    windows::publish("media", move |w| w.global::<crate::Media>().set_state(view.clone()));
    if old.art == art {
        return;
    }
    let Some(path) = paths::from_file_url(&art) else { return publish_cover(Image::default()) };
    let _ = slint::spawn_local(async move {
        let cover = pictures::within(path, COVER_SIZE, COVER_SIZE).await;
        if STATE.with(|s| s.borrow().shown.art == art) {
            publish_cover(cover.map(Image::from_rgba8).unwrap_or_default());
        }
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

/// What the launcher finds of the player, if there is one.
pub fn asks() -> Vec<Ask> {
    let track = with(|s| s.shown.view.clone());
    let (does, icon) = if track.playing { ("Pause", "media-pause") } else { ("Play", "media-play") };
    let controls = [
        (track.can_toggle, icon, does, does, "PlayPause"),
        (track.can_next, "media-next", "Next track", "Skip", "Next"),
        (track.can_previous, "media-previous", "Previous track", "Go back", "Previous"),
    ];
    let ask = |(_, icon, title, does, method)| {
        let press = move || {
            call(method);
            Ok(())
        };
        Ask::new(icon, title, does, press).about(track.title.as_str()).words("play pause song music media")
    };
    controls.into_iter().filter(|(can, ..)| *can).map(ask).collect()
}

fn seek(seconds: f32) {
    let Some((conn, player, trackid, from, target)) = with(|s| {
        if !s.shown.view.can_seek {
            return None;
        }
        let target = ((seconds.max(0.0) as f64 * 1e6) as i64).min(s.shown.length);
        let from = position(s);
        (s.position, s.read_at) = (target, Instant::now());
        Some((s.conn.clone()?, s.shown.player.clone(), s.shown.trackid.clone(), from, target))
    }) else {
        return;
    };
    publish_position();
    let _ = slint::spawn_local(async move {
        let _ = match ObjectPath::try_from(trackid.as_str()) {
            Ok(id) if !trackid.ends_with("/NoTrack") => bus::tell(&conn, &player, PATH, PLAYER, "SetPosition", &(id, target)).await,
            _ => bus::tell(&conn, &player, PATH, PLAYER, "Seek", &(target - from)).await,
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
        let state = if s.shown.view.playing { "playing" } else { "paused" };
        let at = format!("{}/{}", position(&s) / 1_000_000, s.shown.length / 1_000_000);
        format!("{state}: {} · {} ({at} s) on {}", s.shown.view.title, s.shown.view.detail, s.shown.player.trim_start_matches(PREFIX))
    })
}

async fn follow() -> zbus::Result<()> {
    let conn = bus::session().await?;
    let changes = bus::signals(&conn, |r| bus::changes(r.path(PATH)?)).await?;
    let seeks = bus::signals(&conn, |r| r.path(PATH)?.interface(PLAYER)?.member("Seeked")).await?;
    let owners = bus::signals(&conn, |r| bus::owners(r)?.arg0ns(PREFIX.trim_end_matches('.'))).await?;
    with(|s| s.conn = Some(conn));
    changed();
    let mut signals = changes.or(seeks).or(owners);
    while signals.next().await.is_some() {
        changed();
    }
    Ok(())
}

pub const COMMAND: ipc::Command = ipc::Command::new("media", "[toggle | next | previous]", |args| {
    let method = match args {
        "" => return Some(describe()),
        "toggle" => "PlayPause",
        "next" => "Next",
        "previous" => "Previous",
        _ => return None,
    };
    call(method);
    Some("ok".into())
});

pub fn start() {
    windows::publish("media.actions", |w| {
        crate::slint_set!(w.global::<crate::Media>(),
            on_toggle => || call("PlayPause"), on_previous => || call("Previous"), on_next => || call("Next"), on_seek => seek,
        );
    });
    let _ = slint::spawn_local(async {
        if let Err(e) = follow().await {
            eprintln!("speshell: MPRIS: {e}");
        }
    });
}
