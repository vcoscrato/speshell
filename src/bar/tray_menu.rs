//! `com.canonical.dbusmenu` client rendered inside `PanelWindow` (`TrayMenuPanel`).
//! Subscribes to menu signals ONLY while the tray menu panel is open, and drops the signal
//! streams immediately on close so idle overhead is zero.

use std::{cell::RefCell, collections::HashMap, path::Path, rc::Rc, time::Duration};

use futures_lite::StreamExt;
use slint::{Image, SharedString, VecModel};
use zbus::zvariant::{OwnedValue, Value};

use crate::TrayMenuEntry;
use crate::bar::panels;
use crate::core::{Task, bus, icon_theme, windows, within};

const IFACE: &str = "com.canonical.dbusmenu";
const TIMEOUT: Duration = Duration::from_secs(2);
/// The size an entry's named icon is looked up at, and the largest its pixels are kept.
const ICON_PX: u32 = 24;
const ICON_MAX_PX: u32 = 32;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Closed,
    Loading,
    Open,
}

#[derive(Clone)]
struct MenuItem {
    id: i32,
    label: String,
    separator: bool,
    enabled: bool,
    visible: bool,
    icon_name: String,
    icon_data: Option<Vec<u8>>,
    icon: Option<Image>,
    toggle_type: String,
    toggle_state: i32,
    has_submenu: bool,
}

impl MenuItem {
    fn from_props(id: i32, props: &HashMap<String, OwnedValue>, has_children: bool) -> Self {
        let mut item = Self {
            id,
            label: String::new(),
            separator: false,
            enabled: true,
            visible: true,
            icon_name: String::new(),
            icon_data: None,
            icon: None,
            toggle_type: String::new(),
            toggle_state: -1,
            has_submenu: has_children,
        };
        item.apply_props(props);
        item
    }

    fn apply_props(&mut self, props: &HashMap<String, OwnedValue>) {
        if let Some(t) = bus::get::<String>(props, "type") {
            self.separator = t == "separator";
        }
        if let Some(l) = bus::get::<String>(props, "label") {
            self.label = strip_mnemonic(&l);
        }
        if let Some(e) = bus::get(props, "enabled") {
            self.enabled = e;
        }
        if let Some(v) = bus::get(props, "visible") {
            self.visible = v;
        }
        if let Some(n) = bus::get(props, "icon-name") {
            self.icon_name = n;
            self.icon = None;
        }
        if let Some(b) = bus::get::<Vec<u8>>(props, "icon-data") {
            self.icon_data = (!b.is_empty()).then_some(b);
            self.icon = None;
        }
        if let Some(tt) = bus::get(props, "toggle-type") {
            self.toggle_type = tt;
        }
        if let Some(ts) = props.get("toggle-state").and_then(|v| bus::int(v)) {
            self.toggle_state = ts as i32;
        }
        if let Some(cd) = bus::get::<String>(props, "children-display") {
            self.has_submenu = cd == "submenu";
        }
    }

    fn remove_props(&mut self, keys: &[String]) {
        for key in keys {
            match key.as_str() {
                "type" => self.separator = false,
                "label" => self.label.clear(),
                "enabled" => self.enabled = true,
                "visible" => self.visible = true,
                "icon-name" => {
                    self.icon_name.clear();
                    self.icon = None;
                }
                "icon-data" => {
                    self.icon_data = None;
                    self.icon = None;
                }
                "toggle-type" => self.toggle_type.clear(),
                "toggle-state" => self.toggle_state = -1,
                "children-display" => self.has_submenu = false,
                _ => {}
            }
        }
    }

    fn to_row(&self) -> TrayMenuEntry {
        let selectable = self.toggle_type == "checkmark" || self.toggle_type == "radio";
        TrayMenuEntry {
            id: self.id,
            label: self.label.as_str().into(),
            separator: self.separator,
            enabled: self.enabled,
            has_icon: self.icon.is_some(),
            icon: self.icon.clone().unwrap_or_default(),
            selectable,
            checked: selectable && self.toggle_state == 1,
            has_submenu: self.has_submenu,
        }
    }
}

#[derive(Default)]
struct MenuState {
    phase: Phase,
    session_id: u64,
    item_key: String,
    owner: String,
    path: String,
    theme_path: String,
    stack: Vec<(i32, String)>,
    items: Vec<MenuItem>,
    /// The level being read, and the menu's signals, while it shows.
    fetch: Option<Task>,
    watch: Option<Task>,
}

thread_local! {
    static MENU: RefCell<MenuState> = RefCell::default();
    static MODEL: Rc<VecModel<TrayMenuEntry>> = Rc::new(VecModel::default());
}

/// Strips GTK/Qt `_` mnemonic markers (`"_Quit"` -> `"Quit"`, `"__"` -> `"_"`).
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

