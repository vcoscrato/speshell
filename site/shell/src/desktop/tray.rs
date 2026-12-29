//! The apps that stay in the system tray: the music player, and the documentation.
use std::{collections::HashMap, fs};

use zbus::zvariant::Value;

use super::{
    bus::{self, Call, Does, Props, Service, path, props},
    player, soon,
};
use crate::platform::host;

const MUSIC: Service = Service { name: "org.kde.StatusNotifierItem-1-1", manager: "" };
const DOCS: Service = Service { name: "org.kde.StatusNotifierItem-2-1", manager: "" };
const PATH: &str = "/StatusNotifierItem";
const IFACE: &str = "org.kde.StatusNotifierItem";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";

const ICONS: [(&str, &str); 2] = [
    (
        "tray-music",
        r##"<circle cx="16" cy="16" r="14" fill="#eb6f92"/><path d="M13 21V10l9-2v11" fill="none" stroke="#fff" stroke-width="2.4" stroke-linejoin="round"/><circle cx="10.8" cy="21" r="2.8" fill="#fff"/><circle cx="19.8" cy="19" r="2.8" fill="#fff"/>"##,
    ),
    (
        "tray-docs",
        r##"<rect x="5" y="2" width="22" height="28" rx="4" fill="#3b82f6"/><path d="M10 10h12M10 16h12M10 22h7" stroke="#fff" stroke-width="2.4" stroke-linecap="round"/>"##,
    ),
];

/// A menu, by its entries' numbers and labels.
fn menu(call: &Call, entries: &[(i32, &str)]) {
    let entry = |(id, label): &(i32, &str)| Value::new((*id, HashMap::from([("label".to_string(), Value::from(label.to_string()))]), Vec::<Value>::new()));
    call.reply(&(0u32, (0i32, HashMap::<String, Value>::new(), entries.iter().map(entry).collect::<Vec<_>>())));
}

/// Answers for an app: what a click on its icon does, its menu, and what the entries of that do.
fn answer(call: Call, clicked: fn(), entries: &[(i32, &str)], chosen: fn(i32)) {
    match call.method().as_str() {
        "GetLayout" => return menu(&call, entries),
        "AboutToShow" => return call.reply(&false),
        "Introspect" => return call.reply(&""),
        "Activate" => clicked(),
        "Event" => {
            let Some((id, _, _, _)) = call.args::<(i32, String, zbus::zvariant::OwnedValue, u32)>() else { return call.unknown() };
            chosen(id);
        }
        "SecondaryActivate" | "Scroll" => {}
        _ => return call.unknown(),
    }
    call.reply(&());
}

fn music(call: Call) {
    let entries = [(1, if player::playing() { "Pause" } else { "Play" }), (2, "Next song")];
    answer(call, player::toggle, &entries, |id| if id == 1 { player::toggle() } else { player::skip(1) });
}

fn read() {
    host().run(vec!["xdg-open".into(), "https://speshell.vcoscrato.com/docs".into()]);
}

fn docs(call: Call) {
    answer(call, read, &[(1, "Read the documentation")], |_| read());
}

fn about(title: &'static str, icon: &'static str) -> Props {
    props([
        ("Id", title.into()),
        ("Title", title.into()),
        ("Status", "Active".into()),
        ("IconName", icon.into()),
        ("ItemIsMenu", false.into()),
        ("Menu", path(PATH).into_inner().into()),
    ])
}

/// They come once the shell has a tray for them.
fn join() {
    if !bus::has(WATCHER) {
        return soon(300, join);
    }
    for app in [MUSIC, DOCS] {
        app.call(WATCHER, "/StatusNotifierWatcher", "RegisterStatusNotifierItem", &(app.name,));
    }
}

pub fn start() {
    for (name, drawn) in ICONS {
        let _ = fs::write(
            format!("/usr/share/icons/{name}.svg"),
            format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32">{drawn}</svg>"##),
        );
    }
    MUSIC.start(Does { called: music, set: |_, _| {} });
    DOCS.start(Does { called: docs, set: |_, _| {} });
    MUSIC.add(PATH, IFACE, about("Music", "tray-music"));
    DOCS.add(PATH, IFACE, about("Docs", "tray-docs"));
    join();
}
