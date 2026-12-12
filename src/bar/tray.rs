//! System tray: `org.kde.StatusNotifierWatcher` server + `StatusNotifierItem` host,
//! per-item signal subscriptions (no polling, no full-list reloads), ARGB32 pixmap & icon
//! theme resolution, dbusmenu dropdowns (`tray_menu.rs`), and hidden-app detection.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::Path,
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_lite::StreamExt;
use slint::{Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use zbus::{
    Connection,
    fdo::RequestNameReply,
    interface,
    object_server::SignalEmitter,
    zvariant::{OwnedValue, Value},
};

use crate::TrayItemData;
use crate::bar::{panels, tray_menu};
use crate::core::{Task, bus, hyprland, icon_theme, ipc, windows, within};
use crate::launcher::apps::{self, App};

const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const WATCHER_IFACE: &str = "org.kde.StatusNotifierWatcher";
const SNI_KDE: &str = "org.kde.StatusNotifierItem";
const SNI_FDO: &str = "org.freedesktop.StatusNotifierItem";
const TIMEOUT: Duration = Duration::from_secs(2);
const TARGET_ICON_PX: i32 = 36;
/// The size a named tray icon is looked up at, and the largest its pixels are kept.
const ICON_PX: u32 = 24;
const ICON_MAX_PX: u32 = 64;

// ── org.kde.StatusNotifierWatcher ─────────────────────────────────────────────

#[derive(Default)]
struct WatcherData {
    items: Vec<String>,
    hosts: Vec<String>,
}

impl WatcherData {
    fn add_item(&mut self, key: &str) -> bool {
        if self.items.iter().any(|item| item == key) {
            return false;
        }
        self.items.push(key.to_owned());
        true
    }
}

struct Watcher {
    data: Arc<Mutex<WatcherData>>,
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        service: String,
    ) {
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let Some((bus_name, path)) = parse_sni_service(&service, &sender) else { return };
        let key = format!("{bus_name}{path}");
        let added = self.data.lock().unwrap().add_item(&key);
        if added {
            let _ = Self::status_notifier_item_registered(&emitter, &key).await;
            let _ = slint::invoke_from_event_loop(move || register_item(key, bus_name, sender, path));
        }
    }

    async fn register_status_notifier_host(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>, service: String) {
        let added = {
            let mut d = self.data.lock().unwrap();
            if d.hosts.contains(&service) {
                false
            } else {
                d.hosts.push(service);
                true
            }
        };
        if added {
            let _ = Self::status_notifier_host_registered(&emitter).await;
        }
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.data.lock().unwrap().items.clone()
    }
    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(emitter: &SignalEmitter<'_>, service: &str) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn status_notifier_item_unregistered(emitter: &SignalEmitter<'_>, service: &str) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn status_notifier_host_registered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

fn parse_sni_service(service: &str, sender: &str) -> Option<(String, String)> {
    let s = service.trim();
    if s.is_empty() {
        return None;
    }
    if s.starts_with('/') {
        (!sender.is_empty()).then(|| (sender.to_string(), s.to_string()))
    } else if let Some((bus, rest)) = s.split_once('/') {
        Some((bus.to_string(), format!("/{rest}")))
    } else {
        Some((s.to_string(), "/StatusNotifierItem".to_string()))
    }
}

// ── Host state ────────────────────────────────────────────────────────────────

struct Item {
    key: String,
    owner: String,
    path: String,
    iface: &'static str,
    id: String,
    title: String,
    tooltip_title: String,
    status: String,
    icon_name: String,
    icon_theme_path: String,
    attention_icon_name: String,
    menu_path: String,
    item_is_menu: bool,
    named_icon: Option<Image>,
    pixmap_icon: Option<Image>,
    named_attention_icon: Option<Image>,
    pixmap_attention_icon: Option<Image>,
    /// Its signals, followed until it goes.
    _watch: Option<Task>,
}

impl Item {
    fn label(&self) -> &str {
        [&self.tooltip_title, &self.title, &self.id].into_iter().find(|s| !s.is_empty()).map_or("System tray icon", String::as_str)
    }

    fn has_menu(&self) -> bool {
        !self.menu_path.is_empty() && self.menu_path != "/NO_DBUSMENU"
    }

    fn to_row(&self) -> TrayItemData {
        let icon = if self.status == "NeedsAttention" { self.named_attention_icon.clone().or_else(|| self.pixmap_attention_icon.clone()) } else { None }
            .or_else(|| self.named_icon.clone())
            .or_else(|| self.pixmap_icon.clone());
        TrayItemData {
            key: self.key.as_str().into(),
            label: self.label().into(),
            has_icon: icon.is_some(),
            icon: icon.unwrap_or_default(),
            has_menu: self.has_menu(),
            only_menu: self.item_is_menu,
        }
    }
}

#[derive(Default)]
struct Host {
    items: Vec<Item>,
    /// Present only while we own the watcher name.
    watcher_data: Option<Arc<Mutex<WatcherData>>>,
}

thread_local! {
    static HOST: RefCell<Host> = RefCell::default();
    static MODEL: Rc<VecModel<TrayItemData>> = Rc::new(VecModel::default());
}

fn update_row(key: &str) {
    if let Some((idx, row)) = HOST.with(|h| {
        let h = h.borrow();
        let i = h.items.iter().position(|x| x.key == key)?;
        Some((i, h.items[i].to_row()))
    }) {
        MODEL.with(|m| m.set_row_data(idx, row));
    }
}

// ── Icons ─────────────────────────────────────────────────────────────────────

/// Decodes SNI `IconPixmap` (`a(iiay)` in big-endian ARGB32) picking the size closest to
/// `TARGET_ICON_PX` (smallest >= target, else largest).
fn decode_argb_pixmap(value: &OwnedValue) -> Option<(u32, u32, Vec<u8>)> {
    let entries: Vec<(i32, i32, Vec<u8>)> = value.try_clone().ok()?.try_into().ok()?;
    let valid: Vec<_> = entries
        .into_iter()
        .filter(|(w, h, raw)| *w > 0 && *h > 0 && (*w as usize).checked_mul(*h as usize).and_then(|n| n.checked_mul(4)) == Some(raw.len()))
        .collect();
    let (w, h, raw) = valid
        .iter()
        .filter(|(w, h, _)| (*w).min(*h) >= TARGET_ICON_PX)
        .min_by_key(|(w, h, _)| (*w).min(*h))
        .or_else(|| valid.iter().max_by_key(|(w, h, _)| (*w).min(*h)))?;
    let mut rgba = Vec::with_capacity(raw.len());
    for px in raw.as_chunks::<4>().0 {
        rgba.extend_from_slice(&[px[1], px[2], px[3], px[0]]);
    }
    Some((*w as u32, *h as u32, rgba))
}

fn pixmap_image(value: Option<&OwnedValue>) -> Option<Image> {
    let (w, h, rgba) = decode_argb_pixmap(value?)?;
    Some(Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, w, h)))
}