fn parse_children(children: &[OwnedValue]) -> Vec<MenuItem> {
    children
        .iter()
        .filter_map(|child| {
            let Value::Structure(s) = &**child else { return None };
            let f = s.fields();
            let Value::I32(id) = *f.first()? else { return None };
            let props: HashMap<String, OwnedValue> = f.get(1)?.try_clone().ok()?.try_into().ok().unwrap_or_default();
            let has_kids = matches!(f.get(2), Some(Value::Array(a)) if !a.is_empty());
            Some(MenuItem::from_props(id, &props, has_kids))
        })
        .collect()
}

pub fn current_item_key() -> String {
    MENU.with(|m| m.borrow().item_key.clone())
}

fn publish() {
    let (item_key, title, can_back, loading, rows) = MENU.with(|m| {
        let m = m.borrow();
        let rows: Vec<TrayMenuEntry> = m.items.iter().filter(|i| i.visible).map(MenuItem::to_row).collect();
        (
            SharedString::from(m.item_key.as_str()),
            SharedString::from(m.stack.last().map_or("", |s| s.1.as_str())),
            m.stack.len() > 1,
            m.phase == Phase::Loading,
            rows,
        )
    });
    MODEL.with(|model| model.set_vec(rows));
    windows::publish("tray.menu", move |w| {
        let g = w.global::<crate::Tray>();
        g.set_menu_item_key(item_key.clone());
        g.set_menu_title(title.clone());
        g.set_menu_can_back(can_back);
        g.set_menu_loading(loading);
    });
}

/// Reads the level under `parent_id`, in place of one being read.
fn fetch_level(session_id: u64, owner: String, path: String, theme_path: String, parent_id: i32) {
    let task = crate::core::spawn(async move {
        let Ok(conn) = bus::session().await else { return };
        let _ = within(Duration::from_secs(1), bus::call::<bool>(&conn, &owner, &path, IFACE, "AboutToShow", &(parent_id,))).await;
        type Layout = (u32, (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>));
        let reply = within(TIMEOUT, bus::call::<Layout>(&conn, &owner, &path, IFACE, "GetLayout", &(parent_id, 1i32, Vec::<&str>::new()))).await;
        let items = match reply {
            Some(Ok((_, (_, _, kids)))) => parse_children(&kids),
            _ => Vec::new(),
        };
        let jobs: Vec<(i32, String, Option<Vec<u8>>)> =
            items.iter().filter(|i| !i.icon_name.is_empty() || i.icon_data.is_some()).map(|i| (i.id, i.icon_name.clone(), i.icon_data.clone())).collect();
        let applied = MENU.with(|m| {
            let mut m = m.borrow_mut();
            if m.session_id != session_id || m.phase == Phase::Closed {
                return false;
            }
            m.phase = Phase::Open;
            m.items = items;
            true
        });
        if applied {
            publish();
            if !jobs.is_empty() {
                std::thread::spawn(move || {
                    let loaded: Vec<_> = jobs
                        .into_iter()
                        .filter_map(|(id, name, raw)| {
                            let img = raw.and_then(|b| icon_theme::decode_bytes(&b, ICON_MAX_PX)).or_else(|| {
                                icon_theme::find(&name, ICON_PX, Some(Path::new(&theme_path))).and_then(|p| icon_theme::decode_file(&p, ICON_MAX_PX))
                            })?;
                            Some((id, img))
                        })
                        .collect();
                    if loaded.is_empty() {
                        return;
                    }
                    let _ = slint::invoke_from_event_loop(move || {
                        if MENU.with(|m| {
                            let mut m = m.borrow_mut();
                            if m.session_id != session_id || m.phase == Phase::Closed {
                                return false;
                            }
                            let mut any = false;
                            for (id, dec) in loaded {
                                if let (Some(img), Some(it)) = (dec.into_image(), m.items.iter_mut().find(|i| i.id == id)) {
                                    it.icon = Some(img);
                                    any = true;
                                }
                            }
                            any
                        }) {
                            publish();
                        }
                    });
                });
            }
        }
    });
    MENU.with(|m| m.borrow_mut().fetch = Some(task));
}

