//! The page as the compositor: it tells which windows and workspaces there are, and is asked to change them.
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use serde::Deserialize;
use slint::{ModelRc, VecModel};

use crate::Workspace;
use crate::core::{Listeners, windows};
use crate::platform::host;

pub const NAME: &str = "Hyprland";

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Window {
    id: String,
    pub app_id: String,
    pub title: String,
    pub workspace: String,
    #[serde(default)]
    pub scratchpad: bool,
    output: String,
}

#[derive(Deserialize)]
struct Space {
    id: i32,
    active: bool,
    occupied: bool,
    title: String,
}

/// What the page tells: the windows, the most recently focused first, and each screen's workspaces.
#[derive(Deserialize)]
struct Desk {
    focused: String,
    windows: Vec<Window>,
    workspaces: HashMap<String, Vec<Space>>,
}

thread_local! {
    static MODELS: RefCell<HashMap<String, Rc<VecModel<Workspace>>>> = RefCell::default();
    static WINDOWS: RefCell<Vec<Window>> = const { RefCell::new(Vec::new()) };
    static FOCUSED: RefCell<String> = const { RefCell::new(String::new()) };
    static FOCUS_LISTENERS: Listeners = const { Listeners::new() };
    static LAYOUT: Cell<usize> = const { Cell::new(0) };
}

/// Takes the page's word for its windows.
pub fn tell(desk: &str) {
    let desk: Desk = serde_json::from_str(desk).expect("the desk");
    WINDOWS.set(desk.windows);
    for (output, spaces) in desk.workspaces {
        let list =
            spaces.into_iter().map(|w| Workspace { id: w.id, name: w.id.to_string().into(), active: w.active, occupied: w.occupied, title: w.title.into() });
        crate::components::sync_rows(&model(&output), list.collect());
    }
    if FOCUSED.replace(desk.focused.clone()) != desk.focused {
        FOCUS_LISTENERS.with(Listeners::notify);
    }
}

fn model(output: &str) -> Rc<VecModel<Workspace>> {
    MODELS.with_borrow_mut(|m| m.entry(output.to_string()).or_default().clone())
}

pub fn available() -> bool {
    true
}

pub fn desktop_name() -> &'static str {
    NAME
}

pub fn on_focus_changed(f: impl Fn() + 'static) {
    FOCUS_LISTENERS.with(|l| l.push(f));
}

pub fn focused_output() -> String {
    let focused = FOCUSED.with_borrow(Clone::clone);
    if focused.is_empty() { crate::platform::outputs().into_iter().next().unwrap_or_default() } else { focused }
}

/// Those of the screen in use: each is a desktop of its own to the visitor.
pub async fn open_windows() -> Vec<Window> {
    let here = focused_output();
    WINDOWS.with_borrow(|w| w.iter().filter(|w| w.output == here).cloned().collect())
}

pub fn focus_window(window: &Window) {
    host().focus(&window.id);
}

pub async fn focus_app(app_ids: &[String]) -> bool {
    let found = open_windows().await.into_iter().find(|w| app_ids.iter().any(|id| id.eq_ignore_ascii_case(&w.app_id)));
    if let Some(window) = &found {
        focus_window(window);
    }
    found.is_some()
}

pub fn start() {
    windows::publish("workspaces", |w| {
        crate::slint_set!(w.global::<crate::Workspaces>(),
            on_list => |m| ModelRc::from(model(&m)), on_focus => |id| host().workspace(&focused_output(), id),
        );
    });
}