fn load_named_icon(key: String, name: String, theme_path: String, attention: bool) {
    if name.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let Some(loaded) = icon_theme::find(&name, ICON_PX, Some(Path::new(&theme_path))).and_then(|p| icon_theme::decode_file(&p, ICON_MAX_PX)) else {
            return;
        };
        let _ = slint::invoke_from_event_loop(move || {
            let Some(img) = loaded.into_image() else { return };
            let updated = HOST.with(|h| {
                let mut h = h.borrow_mut();
                let it = h.items.iter_mut().find(|i| i.key == key)?;
                if *(if attention { &it.attention_icon_name } else { &it.icon_name }) != name {
                    return None;
                }
                if attention {
                    it.named_attention_icon = Some(img);
                } else {
                    it.named_icon = Some(img);
                }
                Some(())
            });
            if updated.is_some() {
                update_row(&key);
            }
        });
    });
}

// ── Per-item lifecycle & signal watcher ───────────────────────────────────────

fn apply_props(it: &mut Item, props: &HashMap<String, OwnedValue>) {
    if let Some(v) = bus::get(props, "Id") {
        it.id = v;
    }
    if let Some(v) = bus::get(props, "Title") {
        it.title = v;
    }
    if let Some(Value::Structure(s)) = props.get("ToolTip").map(|v| &**v) {
        it.tooltip_title = match s.fields().get(2) {
            Some(Value::Str(t)) => t.to_string(),
            _ => String::new(),
        };
    }
    if let Some(v) = bus::get(props, "Status") {
        it.status = v;
    }
    if let Some(v) = bus::get(props, "IconThemePath") {
        it.icon_theme_path = v;
    }
    if let Some(v) = bus::get(props, "IconName") {
        it.icon_name = v;
        it.named_icon = None;
    }
    if let Some(v) = props.get("IconPixmap") {
        it.pixmap_icon = pixmap_image(Some(v));
    }
    if let Some(v) = bus::get(props, "AttentionIconName") {
        it.attention_icon_name = v;
        it.named_attention_icon = None;
    }
    if let Some(v) = props.get("AttentionIconPixmap") {
        it.pixmap_attention_icon = pixmap_image(Some(v));
    }
    if let Some(v) = bus::text(props, "Menu") {
        it.menu_path = v;
    }
    if let Some(v) = bus::get(props, "ItemIsMenu") {
        it.item_is_menu = v;
    }
}

