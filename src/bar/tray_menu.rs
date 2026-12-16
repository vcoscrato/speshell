//! `com.canonical.dbusmenu` client rendered inside `PanelWindow` (`TrayMenuPanel`).
//! Subscribes to menu signals only while the tray menu panel is open.
use std::{cell::RefCell, collections::HashMap, path::Path, rc::Rc, time::Duration};

use futures_lite::StreamExt;
use slint::{Image, SharedString, VecModel};
use zbus::zvariant::{OwnedValue, Value};

use crate::TrayMenuEntry;
use crate::bar::panels;
use crate::core::{Task, bus, icon_theme, windows, within};

const IFACE: &str = "com.canonical.dbusmenu";
const TIMEOUT: Duration = Duration::from_secs(2);
const ICON_PX: u32 = 24;
const ICON_MAX_PX: u32 = 32;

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
        let icon_data = bus::get::<Vec<u8>>(props, "icon-data").filter(|b| !b.is_empty());
        Self {
            id,
            label: bus::get::<String>(props, "label").map(|l| strip_mnemonic(&l)).unwrap_or_default(),
            separator: bus::get::<String>(props, "type").is_some_and(|t| t == "separator"),
            enabled: bus::get(props, "enabled").unwrap_or(true),
            visible: bus::get(props, "visible").unwrap_or(true),
            icon_name: bus::get(props, "icon-name").unwrap_or_default(),
            icon_data,
            icon: None,
            toggle_type: bus::get(props, "toggle-type").unwrap_or_default(),
            toggle_state: props.get("toggle-state").and_then(|v| bus::int(v)).map_or(-1, |v| v as i32),
            has_submenu: bus::get::<String>(props, "children-display").map_or(has_children, |cd| cd == "submenu"),
        }
    }

    fn to_row(&self) -> TrayMenuEntry {
        let selectable = self.toggle_type == "checkmark" || self.toggle_type == "radio";
        TrayMenuEntry {
            id: self.id,
            label: self.label.as_str().into(),
            separator: self.separator,
            enabled: self.enabled,
            icon: self.icon.clone().unwrap_or_default(),
            selectable,
            checked: selectable && self.toggle_state == 1,
            has_submenu: self.has_submenu,
        }
    }
}

#[derive(Default)]
struct MenuState {
    open: bool,
    loading: bool,
    session_id: u64,
    fetch_id: u64,
    item_key: String,
    owner: String,
    path: String,
    theme_path: String,
    stack: Vec<(i32, String)>,
    items: Vec<MenuItem>,
    fetch: Option<Task>,
    watch: Option<Task>,
}

thread_local! {
    static MENU: RefCell<MenuState> = RefCell::default();
    static MODEL: Rc<VecModel<TrayMenuEntry>> = Rc::new(VecModel::default());
}
fn with<T>(f: impl FnOnce(&mut MenuState) -> T) -> T {
    MENU.with(|m| f(&mut m.borrow_mut()))
}

impl MenuState {
    fn begin_fetch(&mut self) -> Option<(u64, String, String, String)> {
        self.watch.as_ref()?;
        (self.fetch_id, self.loading) = (self.fetch_id + 1, true);
        self.items.clear();
        Some((self.fetch_id, self.owner.clone(), self.path.clone(), self.theme_path.clone()))
    }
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
    with(|m| m.item_key.clone())
}

fn publish() {
    let (item_key, title, can_back, loading, rows) = with(|m| {
        let rows: Vec<TrayMenuEntry> = m.items.iter().filter(|i| i.visible).map(MenuItem::to_row).collect();
        (SharedString::from(m.item_key.as_str()), SharedString::from(m.stack.last().map_or("", |s| s.1.as_str())), m.stack.len() > 1, m.loading, rows)
    });
    MODEL.with(|model| model.set_vec(rows));
    windows::publish("tray.menu", move |w| {
        crate::slint_set!(w.global::<crate::Tray>(),
            set_menu_item_key => item_key.clone(), set_menu_title => title.clone(),
            set_menu_can_back => can_back, set_menu_loading => loading,
        );
    });
}

