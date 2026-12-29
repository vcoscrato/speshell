//! The page as Hyprland: it says which windows and workspaces there are, and is asked to change them.
use std::{cell::RefCell, collections::HashMap, io::Write, os::unix::net::UnixStream};

use async_io::Async;
use futures_lite::AsyncReadExt;
use serde::Deserialize;
use serde_json::{Value, json};

use super::still_here;
use crate::platform::{self, OUTPUT, host};

#[derive(Deserialize)]
struct Window {
    id: String,
    app_id: String,
    title: String,
    workspace: i32,
}

#[derive(Deserialize)]
struct Space {
    id: i32,
    active: bool,
    title: String,
}

/// What the page tells: the windows, the most recently focused first, and the workspaces.
#[derive(Default, Deserialize)]
struct Desk {
    windows: Vec<Window>,
    workspaces: Vec<Space>,
}

thread_local! {
    static DESK: RefCell<Desk> = RefCell::default();
    static LISTENERS: RefCell<Vec<UnixStream>> = const { RefCell::new(Vec::new()) };
}

pub fn tell(desk: &str) {
    let desk: Desk = serde_json::from_str(desk).expect("the desk");
    let active = desk.workspaces.iter().find(|w| w.active).map_or(1, |w| w.id);
    let news = format!("focusedmon>>{OUTPUT},{active}\n");
    DESK.set(desk);
    LISTENERS.with_borrow_mut(|l| l.retain_mut(|to| to.write_all(news.as_bytes()).is_ok()));
}

fn monitors(desk: &Desk) -> Value {
    let scale = platform::scale_of(OUTPUT);
    let (w, h) = platform::screen_size(None);
    let [w, h] = [w, h].map(|side| (f64::from(side) * scale).round() as i64);
    let active = desk.workspaces.iter().find(|w| w.active).map_or(1, |w| w.id);
    json!([{
        "id": 0, "name": OUTPUT, "model": "Your browser", "focused": true, "width": w, "height": h, "refreshRate": 60.0,
        "availableModes": [format!("{w}x{h}@60.00Hz")], "scale": scale, "mirrorOf": "none", "activeWorkspace": { "id": active, "name": active.to_string() },
    }])
}

fn answer(asked: &str) -> String {
    match asked {
        "j/monitors" | "j/monitors all" => DESK.with_borrow(monitors).to_string(),
        "j/workspaces" => DESK.with_borrow(|desk| {
            let windows = |id| desk.windows.iter().filter(|w| w.workspace == id).count();
            let space =
                |w: &Space| json!({ "id": w.id, "name": w.id.to_string(), "monitor": OUTPUT, "windows": windows(w.id), "lastwindowtitle": w.title });
            Value::from_iter(desk.workspaces.iter().map(space)).to_string()
        }),
        "j/clients" => DESK.with_borrow(|desk| {
            let client = |(n, w): (usize, &Window)| {
                json!({
                    "address": w.id, "mapped": true, "workspace": { "id": w.workspace, "name": w.workspace.to_string() }, "class": w.app_id, "title": w.title,
                    "focusHistoryID": n,
                })
            };
            Value::from_iter(desk.windows.iter().enumerate().map(client)).to_string()
        }),
        "j/workspacerules" => "[]".into(),
        "j/getoption general:gaps_out" => json!({ "css": "0 0 0 0" }).to_string(),
        "j/devices" => json!({ "mice": [], "keyboards": [{ "main": true, "layout": "us", "active_keymap": "English (US)" }] }).to_string(),
        "/dispatch hl.dsp.exit()" => {
            still_here();
            "ok".into()
        }
        _ => {
            let within = |from: &str, to: &str| asked.split_once(from)?.1.split_once(to).map(|(inside, _)| inside.to_string());
            if let Some(space) = within("focus({ workspace = ", " }").and_then(|id| id.parse().ok()) {
                host().workspace(space);
            } else if let Some(window) = within("window = \"address:", "\"") {
                host().focus(&window);
            } else if let Some(key) = within("key = \"", "\"") {
                super::press(&key);
            } else if asked.contains("speshell_room") {
                let room = within("left = ", " ").and_then(|left| left.parse().ok()).unwrap_or(0);
                host().room(within("r[", "-").and_then(|id| id.parse().ok()).unwrap_or(0), room);
            } else if asked.starts_with("/eval hl.monitor(") {
                if !as_it_is(asked) {
                    return "error: This screen is a page in your browser.".into();
                }
            } else {
                eprintln!("The page's Hyprland has no answer to {asked}");
            }
            "ok".into()
        }
    }
}

/// Whether a rule for the screen says what it is already.
fn as_it_is(rule: &str) -> bool {
    let scale = platform::scale_of(OUTPUT);
    [format!("scale = {scale},"), "transform = 0,".into(), "disabled = false".into()].iter().all(|part| rule.contains(part))
}

pub fn start() {
    std::net::serve("/run/user/1000/hypr/page/.socket.sock", |shell| {
        let _ = slint::spawn_local(async move {
            let Ok(mut shell) = Async::new(shell) else { return };
            let mut asked = vec![0; 1024];
            if let Ok(n) = shell.read(&mut asked).await {
                let _ = shell.get_ref().write_all(answer(&String::from_utf8_lossy(&asked[..n])).as_bytes());
            }
        });
    });
    std::net::serve("/run/user/1000/hypr/page/.socket2.sock", |shell| LISTENERS.with_borrow_mut(|l| l.push(shell)));
}