fn drop_watcher_key(key: &str) {
    if let Some(data) = HOST.with(|h| h.borrow().watcher_data.clone()) {
        data.lock().unwrap().items.retain(|k| k != key);
    }
}

fn unregister_item(key: &str) {
    let Some((idx, emit)) = HOST.with(|h| {
        let mut h = h.borrow_mut();
        let idx = h.items.iter().position(|i| i.key == key)?;
        // Its watch ends as it drops.
        drop(h.items.remove(idx));
        Some((idx, h.watcher_data.is_some()))
    }) else {
        return;
    };
    MODEL.with(|m| m.remove(idx));
    if tray_menu::current_item_key() == key {
        panels::close();
    }
    if emit {
        drop_watcher_key(key);
        let key = key.to_string();
        let _ = slint::spawn_local(async move {
            if let Ok(conn) = bus::session().await
                && let Ok(e) = SignalEmitter::new(&conn, WATCHER_PATH)
            {
                let _ = Watcher::status_notifier_item_unregistered(&e, &key).await;
            }
        });
    }
}

fn register_item(key: String, bus_name: String, known_owner: String, path: String) {
    if HOST.with(|h| h.borrow().items.iter().any(|i| i.key == key)) {
        return;
    }
    let _ = slint::spawn_local(async move {
        let Ok(conn) = bus::session().await else { return drop_watcher_key(&key) };
        let owner = if known_owner.starts_with(':') {
            known_owner
        } else if bus_name.starts_with(':') {
            bus_name.clone()
        } else {
            match within(TIMEOUT, bus::owner(&conn, &bus_name)).await {
                Some(Ok(o)) => o,
                _ => return drop_watcher_key(&key),
            }
        };
        let (iface, props) = match within(TIMEOUT, bus::properties(&conn, &owner, &path, SNI_KDE)).await {
            Some(Ok(p)) => (SNI_KDE, p),
            _ => match within(TIMEOUT, bus::properties(&conn, &owner, &path, SNI_FDO)).await {
                Some(Ok(p)) => (SNI_FDO, p),
                _ => return drop_watcher_key(&key),
            },
        };
        let mut item = Item {
            key: key.clone(),
            owner: owner.clone(),
            path: path.clone(),
            iface,
            id: String::new(),
            title: String::new(),
            tooltip_title: String::new(),
            status: "Active".into(),
            icon_name: String::new(),
            icon_theme_path: String::new(),
            attention_icon_name: String::new(),
            menu_path: String::new(),
            item_is_menu: false,
            named_icon: None,
            pixmap_icon: None,
            named_attention_icon: None,
            pixmap_attention_icon: None,
            _watch: None,
        };
        apply_props(&mut item, &props);
        let (icon_name, attn_name, tp) = (item.icon_name.clone(), item.attention_icon_name.clone(), item.icon_theme_path.clone());
        let row = item.to_row();
        if !HOST.with(|h| {
            let mut h = h.borrow_mut();
            if h.items.iter().any(|i| i.key == key) {
                return false;
            }
            // An item from a previous watcher can finish loading after we take over.
            if let Some(data) = &h.watcher_data {
                data.lock().unwrap().add_item(&key);
            }
            h.items.push(item);
            true
        }) {
            return;
        }
        MODEL.with(|m| m.push(row));
        load_named_icon(key.clone(), icon_name, tp.clone(), false);
        load_named_icon(key.clone(), attn_name, tp, true);
        let watch = watch_item(conn, key.clone(), bus_name, owner, path, iface);
        HOST.with(|h| {
            if let Some(item) = h.borrow_mut().items.iter_mut().find(|i| i.key == key) {
                item._watch = Some(watch);
            }
        });
    });
}

