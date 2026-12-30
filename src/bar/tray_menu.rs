//! `com.canonical.dbusmenu` client rendered inside `PanelWindow` (`TrayMenuPanel`).
//! Subscribes to menu signals only while the tray menu panel is open.
use std::{cell::RefCell, collections::HashMap, path::Path, rc::Rc, time::Duration};

use futures_lite::StreamExt;
use slint::{Model, VecModel};
use zbus::zvariant::{OwnedValue, Value};

use crate::bar::{
    panels,
    tray::{Picture, picture},
};
use crate::core::{Task, bus, icon_theme, windows, within};
use crate::drives;
use crate::{TrayMenuEntry, TrayMenuState};

const IFACE: &str = "com.canonical.dbusmenu";
const TIMEOUT: Duration = Duration::from_secs(2);
const ICON_PX: u32 = 24;
/// Twice the size a row shows.
const SHOWN_PX: u32 = 32;
const ICON_MAX_PX: u32 = 64;

/// The tray item whose menu it is, and where its app serves it.
#[derive(Clone, Default)]
pub struct Menu {
    pub item: String,
    pub owner: String,
    pub path: String,
    pub theme_path: String,
}

#[derive(Default)]
struct State {
    menu: Menu,
    /// The level shown, last, under those it was opened from: each its id and title. Empty while no menu shows.
    levels: Vec<(i32, String)>,
    loading: bool,
    /// A drive asks for its password in place of a menu, and how that went.
    asks: bool,
    note: String,
    /// Reads the level shown. A new reading takes its place, which ends it.
    fetch: Option<Task>,
    _watch: Option<Task>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    /// The entries of the level shown.
    static MODEL: Rc<VecModel<TrayMenuEntry>> = Rc::new(VecModel::default());
}
fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|m| f(&mut m.borrow_mut()))
}

/// Where an entry's icon comes from: its picture, else a name.
struct Icon {
    id: i32,
    name: String,
    data: Vec<u8>,
}

fn entry(id: i32, props: &HashMap<String, OwnedValue>, has_children: bool) -> Option<TrayMenuEntry> {
    let text = |key| bus::get::<String>(props, key);
    let selectable = matches!(text("toggle-type").as_deref(), Some("checkmark" | "radio"));
    bus::get(props, "visible").unwrap_or(true).then(|| TrayMenuEntry {
        id,
        label: text("label").map(|l| strip_mnemonic(&l)).unwrap_or_default().into(),
        separator: text("type").is_some_and(|t| t == "separator"),
        enabled: bus::get(props, "enabled").unwrap_or(true),
        icon: Default::default(),
        inked: false,
        selectable,
        checked: selectable && props.get("toggle-state").and_then(|v| bus::int(v)) == Some(1),
        has_submenu: text("children-display").map_or(has_children, |shown| shown == "submenu"),
    })
}

