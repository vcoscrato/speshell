//! The volume of each app that has sound open: its streams to the server, taken as one.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use pulseaudio::protocol::{self as pa, Command, Prop};
use slint::{Image, VecModel};

use super::sound::{ask, at_percent, percent};
use crate::AudioApp;
use crate::core::icon_theme;
use crate::launcher::apps;

/// Twice the size a row shows, for sharp icons on a scaled display.
const ICON_PX: u32 = 36;

struct Stream {
    index: u32,
    app: String,
    /// What it calls the app.
    label: String,
    volume: pa::ChannelVolume,
    muted: bool,
}

/// The name and the icon of an app that is installed.
struct Face {
    label: String,
    icon: Image,
}

#[derive(Default)]
struct State {
    streams: Vec<Stream>,
    /// By app, of those found so far.
    faces: HashMap<String, Face>,
    list: Rc<VecModel<AudioApp>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// The names an app goes by in a stream's properties, first the one that tells it from the others, and the one
/// to show when it isn't among the installed apps. None for a stream that is no app's, or only a chime.
fn names(props: &pa::Props) -> Option<(Vec<String>, String)> {
    let text = |value: Option<&[u8]>| {
        let text = String::from_utf8_lossy(value?).trim_end_matches('\0').trim().to_string();
        (!text.is_empty()).then_some(text)
    };
    let prop = |prop| text(props.get(prop));
    if prop(Prop::MediaRole).is_some_and(|role| matches!(role.to_lowercase().as_str(), "event" | "notification")) {
        return None;
    }
    // These run many apps.
    let binary = prop(Prop::ApplicationProcessBinary).filter(|b| !["wine", "electron", "python", "java", "gjs"].iter().any(|r| b.starts_with(r)));
    let name = prop(Prop::ApplicationName).map(|n| n.strip_prefix("PipeWire ALSA [").and_then(|n| n.strip_suffix(']')).map(str::to_string).unwrap_or(n));
    // These are what a toolkit calls every app that uses it.
    let name = name.filter(|n| binary.is_none() || !["SDL Application", "WEBRTC VoiceEngine", "Chromium"].contains(&n.as_str()));
    let sandboxed = text(props.get_bytes(c"pipewire.access.portal.app_id"));
    let label = name.clone().or(binary.clone());
    let names: Vec<String> = [sandboxed, binary, prop(Prop::ApplicationId), name, prop(Prop::ApplicationIconName)].into_iter().flatten().collect();
    let label = label.or(names.first().cloned())?;
    // Holds a silent stream open for as long as the session lasts.
    (!names.iter().any(|n| n.starts_with("speech-dispatcher"))).then_some((names, label))
}

/// Takes in the streams as the server has them now.
pub(super) fn read(infos: &[pa::SinkInputInfo]) {
    let mut new = Vec::new();
    with(|s| {
        let known: Vec<(u32, String)> = s.streams.drain(..).map(|s| (s.index, s.app)).collect();
        for info in infos.iter().filter(|i| i.has_volume && i.volume_writable) {
            let Some((names, label)) = names(&info.props) else { continue };
            s.streams.push(Stream { index: info.index, app: names[0].clone(), label, volume: info.cvolume, muted: info.muted });
            let new_here = !known.iter().any(|(index, app)| *index == info.index && *app == names[0]);
            if new_here && !s.faces.contains_key(&names[0]) {
                new.push(names);
            }
        }
    });
    publish();
    if !new.is_empty() {
        let _ = slint::spawn_local(find(new));
    }
}

/// Looks for apps among those installed, by the names each goes by.
async fn find(new: Vec<Vec<String>>) {
    let installed = apps::current().await;
    for names in new {
        let Some(app) = names.iter().find_map(|name| apps::match_entry(&installed, name)).map(|i| &installed[i]) else { continue };
        let icon = app.icon.clone();
        let icon = blocking::unblock(move || icon_theme::load(&icon, ICON_PX, None, ICON_PX)).await;
        let icon = icon.and_then(icon_theme::Decoded::into_image).unwrap_or_default();
        with(|s| s.faces.insert(names[0].clone(), Face { label: app.name.clone(), icon }));
        publish();
    }
}

fn publish() {
    let (list, rows) = with(|s| {
        let mut rows: Vec<AudioApp> = Vec::new();
        for stream in &s.streams {
            let volume = percent(&stream.volume) as f32;
            if let Some(row) = rows.iter_mut().find(|r| r.key == stream.app.as_str()) {
                row.volume = row.volume.max(volume);
                row.muted &= stream.muted;
            } else {
                let face = s.faces.get(&stream.app);
                let label = face.map_or(&stream.label, |f| &f.label).into();
                let icon = face.map(|f| f.icon.clone()).unwrap_or_default();
                rows.push(AudioApp { key: stream.app.as_str().into(), label, icon, volume, muted: stream.muted });
            }
        }
        rows.sort_by_cached_key(|r| (r.label.to_lowercase(), r.key.clone()));
        (s.list.clone(), rows)
    });
    crate::components::sync_rows(&list, rows);
}

pub(super) fn list() -> Rc<VecModel<AudioApp>> {
    with(|s| s.list.clone())
}

fn mute(stream: &mut Stream, mute: bool) {
    stream.muted = mute;
    ask(&Command::SetSinkInputMute(pa::SetStreamMuteParams { index: stream.index, mute }));
}

pub(super) fn set_volume(app: &str, percent: i32) {
    with(|s| {
        for stream in s.streams.iter_mut().filter(|s| s.app == app) {
            stream.volume = at_percent(&stream.volume, percent);
            ask(&Command::SetSinkInputVolume(pa::SetStreamVolumeParams { index: stream.index, volume: stream.volume }));
            if percent > 0 && stream.muted {
                mute(stream, false);
            }
        }
    });
    publish();
}

pub(super) fn toggle_mute(app: &str) {
    with(|s| {
        let of_app = |s: &&mut Stream| s.app == app;
        let on = !s.streams.iter_mut().filter(of_app).all(|s| s.muted);
        s.streams.iter_mut().filter(of_app).for_each(|s| mute(s, on));
    });
    publish();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_an_app_by_what_tells_it_from_others() {
        let named = |pairs: &[(Prop, &std::ffi::CStr)]| {
            let mut props = pa::Props::new();
            pairs.iter().for_each(|(prop, value)| props.set(*prop, *value));
            names(&props)
        };
        let (name, binary) = (Prop::ApplicationName, Prop::ApplicationProcessBinary);
        assert_eq!(named(&[(name, c"WEBRTC VoiceEngine"), (binary, c"Discord")]).unwrap(), (vec!["Discord".into()], "Discord".into()));
        assert_eq!(named(&[(name, c"Orca"), (binary, c"orca-ide")]).unwrap(), (vec!["orca-ide".into(), "Orca".into()], "Orca".into()));
        assert_eq!(named(&[(name, c"Hades.exe"), (binary, c"wine64-preloader")]).unwrap(), (vec!["Hades.exe".into()], "Hades.exe".into()));
        assert_eq!(named(&[(name, c"obsidian"), (binary, c"electron39")]).unwrap(), (vec!["obsidian".into()], "obsidian".into()));
        assert_eq!(named(&[(name, c"PipeWire ALSA [aplay]")]).unwrap(), (vec!["aplay".into()], "aplay".into()));
        assert_eq!(named(&[(name, c"pw-play"), (Prop::MediaRole, c"Notification")]), None);
        assert_eq!(named(&[]), None);
    }
}