/// Follows an item's signals, and its owner going, until the handle it returns drops.
fn watch_item(conn: Connection, key: String, bus_name: String, owner: String, path: String, iface: &'static str) -> Task {
    crate::core::spawn(async move {
        let (sender, at) = (owner.clone(), path.clone());
        let Ok(sni) = bus::signals(&conn, move |r| r.sender(sender)?.path(at)?.interface(iface)).await else { return };
        let (sender, at) = (owner.clone(), path.clone());
        let Ok(props) = bus::signals(&conn, move |r| bus::changes(r.sender(sender)?.path(at)?)).await else { return };
        // Its unique name going, or the name it registered with.
        let vanished = |name: String| bus::signals(&conn, move |r| bus::owners(r)?.arg(0, name)?.arg(2, ""));
        let Ok(gone1) = vanished(owner.clone()).await else { return };
        let gone2 = if bus_name != owner { vanished(bus_name.clone()).await.ok() } else { None };
        let mut events = sni.or(props).or(gone1);
        let mut gone2 = gone2;

        loop {
            let next = futures_lite::future::or(events.next(), async {
                match &mut gone2 {
                    Some(s) => s.next().await,
                    None => std::future::pending().await,
                }
            })
            .await;
            let Some(Ok(msg)) = next else { break };
            if bus::new_owner(&msg).is_some() {
                unregister_item(&key);
                break;
            }
            let hdr = msg.header();
            let member = hdr.member().map(|m| m.as_str()).unwrap_or("");
            if member == "PropertiesChanged" {
                if let Some((ci, changed)) = bus::changed(&msg)
                    && ci == iface
                {
                    apply_delta(&key, &changed);
                }
                continue;
            }
            let mut delta: HashMap<String, OwnedValue> = HashMap::new();
            match member {
                "NewStatus" => {
                    if let Ok(s) = msg.body().deserialize::<String>() {
                        delta.insert("Status".into(), Value::from(s).try_to_owned().unwrap());
                    }
                }
                "NewTitle" | "NewToolTip" => {
                    let prop = if member == "NewTitle" { "Title" } else { "ToolTip" };
                    if let Some(Ok(v)) = within(TIMEOUT, bus::property::<OwnedValue>(&conn, &owner, &path, iface, prop)).await {
                        delta.insert(prop.into(), v);
                    }
                }
                "NewIcon" | "NewAttentionIcon" => {
                    let attn = member == "NewAttentionIcon";
                    let names: &[&str] = if attn { &["AttentionIconName", "AttentionIconPixmap"] } else { &["IconThemePath", "IconName", "IconPixmap"] };
                    for &n in names {
                        if let Some(Ok(v)) = within(TIMEOUT, bus::property::<OwnedValue>(&conn, &owner, &path, iface, n)).await {
                            delta.insert(n.into(), v);
                        }
                    }
                }
                _ => {}
            }
            if !delta.is_empty() {
                apply_delta(&key, &delta);
            }
        }
    })
}