pub fn strip_mnemonic(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '_' {
            if let Some(n) = chars.next() {
                out.push(n);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A level's visible entries, and the icons to load for them.
fn parse_children(children: &[OwnedValue]) -> (Vec<TrayMenuEntry>, Vec<Icon>) {
    let (mut entries, mut icons) = (Vec::new(), Vec::new());
    for child in children {
        let Value::Structure(s) = &**child else { continue };
        let [Value::I32(id), props, kids, ..] = s.fields() else { continue };
        let props: HashMap<String, OwnedValue> = props.try_clone().ok().and_then(|p| p.try_into().ok()).unwrap_or_default();
        let has_children = matches!(kids, Value::Array(a) if !a.is_empty());
        let Some(entry) = entry(*id, &props, has_children) else { continue };
        entries.push(entry);
        let icon = Icon { id: *id, name: bus::get(&props, "icon-name").unwrap_or_default(), data: bus::get(&props, "icon-data").unwrap_or_default() };
        if !icon.name.is_empty() || !icon.data.is_empty() {
            icons.push(icon);
        }
    }
    (entries, icons)
}

/// The key of the tray item whose menu shows, "" for none.
pub fn current_item_key() -> String {
    with(|m| m.menu.item.clone())
}

fn publish(entries: Vec<TrayMenuEntry>) {
    let menu = with(|m| TrayMenuState {
        item_key: m.menu.item.as_str().into(),
        title: m.levels.last().map_or("", |(_, title)| title.as_str()).into(),
        can_back: m.levels.len() > 1,
        loading: m.loading,
        asks: m.asks,
        note: m.note.as_str().into(),
    });
    MODEL.with(|model| crate::components::sync_rows(model, entries));
    windows::publish("tray.menu", move |w| w.global::<crate::Tray>().set_menu(menu.clone()));
}

/// Shows the last of `levels`, empty until it is read.
fn show_level() {
    with(|m| m.loading = true);
    publish(Vec::new());
    fetch(true);
}

/// Reads the level shown and its icons. The app hears of a level when it opens; hearing of it
/// again at each change, an app that answers with a change would never let the menu show.
fn fetch(opens: bool) {
    let Some((level, Menu { owner, path, theme_path, .. })) = with(|m| Some((m.levels.last()?.0, m.menu.clone()))) else { return };
    let task = crate::core::spawn(async move {
        let Ok(conn) = bus::session().await else { return };
        if opens {
            let _ = within(Duration::from_secs(1), bus::call::<bool>(&conn, &owner, &path, IFACE, "AboutToShow", &(level,))).await;
        }
        type Layout = (u32, (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>));
        let reply = within(TIMEOUT, bus::call::<Layout>(&conn, &owner, &path, IFACE, "GetLayout", &(level, 1i32, Vec::<&str>::new()))).await;
        let (entries, icons) = match reply {
            Some(Ok((_, (_, _, kids)))) => parse_children(&kids),
            _ => Default::default(),
        };
        with(|m| m.loading = false);
        publish(entries);
        if icons.is_empty() {
            return;
        }
        let loaded: Vec<_> = blocking::unblock(move || {
            let load = |Icon { id, name, data }| {
                let icon = icon_theme::decode_bytes(&data, ICON_MAX_PX).or_else(|| icon_theme::load(&name, ICON_PX, Some(Path::new(&theme_path)), ICON_MAX_PX));
                Some((id, icon?))
            };
            icons.into_iter().filter_map(load).collect()
        })
        .await;
        let model = model();
        for (id, icon) in loaded {
            if let Some(Picture { image, inked }) = icon.into_image().and_then(|i| picture(&i, SHOWN_PX))
                && let Some((row, entry)) = model.iter().enumerate().find(|(_, entry)| entry.id == id)
            {
                model.set_row_data(row, TrayMenuEntry { icon: image, inked, ..entry });
            }
        }
    });
    with(|m| m.fetch = Some(task));
}

/// Shows a menu from its top, in place of any other, and follows its changes until it closes.
pub fn open(menu: Menu, title: String) {
    let (owner, path) = (menu.owner.clone(), menu.path.clone());
    let watch = crate::core::spawn(async move {
        let Ok(conn) = bus::session().await else { return };
        let Ok(mut stream) = bus::signals(&conn, move |r| r.sender(owner)?.path(path)?.interface(IFACE)).await else { return };
        while let Some(Ok(msg)) = stream.next().await {
            let changed = match msg.header().member().map(|m| m.as_str()) {
                Some("LayoutUpdated") => msg.body().deserialize::<(u32, i32)>().ok().map(|(_, parent)| parent),
                Some("ItemsPropertiesUpdated") => Some(0),
                _ => None,
            };
            if changed.is_some_and(|parent| parent == 0 || with(|m| m.levels.last().is_some_and(|(shown, _)| *shown == parent))) {
                fetch(false);
            }
        }
    });
    with(|m| *m = State { menu, levels: vec![(0, title)], _watch: Some(watch), ..Default::default() });
    show_level();
}

/// Shows the menu of a drive, or its entries as they are now.
pub fn show_own(item: String, title: String, entries: Vec<TrayMenuEntry>) {
    with(|m| *m = State { menu: Menu { item, ..Default::default() }, levels: vec![(0, title)], ..Default::default() });
    publish(entries);
}

/// Asks for a password in place of the menu that shows.
pub fn ask(title: &str, note: &str) {
    with(|m| (m.levels, m.asks, m.note) = (vec![(0, title.into())], true, note.into()));
    publish(Vec::new());
}

pub fn asks() -> bool {
    with(|m| m.asks)
}

pub fn close() {
    if !with(std::mem::take).levels.is_empty() {
        publish(Vec::new());
    }
}

pub fn click(id: i32) {
    let Some(entry) = model().iter().find(|e| e.id == id && e.enabled) else { return };
    if entry.has_submenu {
        with(|m| m.levels.push((id, entry.label.into())));
        return show_level();
    }
    let Menu { item, owner, path, .. } = with(|m| m.menu.clone());
    if drives::owns(&item) {
        drives::choose(&item, id);
        if !asks() {
            panels::close();
        }
        return;
    }
    panels::close();
    let _ = slint::spawn_local(async move {
        if let Ok(conn) = bus::session().await {
            let _ = bus::tell(&conn, &owner, &path, IFACE, "Event", &(id, "clicked", Value::I32(0), 0u32)).await;
        }
    });
}

/// Shows the menu this one was opened from; false when it is the first.
pub fn back() -> bool {
    let left = with(|m| m.levels.len() > 1 && m.levels.pop().is_some());
    if left {
        show_level();
    }
    left
}

pub fn model() -> Rc<VecModel<TrayMenuEntry>> {
    MODEL.with(Rc::clone)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Structure;

    fn child(id: i32, pairs: &[(&str, Value<'_>)]) -> OwnedValue {
        let map: HashMap<String, OwnedValue> = pairs.iter().map(|(k, v)| ((*k).to_string(), v.try_to_owned().unwrap())).collect();
        Value::Structure(Structure::from((id, map, Vec::<OwnedValue>::new()))).try_to_owned().unwrap()
    }

    #[test]
    fn parses_dbusmenu_layout_and_mnemonics() {
        assert_eq!((strip_mnemonic("_Quit"), strip_mnemonic("a__b")), ("Quit".into(), "a_b".into()));
        let (entries, icons) = parse_children(&[
            child(1, &[("label", Value::from("_Show")), ("enabled", Value::from(true))]),
            child(2, &[("type", Value::from("separator"))]),
            child(3, &[("label", Value::from("_Mute")), ("toggle-type", Value::from("checkmark")), ("toggle-state", Value::from(1i32))]),
            child(4, &[("label", Value::from("Hide")), ("visible", Value::from(false))]),
            child(5, &[("label", Value::from("Sub")), ("icon-name", Value::from("folder")), ("children-display", Value::from("submenu"))]),
        ]);
        assert_eq!(entries.iter().map(|e| (e.id, e.label.as_str())).collect::<Vec<_>>(), [(1, "Show"), (2, ""), (3, "Mute"), (5, "Sub")]);
        assert!(entries[1].separator && entries[2].checked && entries[3].has_submenu);
        assert_eq!((icons.len(), icons[0].id, icons[0].name.as_str()), (1, 5, "folder"));
    }
}