/// Opens a tray item's menu and watches its dbusmenu signals until `close()`.
pub fn open_for(item_key: String, owner: String, path: String, theme_path: String, title: String) {
    let session_id = MENU.with(|m| {
        let mut m = m.borrow_mut();
        m.session_id += 1;
        m.phase = Phase::Loading;
        m.item_key = item_key;
        m.owner = owner.clone();
        m.path = path.clone();
        m.theme_path = theme_path.clone();
        m.stack = vec![(0, title)];
        m.items.clear();
        // The last menu's reading and signals end as they drop.
        m.fetch = None;
        m.watch = None;
        m.session_id
    });
    publish();
    fetch_level(session_id, owner.clone(), path.clone(), theme_path.clone(), 0);

    let watch = crate::core::spawn(async move {
        let Ok(conn) = bus::session().await else { return };
        let (sender, at) = (owner.clone(), path.clone());
        let Ok(mut stream) = bus::signals(&conn, move |r| r.sender(sender)?.path(at)?.interface(IFACE)).await else { return };
        while let Some(Ok(msg)) = stream.next().await {
            let hdr = msg.header();
            match hdr.member().map(|m| m.as_str()).unwrap_or("") {
                "LayoutUpdated" => {
                    if let Ok((_, parent)) = msg.body().deserialize::<(u32, i32)>() {
                        let cur = MENU.with(|m| {
                            let m = m.borrow();
                            (m.session_id == session_id && m.phase != Phase::Closed).then(|| m.stack.last().map_or(0, |s| s.0))
                        });
                        if let Some(c) = cur
                            && (parent == 0 || parent == c)
                        {
                            fetch_level(session_id, owner.clone(), path.clone(), theme_path.clone(), c);
                        }
                    }
                }
                "ItemsPropertiesUpdated" => {
                    type Delta = (Vec<(i32, HashMap<String, OwnedValue>)>, Vec<(i32, Vec<String>)>);
                    if let Ok((upd, rem)) = msg.body().deserialize::<Delta>()
                        && MENU.with(|m| {
                            let mut m = m.borrow_mut();
                            if m.session_id != session_id || m.phase == Phase::Closed {
                                return false;
                            }
                            let mut any = false;
                            for (id, p) in upd {
                                if let Some(it) = m.items.iter_mut().find(|i| i.id == id) {
                                    it.apply_props(&p);
                                    any = true;
                                }
                            }
                            for (id, k) in rem {
                                if let Some(it) = m.items.iter_mut().find(|i| i.id == id) {
                                    it.remove_props(&k);
                                    any = true;
                                }
                            }
                            any
                        })
                    {
                        publish();
                    }
                }
                _ => {}
            }
        }
    });
    MENU.with(|m| m.borrow_mut().watch = Some(watch));
}

pub fn close() {
    let (was_open, closed) = MENU.with(|m| {
        let mut m = m.borrow_mut();
        let (open, session_id) = (m.phase != Phase::Closed, m.session_id);
        let closed = std::mem::replace(&mut *m, MenuState { session_id, ..Default::default() });
        (open, closed)
    });
    // Its reading and signals end here, past the borrow.
    drop(closed);
    if was_open {
        publish();
    }
}

pub fn click(id: i32) {
    let picked = MENU.with(|m| {
        let mut m = m.borrow_mut();
        let item = m.items.iter().find(|i| i.id == id && i.enabled)?.clone();
        if item.has_submenu {
            m.watch.as_ref()?;
            m.stack.push((item.id, item.label));
            m.phase = Phase::Loading;
            m.items.clear();
            Some(Ok((m.session_id, m.owner.clone(), m.path.clone(), m.theme_path.clone())))
        } else {
            Some(Err((m.owner.clone(), m.path.clone())))
        }
    });
    match picked {
        Some(Ok((sid, owner, path, tp))) => {
            publish();
            fetch_level(sid, owner, path, tp, id);
        }
        Some(Err((owner, path))) => {
            panels::close();
            let _ = slint::spawn_local(async move {
                if let Ok(conn) = bus::session().await {
                    let _ = bus::tell(&conn, &owner, &path, IFACE, "Event", &(id, "clicked", Value::I32(0), 0u32)).await;
                }
            });
        }
        None => {}
    }
}

pub fn back() {
    let nav = MENU.with(|m| {
        let mut m = m.borrow_mut();
        if m.stack.len() <= 1 {
            return None;
        }
        m.stack.pop();
        let pid = m.stack.last()?.0;
        m.watch.as_ref()?;
        m.phase = Phase::Loading;
        m.items.clear();
        Some((m.session_id, m.owner.clone(), m.path.clone(), m.theme_path.clone(), pid))
    });
    if let Some((sid, owner, path, tp, pid)) = nav {
        publish();
        fetch_level(sid, owner, path, tp, pid);
    }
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
        let kids = parse_children(&[
            child(1, &[("label", Value::from("_Show")), ("enabled", Value::from(true))]),
            child(2, &[("type", Value::from("separator"))]),
            child(3, &[("label", Value::from("_Mute")), ("toggle-type", Value::from("checkmark")), ("toggle-state", Value::from(1i32))]),
            child(4, &[("label", Value::from("Hide")), ("visible", Value::from(false))]),
            child(5, &[("label", Value::from("Sub")), ("children-display", Value::from("submenu"))]),
        ]);
        assert_eq!(kids[0].label, "Show");
        assert!(kids[1].separator && kids[2].toggle_state == 1 && !kids[3].visible && kids[4].has_submenu);
    }
}