fn apply_delta(key: &str, changed: &HashMap<String, OwnedValue>) {
    let work = HOST.with(|h| {
        let mut h = h.borrow_mut();
        let it = h.items.iter_mut().find(|i| i.key == key)?;
        let prev_tp = it.icon_theme_path.clone();
        apply_props(it, changed);
        let tp_changed = it.icon_theme_path != prev_tp;
        let main = (changed.contains_key("IconName") || tp_changed).then(|| (it.icon_name.clone(), it.icon_theme_path.clone()));
        let attn = (changed.contains_key("AttentionIconName") || tp_changed).then(|| (it.attention_icon_name.clone(), it.icon_theme_path.clone()));
        Some((main, attn))
    });
    if let Some((main, attn)) = work {
        update_row(key);
        if let Some((n, tp)) = main {
            load_named_icon(key.to_string(), n, tp, false);
        }
        if let Some((n, tp)) = attn {
            load_named_icon(key.to_string(), n, tp, true);
        }
    }
}

// ── Actions ───────────────────────────────────────────────────────────────────

fn item_endpoint(key: &str) -> Option<(String, String, &'static str)> {
    HOST.with(|h| h.borrow().items.iter().find(|i| i.key == key).map(|i| (i.owner.clone(), i.path.clone(), i.iface)))
}

enum ItemCall {
    Secondary,
    Context,
    Scroll(i32, String),
}

fn call_item(key: &str, call: ItemCall) {
    let Some((owner, path, iface)) = item_endpoint(key) else { return };
    let _ = slint::spawn_local(async move {
        if let Ok(conn) = bus::session().await {
            let _ = match call {
                ItemCall::Secondary => bus::tell(&conn, &owner, &path, iface, "SecondaryActivate", &(0i32, 0i32)).await,
                ItemCall::Context => bus::tell(&conn, &owner, &path, iface, "ContextMenu", &(0i32, 0i32)).await,
                ItemCall::Scroll(d, o) => bus::tell(&conn, &owner, &path, iface, "Scroll", &(d, o.as_str())).await,
            };
        }
    });
}

fn open_item_menu(key: &str, screen: &str, x: f32) {
    if panels::showing() == "tray-menu" && tray_menu::current_item_key() == key {
        return panels::close();
    }
    let info = HOST.with(|h| {
        h.borrow()
            .items
            .iter()
            .find(|i| i.key == key)
            .map(|i| (i.owner.clone(), i.menu_path.clone(), i.icon_theme_path.clone(), i.label().to_string(), i.has_menu()))
    });
    let Some((owner, menu_path, tp, title, has_menu)) = info else { return };
    if has_menu {
        tray_menu::open_for(key.to_string(), owner, menu_path, tp, title);
        panels::open_at("tray-menu", screen, x);
    } else {
        call_item(key, ItemCall::Context);
    }
}

fn activate_item(key: &str, screen: &str, x: f32) {
    let info = HOST.with(|h| h.borrow().items.iter().find(|i| i.key == key).map(|i| (i.owner.clone(), i.path.clone(), i.iface, i.item_is_menu, i.has_menu())));
    let Some((owner, path, iface, only_menu, has_menu)) = info else { return };
    if only_menu && has_menu {
        return open_item_menu(key, screen, x);
    }
    panels::close();
    let (key, screen) = (key.to_string(), screen.to_string());
    let _ = slint::spawn_local(async move {
        if let Ok(conn) = bus::session().await
            && bus::call::<()>(&conn, &owner, &path, iface, "Activate", &(0i32, 0i32)).await.is_err()
            && has_menu
        {
            open_item_menu(&key, &screen, x);
        }
    });
}

// ── Hidden apps (running in the tray with no open Hyprland window) ────────────

pub fn strip_status_icon_suffix(id: &str) -> &str {
    id.rsplit_once("_status_icon_").filter(|(_, d)| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())).map_or(id, |(p, _)| p)
}

fn app_open_in(app: &App, clients: &serde_json::Value) -> bool {
    clients
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["class"].as_str())
        .any(|c| (!app.id.is_empty() && c.eq_ignore_ascii_case(&app.id)) || (!app.wm_class.is_empty() && c.eq_ignore_ascii_case(&app.wm_class)))
}

fn tray_candidates() -> Vec<(String, String)> {
    HOST.with(|h| h.borrow().items.iter().map(|i| (strip_status_icon_suffix(&i.id).to_string(), i.title.clone())).collect())
}