fn fetch_level(fetch_id: u64, owner: String, path: String, theme_path: String, parent_id: i32) {
    let task = crate::core::spawn(async move {
        let Ok(conn) = bus::session().await else { return };
        let _ = within(Duration::from_secs(1), bus::call::<bool>(&conn, &owner, &path, IFACE, "AboutToShow", &(parent_id,))).await;
        type Layout = (u32, (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>));
        let reply = within(TIMEOUT, bus::call::<Layout>(&conn, &owner, &path, IFACE, "GetLayout", &(parent_id, 1i32, Vec::<&str>::new()))).await;
        let items = match reply {
            Some(Ok((_, (_, _, kids)))) => parse_children(&kids),
            _ => Vec::new(),
        };
        let jobs: Vec<_> =
            items.iter().filter(|i| !i.icon_name.is_empty() || i.icon_data.is_some()).map(|i| (i.id, i.icon_name.clone(), i.icon_data.clone())).collect();
        let applied = with(|m| {
            if m.fetch_id != fetch_id || !m.open {
                return false;
            }
            (m.loading, m.items) = (false, items);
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
                        if with(|m| {
                            if m.fetch_id != fetch_id || !m.open {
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
    with(|m| m.fetch = Some(task));
}

pub fn open_for(item_key: String, owner: String, path: String, theme_path: String, title: String) {
    let (session_id, fetch_id) = with(|m| {
        (m.session_id, m.fetch_id) = (m.session_id + 1, m.fetch_id + 1);
        (m.open, m.loading, m.item_key, m.owner, m.path, m.theme_path) = (true, true, item_key, owner.clone(), path.clone(), theme_path.clone());
        (m.stack, m.fetch, m.watch) = (vec![(0, title)], None, None);
        m.items.clear();
        (m.session_id, m.fetch_id)
    });
    publish();
    fetch_level(fetch_id, owner.clone(), path.clone(), theme_path.clone(), 0);

    let watch = crate::core::spawn(async move {
        let Ok(conn) = bus::session().await else { return };
        let (sender, at) = (owner.clone(), path.clone());
        let Ok(mut stream) = bus::signals(&conn, move |r| r.sender(sender)?.path(at)?.interface(IFACE)).await else { return };
        while let Some(Ok(msg)) = stream.next().await {
            let parent = match msg.header().member().map(|m| m.as_str()) {
                Some("LayoutUpdated") => msg.body().deserialize::<(u32, i32)>().ok().map(|(_, p)| p),
                Some("ItemsPropertiesUpdated") => Some(0),
                _ => None,
            };
            let Some(parent) = parent else { continue };
            let refresh = with(|m| {
                let cur = m.stack.last().map_or(0, |s| s.0);
                (m.session_id == session_id && m.open && (parent == 0 || parent == cur)).then(|| {
                    m.fetch_id += 1;
                    (m.fetch_id, cur)
                })
            });
            if let Some((fid, cur)) = refresh {
                fetch_level(fid, owner.clone(), path.clone(), theme_path.clone(), cur);
            }
        }
    });
    with(|m| m.watch = Some(watch));
}

pub fn close() {
    let (was_open, closed) = with(|m| {
        let (open, session_id, fetch_id) = (m.open, m.session_id, m.fetch_id + 1);
        (open, std::mem::replace(m, MenuState { session_id, fetch_id, ..Default::default() }))
    });
    drop(closed);
    if was_open {
        publish();
    }
}

pub fn click(id: i32) {
    let picked = with(|m| {
        let item = m.items.iter().find(|i| i.id == id && i.enabled)?.clone();
        if item.has_submenu {
            m.stack.push((item.id, item.label));
            m.begin_fetch().map(Ok)
        } else {
            Some(Err((m.owner.clone(), m.path.clone())))
        }
    });
    match picked {
        Some(Ok((fid, owner, path, tp))) => {
            publish();
            fetch_level(fid, owner, path, tp, id);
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
    let nav = with(|m| {
        if m.stack.len() <= 1 {
            return None;
        }
        m.stack.pop();
        let pid = m.stack.last()?.0;
        let (fid, owner, path, tp) = m.begin_fetch()?;
        Some((fid, owner, path, tp, pid))
    });
    if let Some((fid, owner, path, tp, pid)) = nav {
        publish();
        fetch_level(fid, owner, path, tp, pid);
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