/// Whether `app` is running in the tray with no open Hyprland window.
pub async fn is_hidden_app(app: &App) -> bool {
    if !hyprland::running() {
        return false;
    }
    let in_tray = tray_candidates().iter().any(|(id, title)| {
        let eq = |s: &str| {
            !s.is_empty()
                && (s.eq_ignore_ascii_case(&app.id) || (!app.wm_class.is_empty() && s.eq_ignore_ascii_case(&app.wm_class)) || s.eq_ignore_ascii_case(&app.name))
        };
        eq(id) || eq(title)
    });
    in_tray && !app_open_in(app, &hyprland::json("clients").await)
}

/// Indices into the launcher's existing desktop entries, using the same
/// compositor snapshot as its window results.
pub fn hidden_apps(apps: &[App], clients: &serde_json::Value) -> Vec<usize> {
    let mut found = Vec::new();
    for (id, title) in tray_candidates() {
        if let Some(index) = apps::match_entry(apps, &id).or_else(|| apps::match_entry(apps, &title))
            && !found.contains(&index)
            && !app_open_in(&apps[index], clients)
        {
            found.push(index);
        }
    }
    found
}

// ── Startup & IPC ─────────────────────────────────────────────────────────────

fn register_external(service: &str) {
    if let Some((bus, path)) = parse_sni_service(service, "") {
        register_item(format!("{bus}{path}"), bus, String::new(), path);
    }
}

async fn join_watcher(conn: &Connection, host: &str) {
    let _ = bus::tell(conn, WATCHER_NAME, WATCHER_PATH, WATCHER_IFACE, "RegisterStatusNotifierHost", &(host,)).await;
    if let Ok(items) = bus::property::<Vec<String>>(conn, WATCHER_NAME, WATCHER_PATH, WATCHER_IFACE, "RegisteredStatusNotifierItems").await {
        for service in items {
            register_external(&service);
        }
    }
}

async fn run_service() -> zbus::Result<()> {
    let conn = bus::session().await?;
    let host_name = format!("org.kde.StatusNotifierHost-{}", std::process::id());
    conn.request_name(host_name.as_str()).await?;
    let data = Arc::new(Mutex::new(WatcherData { items: Vec::new(), hosts: vec![host_name.clone()] }));
    conn.object_server().at(WATCHER_PATH, Watcher { data: data.clone() }).await?;

    // Subscribe before queuing so an immediate handover cannot be missed.
    let (mut owner, changes) = bus::Owner::follow(&conn, WATCHER_NAME).await?;
    if bus::queue_name(&conn, WATCHER_NAME).await? == RequestNameReply::InQueue {
        let items = bus::signals(&conn, |r| r.sender(WATCHER_NAME)?.path(WATCHER_PATH)?.interface(WATCHER_IFACE)).await?;
        let mut events = changes.or(items);
        join_watcher(&conn, &host_name).await;
        while let Some(event) = events.next().await {
            let msg = event?;
            if !owner.heard(&msg) {
                continue;
            }
            if let Some((_, name)) = bus::new_owner(&msg) {
                if conn.unique_name().is_some_and(|ours| ours.as_str() == name) {
                    break;
                }
                if !name.is_empty() {
                    join_watcher(&conn, &host_name).await;
                }
            } else if let Ok(service) = msg.body().deserialize::<String>() {
                match msg.header().member().map(|m| m.as_str()) {
                    Some("StatusNotifierItemRegistered") => register_external(&service),
                    Some("StatusNotifierItemUnregistered") => unregister_item(&service),
                    _ => {}
                }
            }
        }
    }

    // Keep the items we already follow when the previous watcher exits.
    HOST.with(|h| {
        let mut h = h.borrow_mut();
        let mut watcher = data.lock().unwrap();
        for item in &h.items {
            watcher.add_item(&item.key);
        }
        h.watcher_data = Some(data.clone());
    });
    Watcher::status_notifier_host_registered(&SignalEmitter::new(&conn, WATCHER_PATH)?).await
}

fn handle_ipc(args: &str) -> String {
    let mut p = args.split_whitespace();
    match p.next().unwrap_or("list") {
        "list" => HOST.with(|h| {
            h.borrow()
                .items
                .iter()
                .map(|i| format!("{}\t{}\t{}\t{}\t{}", i.key, i.id, i.label(), i.status, if i.has_menu() { &i.menu_path } else { "-" }))
                .collect::<Vec<_>>()
                .join("\n")
        }),
        "activate" => p.next().map_or_else(
            || "error: tray activate KEY".into(),
            |k| {
                let screen = hyprland::focused_monitor();
                activate_item(k, &screen, crate::platform::screen_size(Some(&screen)).0 as f32 / 2.0);
                "ok".into()
            },
        ),
        "secondary" => p.next().map_or_else(
            || "error: tray secondary KEY".into(),
            |k| {
                call_item(k, ItemCall::Secondary);
                "ok".into()
            },
        ),
        "scroll" => match (p.next(), p.next().and_then(|d| d.parse::<i32>().ok())) {
            (Some(k), Some(d)) => {
                call_item(k, ItemCall::Scroll(d, p.next().unwrap_or("vertical").to_string()));
                "ok".into()
            }
            _ => "error: tray scroll KEY DELTA [vertical|horizontal]".into(),
        },
        "menu" => p.next().map_or_else(
            || "error: tray menu KEY".into(),
            |k| {
                let screen = hyprland::focused_monitor();
                open_item_menu(k, &screen, crate::platform::screen_size(Some(&screen)).0 as f32 / 2.0);
                "ok".into()
            },
        ),
        other => format!("error: unknown tray command: {other}"),
    }
}

pub fn start() {
    let (items, menu) = (MODEL.with(Rc::clone), tray_menu::model());
    windows::publish("tray.actions", move |w| {
        let (items, menu) = (items.clone(), menu.clone());
        let g = w.global::<crate::Tray>();
        g.set_items(ModelRc::from(items));
        g.set_menu_entries(ModelRc::from(menu));
        g.on_activate(|k, s, x| activate_item(&k, &s, x));
        g.on_secondary_activate(|k| call_item(&k, ItemCall::Secondary));
        g.on_open_menu(|k, s, x| open_item_menu(&k, &s, x));
        g.on_scroll(|k, d, o| call_item(&k, ItemCall::Scroll(d, o.to_string())));
        g.on_menu_click(tray_menu::click);
        g.on_menu_back(tray_menu::back);
    });
    panels::register("tray-menu", |shown| {
        if !shown {
            tray_menu::close();
        }
    });
    ipc::register("tray", "[list|activate KEY|secondary KEY|scroll KEY DELTA [orient]|menu KEY]", handle_ipc);
    let _ = slint::spawn_local(async {
        if let Err(e) = run_service().await {
            eprintln!("speshell: tray: {e}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sni_service_pixmap_and_electron_id() {
        assert_eq!(parse_sni_service("/StatusNotifierItem", ":1.42"), Some((":1.42".into(), "/StatusNotifierItem".into())));
        assert_eq!(
            parse_sni_service("org.kde.StatusNotifierItem-12-1", ":1.42"),
            Some(("org.kde.StatusNotifierItem-12-1".into(), "/StatusNotifierItem".into()))
        );
        assert_eq!(parse_sni_service("/StatusNotifierItem", ""), None);
        assert_eq!(strip_status_icon_suffix("discord_status_icon_1"), "discord");
        assert_eq!(strip_status_icon_suffix("nm-applet"), "nm-applet");

        let small: Vec<u8> = [0xFF, 0x10, 0x20, 0x30].repeat(4);
        let big: Vec<u8> = [0x80, 0xAA, 0xBB, 0xCC].repeat(40 * 40);
        let arr = OwnedValue::try_from(Value::from(vec![(2i32, 2i32, small), (40i32, 40i32, big)])).unwrap();
        let (w, h, rgba) = decode_argb_pixmap(&arr).unwrap();
        assert_eq!((w, h, &rgba[..4]), (40, 40, &[0xAA, 0xBB, 0xCC, 0x80][..]));
    }
}
